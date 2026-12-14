//! La ventana del notch: sitio, apertura y dibujo.

use std::time::{Duration, Instant};

use anyhow::Result;
use blazon_config::Style;
use blazon_core::{Rect, color::Palette, scale};
use blazon_win::{drag::Door, media::MediaCommand, monitors::Monitor};
use windows::Win32::{
    Foundation::{HINSTANCE, HWND},
    UI::Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_RETURN},
};

use super::{
    Content, Unread,
    talk::{Sheet, Talk},
};
use crate::{
    NOTCH_CLASS,
    claude::hook::Choice,
    events::{self, Key},
    log,
    memo::{self, Memo, Page},
    panel::{
        content::{Command, Row, card},
        view::{self, Frame, HitAction, Layout},
    },
    render::{Canvas, Font, Gpu, Painter},
    state::State,
    surface,
    window::{self, Window},
};

// Medidas en píxeles lógicos.
/// Alto sin abrir, si no hay barra arriba.
const STRIP: i32 = 32;
/// Ancho del cuerpo, sin las curvas con que sale de la barra.
const WIDTH: i32 = 500;
const FLARE: i32 = 12;
const ROUND: i32 = 18;
const PADDING: i32 = 14;
const GAP: i32 = 12;
/// A cada lado del reloj hay un hueco igual, para que la barra quede simétrica.
const SLOT: i32 = 30;
const COVER: i32 = 20;
const PILL: (i32, i32) = (26, 18);
/// La columna de las pestañas.
const SIDE: i32 = 48;
const TAB: i32 = 30;
const TILE: i32 = 88;
const COLUMNS: i32 = 5;
/// Lo que ocupan las pestañas.
const BODY_MIN: i32 = TAB * TABS.len() as i32 + 14;
const NOTE_MIN: i32 = 96;
/// Lo más alto que se hace bajo la franja.
const BODY_MAX: i32 = 300;
const WHEEL_STEP: i32 = 46;
const FRAME: Frame = Frame {
    padding: 6,
    radius: 8,
    bare: true,
};
/// Donde empieza la primera fila de un contenido sin título.
const FIRST_ROW: i32 = FRAME.padding + 8;

/// Lo que no tiene nada que contar.
const IDLE: f32 = 0.4;

/// Pasar de largo por encima no lo abre.
const DWELL_MS: u32 = 130;
const LINGER_MS: u32 = 350;
const MOVE_MS: u32 = 220;
/// Lo que espera abierto si se abre solo.
const SUMMON_MS: u32 = 12_000;
/// Hasta que una petición lleva este rato a la vista no se puede contestar.
const SETTLED: Duration = Duration::from_millis(700);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Alerts,
    Claude,
    Media,
    Shelf,
    Note,
}

const BELL: char = '\u{EA8F}';
const MUSIC: char = '\u{E8D6}';

const SPEECH: char = '\u{E8BD}';

const TABS: [(Tab, char); 5] = [
    (Tab::Alerts, BELL),
    (Tab::Claude, SPEECH),
    (Tab::Media, MUSIC),
    (Tab::Shelf, '\u{E7B8}'),
    (Tab::Note, '\u{E70B}'),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    Tab(Tab),
    Clock,
    App(usize),
    File(usize),
    Media(MediaCommand),
    Note,
    /// Donde se escribe a Claude.
    Question,
    Copy,
    Restart,
    Choice(Choice),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Resting,
    /// Con el puntero encima, a punto de abrirse.
    Waiting,
    Open,
    /// Abierto, pero el puntero ha salido.
    Leaving,
    /// Se está recogiendo.
    Closing,
}

impl Phase {
    /// Lo que se ve es el contenido de abierto.
    const fn is_spread(self) -> bool {
        matches!(self, Self::Open | Self::Leaving | Self::Closing)
    }
}

/// Lo último que se dibujó: si no cambia, no se repite.
#[derive(PartialEq)]
struct Drawn {
    content: Content,
    palette: Palette,
    style: Style,
    time: String,
    date: String,
    spread: bool,
    tab: Tab,
    hover: Option<Spot>,
    over: bool,
    scroll: i32,
    body: Option<Row>,
}

/// Medidas de la franja de arriba, en píxeles físicos.
struct Line {
    width: i32,
    /// Donde empieza la hora.
    clock: i32,
    /// Ancho de la hora.
    time: i32,
    /// Donde acaba la fecha.
    end: i32,
}

impl Line {
    const fn shift(&mut self, by: i32) {
        self.clock += by;
        self.end += by;
    }
}

pub struct Face {
    // Se sueltan en este orden: superficie, recepción de archivos y ventana.
    canvas: Canvas,
    _door: Option<Door>,
    window: Window,
    monitor: Monitor,
    /// Alto de la franja, en píxeles físicos.
    strip: i32,
    /// Está sobre una barra: recogido no lleva fondo.
    docked: bool,
    lined: bool,
    /// Ancho abierto.
    wide: i32,
    /// La ventana mide siempre lo mismo. Moverla al recogerse haría saltar la
    /// hora: Windows no lo hace a la vez que cambia el dibujo.
    frame: Rect,
    /// La parte que se ve, en la pantalla.
    rect: Rect,
    phase: Phase,
    tab: Tab,
    spots: Vec<(Rect, Spot)>,
    hover: Option<Spot>,
    /// Archivo pulsado, y dónde: se arrastra en cuanto se mueve.
    pressed: Option<(usize, i32, i32)>,
    /// Se arrastran archivos por encima.
    over: bool,
    memo: Option<Memo>,
    /// La pestaña en la que se escribe.
    writing: Tab,
    /// La petición que se ve, y desde cuándo.
    asked: Option<(u64, Instant)>,
    /// Lo que se ha subido el contenido, en píxeles.
    scroll: i32,
    /// Lo que se puede subir.
    hidden: i32,
    /// Se ha escrito: el cursor tiene que quedar a la vista.
    follow: bool,
    covered: bool,
    shown: bool,
    drawn: Option<Drawn>,
}

impl Face {
    /// Falta [`Face::refresh`] para que tenga tamaño y contenido.
    pub fn new(
        gpu: &Gpu,
        instance: HINSTANCE,
        monitor: Monitor,
        strip: Option<i32>,
        lined: bool,
    ) -> Result<Self> {
        let middle = monitor.rect.left + monitor.rect.width() / 2;
        let rect = Rect {
            left: middle,
            top: monitor.rect.top,
            right: middle + 1,
            bottom: monitor.rect.top + 1,
        };
        let window = Window::new(instance, NOTCH_CLASS, rect)?;
        let door = Door::shelf(window.hwnd(), events::stowed)
            .inspect_err(|error| log(&format!("notch sin repisa: {error}")))
            .ok();
        Ok(Self {
            canvas: gpu.canvas(window.hwnd(), (1, 1))?,
            _door: door,
            window,
            monitor,
            strip: strip.unwrap_or_else(|| scale(STRIP, monitor.dpi)),
            docked: strip.is_some(),
            lined,
            wide: scale(WIDTH + FLARE * 2, monitor.dpi),
            frame: rect,
            rect,
            phase: Phase::Resting,
            tab: Tab::Media,
            spots: Vec::new(),
            hover: None,
            pressed: None,
            over: false,
            memo: None,
            writing: Tab::Note,
            asked: None,
            scroll: 0,
            hidden: 0,
            follow: false,
            covered: false,
            shown: false,
            drawn: None,
        })
    }

    pub const fn hwnd(&self) -> HWND {
        self.window.hwnd()
    }

    pub const fn monitor(&self) -> Monitor {
        self.monitor
    }

    /// La parte que se ve, en la pantalla: la ventana es más grande.
    pub const fn area(&self) -> Rect {
        self.rect
    }

    pub fn touch(&mut self) {
        self.drawn = None;
    }

    pub fn set_covered(&mut self, covered: bool) -> Result<()> {
        // También sin cambios: la barra ha podido ponerse encima.
        if !covered || !self.covered {
            self.window.set_on_top(!covered)?;
        }
        self.covered = covered;
        Ok(())
    }

    /// Dibuja si ha cambiado algo y se ve.
    pub fn refresh(&mut self, gpu: &Gpu, state: &State, content: &Content) -> Result<()> {
        if self.covered {
            return Ok(());
        }
        let spread = self.phase.is_spread();
        let body = spread.then(|| self.body(gpu, content)).flatten();
        let mut drawn = Drawn {
            content: content.clone(),
            palette: state.palette,
            style: state.style.clone(),
            time: state.time.clone(),
            date: state.date.clone(),
            spread,
            tab: self.tab,
            hover: self.hover,
            over: self.over,
            scroll: self.scroll,
            body: body.clone(),
        };
        if self.drawn.as_ref() == Some(&drawn) {
            return Ok(());
        }
        if spread {
            self.draw_open(gpu, state, content, body)?;
        } else {
            self.draw_closed(gpu, state, content)?;
        }
        drawn.scroll = self.scroll;
        self.drawn = Some(drawn);
        if !self.shown {
            self.shown = true;
            self.window.show();
        }
        Ok(())
    }

    /// La fila de la pestaña, salvo en las de iconos.
    fn body(&self, gpu: &Gpu, content: &Content) -> Option<Row> {
        match self.tab {
            Tab::Media => Some(
                content
                    .media
                    .clone()
                    .map_or(Row::Note("No se está reproduciendo nada"), Row::Media),
            ),
            Tab::Note => {
                let memo = self.memo.as_ref();
                Some(memo::row(
                    memo,
                    &content.note,
                    gpu,
                    self.page(gpu),
                    NOTE_MIN,
                ))
            }
            Tab::Claude => {
                let memo = self.memo.as_ref();
                Some(memo::row(memo, &content.draft, gpu, self.page(gpu), 0))
            }
            Tab::Alerts | Tab::Shelf => None,
        }
    }

    fn draw_closed(&mut self, gpu: &Gpu, state: &State, content: &Content) -> Result<()> {
        let mut line = self.line(gpu, state);
        self.wide = self.open_width(&line);
        line.shift((self.wide - line.width) / 2);
        self.place(gpu, line.width, self.strip)?;
        self.spots = self.line_spots(&line, content);
        self.paint(gpu, state, |painter| {
            self.draw_line(painter, state, content, &line)
        })
    }

    fn draw_open(
        &mut self,
        gpu: &Gpu,
        state: &State,
        content: &Content,
        body: Option<Row>,
    ) -> Result<()> {
        let mut line = self.line(gpu, state);
        let width = self.open_width(&line);
        self.wide = width;
        line.shift((width - line.width) / 2);
        let sheet = Sheet {
            gpu,
            dpi: self.monitor.dpi,
            width: self.content_width(),
        };
        let (body, talk) = match self.tab {
            Tab::Claude => {
                self.notice(content);
                let talk = Talk::new(sheet, &content.claude, body, self.scroll);
                (None, Some(talk))
            }
            _ => (body, None),
        };
        let layout = body.map(|row| {
            let cards = vec![card("", 0.0, vec![row])];
            Layout::new(cards, self.content_width(), self.monitor.dpi, FRAME)
        });
        let tiles = match self.tab {
            Tab::Alerts => content.unread.len(),
            _ => content.files.len(),
        };
        let tall = match (&layout, &talk) {
            (Some(layout), _) => layout.height,
            (_, Some(talk)) => talk.height,
            _ => self.tiles_height(tiles),
        };
        let visible = tall.clamp(self.px(BODY_MIN), self.px(BODY_MAX));
        // Al contestar un permiso solo se mueve el comando: los botones no.
        let inner = talk.as_ref().map_or(0, |talk| talk.hidden);
        self.hidden = (tall - visible).max(inner);
        self.follow_caret(gpu, visible);
        self.scroll = self.scroll.clamp(0, self.hidden);
        self.place(gpu, width, self.strip + visible)?;

        // De las coordenadas del contenido a las de la ventana.
        let left = self.content_left();
        let centered = match self.tab {
            // La tarjeta trae más aire por debajo.
            Tab::Media => (visible - tall + self.px(FIRST_ROW)) / 2,
            _ => 0,
        };
        let offset = self.scroll - self.strip - centered;
        let seen = |area: Rect| Rect {
            left: area.left + left,
            top: area.top - offset,
            right: area.right + left,
            bottom: area.bottom - offset,
        };
        // Lo que se ha subido la pestaña de Claude.
        let lifted = if inner > 0 { 0 } else { self.scroll };
        let down = self.strip - lifted;
        let seen_talk = |area: Rect| Rect {
            left: area.left + left,
            top: area.top + down,
            right: area.right + left,
            bottom: area.bottom + down,
        };
        self.spots = self.line_spots(&line, content);
        for (index, (tab, _)) in TABS.into_iter().enumerate() {
            self.spots.push((self.tab_area(index), Spot::Tab(tab)));
        }
        if let Some(talk) = &talk {
            let spots = talk.spots.iter();
            self.spots
                .extend(spots.map(|(area, spot)| (seen_talk(*area), *spot)));
        }
        match &layout {
            _ if talk.is_some() => {}
            Some(layout) => self.spots.extend(layout.hits.iter().filter_map(|hit| {
                let spot = match hit.action {
                    HitAction::Run(Command::Media(command)) => Spot::Media(command),
                    HitAction::Write => Spot::Note,
                    _ => return None,
                };
                Some((seen(hit.area), spot))
            })),
            None => {
                for index in 0..tiles {
                    let spot = match self.tab {
                        Tab::Alerts => Spot::App(index),
                        _ => Spot::File(index),
                    };
                    self.spots.push((self.tile(index), spot));
                }
            }
        }

        let hover = layout.as_ref().and_then(|layout| {
            let (area, _) = self
                .spots
                .iter()
                .find(|(_, spot)| self.hover == Some(*spot))?;
            layout.hits.iter().position(|hit| seen(hit.area) == *area)
        });
        let below = Rect {
            left,
            top: self.strip,
            right: left + self.content_width(),
            bottom: self.strip + visible - self.px(1),
        };
        self.paint(gpu, state, |painter| {
            self.draw_line(painter, state, content, &line)?;
            for (index, (tab, symbol)) in TABS.into_iter().enumerate() {
                self.draw_tab(painter, state, self.tab_area(index), tab, symbol)?;
            }
            painter.clipped(below, || match &layout {
                Some(layout) => painter.placed((left, 0), self.scale(), |painter| {
                    layout.draw(gpu, painter, state.skin(), offset, hover)
                }),
                None if talk.is_some() => {
                    painter.placed((left, down), self.scale(), |painter| match &talk {
                        Some(talk) => talk.draw(sheet, painter, state.skin(), self.hover),
                        None => Ok(()),
                    })
                }
                None if self.tab == Tab::Alerts => {
                    self.draw_alerts(painter, state, &content.unread, below)
                }
                None => self.draw_shelf(painter, state, &content.files, below),
            })?;
            if self.over {
                let inside = below.inset(self.px(8));
                let (radius, accent) = (self.px(10) as f32, state.palette.accent);
                painter.fill(inside, radius, accent, 0.10)?;
                painter.outline(inside, radius, accent, 0.6)?;
            }
            Ok(())
        })
    }

    /// Mide la franja de arriba, que es igual recogido y abierto: el reloj, en
    /// el centro de la pantalla.
    fn line(&self, gpu: &Gpu, state: &State) -> Line {
        let time = self.text_width(gpu, &state.time, Font::Strong);
        let date = match state.date.as_str() {
            "" => 0,
            date => self.px(8) + self.text_width(gpu, date, Font::Small),
        };
        let clock = self.px(PADDING + SLOT + GAP);
        Line {
            width: clock * 2 + time + date,
            clock,
            time,
            end: clock + time + date,
        }
    }

    /// Lo que suena, a la izquierda del reloj, y los avisos, a la derecha.
    fn slots(&self, line: &Line) -> (Rect, Rect) {
        let (slot, gap) = (self.px(SLOT), self.px(GAP));
        let left = line.clock - gap - slot;
        let right = line.end + gap;
        (
            self.upright(left, left + slot),
            self.upright(right, right + slot),
        )
    }

    fn line_spots(&self, line: &Line, content: &Content) -> Vec<(Rect, Spot)> {
        let (media, alerts) = self.slots(line);
        let claude = &content.claude;
        let first = if claude.news || !claude.asks.is_empty() {
            Tab::Claude
        } else {
            Tab::Media
        };
        vec![
            (self.upright(line.clock, line.end), Spot::Clock),
            (media, Spot::Tab(first)),
            (alerts, Spot::Tab(Tab::Alerts)),
        ]
    }

    /// De arriba abajo de la franja.
    const fn upright(&self, left: i32, right: i32) -> Rect {
        Rect {
            left,
            top: 0,
            right,
            bottom: self.strip,
        }
    }

    fn draw_line(
        &self,
        painter: &Painter,
        state: &State,
        content: &Content,
        line: &Line,
    ) -> Result<()> {
        let palette = &state.palette;
        let text = palette.text;
        let (media, alerts) = self.slots(line);
        let idle = |symbol: char, area| {
            let mut buffer = [0; 4];
            let symbol = symbol.encode_utf8(&mut buffer);
            painter.label(symbol, Font::Symbols, area, text, IDLE)
        };
        let playing = content.media.as_ref().filter(|media| media.playing);
        // Claude pasa por delante de lo que suena.
        let asks = !content.claude.asks.is_empty();
        match playing.map(|media| &media.cover) {
            _ if asks => {
                let pill = centered(media, (self.px(PILL.0), self.px(PILL.1)));
                let radius = pill.height() as f32 / 2.0;
                painter.fill(pill, radius, palette.accent, 1.0)?;
                painter.label("?", Font::Small, pill, palette.background, 1.0)?;
            }
            _ if content.claude.news => painter.glyph(SPEECH, media, palette.accent)?,
            Some(Some(image)) => {
                let side = self.px(COVER);
                let tint = state.style.tinted.then_some(palette.accent);
                let place = centered(media, (side, side));
                painter.picture(image, place, self.px(4) as f32, tint)?;
            }
            Some(None) => painter.glyph(MUSIC, media, palette.accent)?,
            None => idle(MUSIC, media)?,
        }
        match content.unread.iter().map(|unread| unread.count).sum() {
            0 => idle(BELL, alerts)?,
            total => {
                let pill = centered(alerts, (self.px(PILL.0), self.px(PILL.1)));
                let radius = pill.height() as f32 / 2.0;
                painter.fill(pill, radius, palette.accent, 0.24)?;
                painter.label(&short(total), Font::Small, pill, text, 1.0)?;
            }
        }
        let time = self.upright(line.clock, line.clock + line.time);
        painter.label(&state.time, Font::Strong, time, text, 1.0)?;
        let date = self.upright(time.right + self.px(8), line.end);
        painter.label(&state.date, Font::Small, date, text, 0.65)
    }

    /// El fondo y, encima, lo demás.
    fn paint(
        &self,
        gpu: &Gpu,
        state: &State,
        inside: impl FnOnce(&Painter) -> Result<()>,
    ) -> Result<()> {
        gpu.draw(&self.canvas, self.scale(), |painter| {
            if !self.docked || self.phase.is_spread() {
                let area = Rect {
                    top: if self.docked { self.strip } else { 0 },
                    ..self.part()
                };
                let shape = (self.px(FLARE) as f32, self.px(ROUND) as f32);
                let shape = if self.phase.is_spread() {
                    shape
                } else {
                    (shape.0 / 2.0, shape.1 / 2.0)
                };
                surface::hanging(
                    painter,
                    area,
                    shape,
                    self.lined,
                    &state.palette,
                    &state.style,
                )?;
            }
            inside(painter)
        })
    }

    fn draw_tab(
        &self,
        painter: &Painter,
        state: &State,
        area: Rect,
        tab: Tab,
        symbol: char,
    ) -> Result<()> {
        let palette = &state.palette;
        let inside = area.inset(self.px(2));
        let radius = self.px(8) as f32;
        if self.tab == tab {
            painter.fill(inside, radius, palette.accent, 0.16)?;
            return painter.glyph(symbol, area, palette.accent);
        }
        if self.hover == Some(Spot::Tab(tab)) {
            painter.fill(inside, radius, palette.text, 0.10)?;
        }
        painter.glyph(symbol, area, palette.text)
    }

    fn text_width(&self, gpu: &Gpu, text: &str, font: Font) -> i32 {
        gpu.measure(text, font, self.scale()).0.ceil() as i32 + 1
    }

    fn draw_alerts(
        &self,
        painter: &Painter,
        state: &State,
        unread: &[Unread],
        area: Rect,
    ) -> Result<()> {
        let palette = &state.palette;
        if unread.is_empty() {
            let hint = "No tienes avisos pendientes";
            return painter.label(hint, Font::Caption, area, palette.text, 0.65);
        }
        for (index, unread) in unread.iter().enumerate() {
            let hover = self.hover == Some(Spot::App(index));
            let name = self.draw_tile(painter, state, index, &unread.app, hover)?;
            let half = name.top + name.height() / 2;
            let count = Rect { top: half, ..name };
            let name = Rect {
                bottom: half,
                ..name
            };
            painter.label(&unread.name, Font::Caption, name, palette.text, 0.9)?;
            let label = short(unread.count);
            painter.label(&label, Font::Small, count, palette.accent, 1.0)?;
        }
        Ok(())
    }

    fn draw_shelf(
        &self,
        painter: &Painter,
        state: &State,
        files: &[String],
        area: Rect,
    ) -> Result<()> {
        let text = state.palette.text;
        if files.is_empty() {
            let hint = "Arrastra aquí archivos para tenerlos a mano";
            return painter.label(hint, Font::Caption, area, text, 0.65);
        }
        for (index, path) in files.iter().enumerate() {
            let hover = self.hover == Some(Spot::File(index));
            let name = self.draw_tile(painter, state, index, path, hover)?;
            painter.label(file_name(path), Font::Tile, name, text, 0.9)?;
        }
        Ok(())
    }

    /// Un icono de la cuadrícula. Devuelve el sitio que queda debajo.
    fn draw_tile(
        &self,
        painter: &Painter,
        state: &State,
        index: usize,
        app: &str,
        hover: bool,
    ) -> Result<Rect> {
        let text = state.palette.text;
        let tile = self.tile(index);
        if hover {
            let inside = tile.inset(self.px(2));
            painter.fill(inside, self.px(8) as f32, text, 0.10)?;
        }
        let side = self.px(36);
        let left = tile.left + (tile.width() - side) / 2;
        let top = tile.top + self.px(8);
        let icon = Rect {
            left,
            top,
            right: left + side,
            bottom: top + side,
        };
        painter.icon(app, icon, text, None)?;
        Ok(Rect {
            left: tile.left + self.px(5),
            top: icon.bottom + self.px(4),
            right: tile.right - self.px(5),
            bottom: tile.bottom - self.px(4),
        })
    }

    fn tiles_height(&self, count: usize) -> i32 {
        self.px(TILE) * ((count as i32 + COLUMNS - 1) / COLUMNS) + self.px(PADDING)
    }

    fn tile(&self, index: usize) -> Rect {
        let index = index as i32;
        let wide = (self.content_width() - self.px(PADDING)) / COLUMNS;
        let left = self.content_left() + index % COLUMNS * wide;
        let top = self.strip + self.px(PADDING / 2) + index / COLUMNS * self.px(TILE) - self.scroll;
        Rect {
            left,
            top,
            right: left + wide,
            bottom: top + self.px(TILE),
        }
    }

    fn tab_area(&self, index: usize) -> Rect {
        let left = self.px(FLARE + (SIDE - TAB) / 2 + 2);
        let top = self.strip + self.px(7) + index as i32 * self.px(TAB);
        Rect {
            left,
            top,
            right: left + self.px(TAB),
            bottom: top + self.px(TAB),
        }
    }

    /// Donde acaba la columna de las pestañas.
    fn content_left(&self) -> i32 {
        self.px(FLARE + SIDE)
    }

    fn content_width(&self) -> i32 {
        self.wide - self.px(SIDE + FLARE * 2)
    }

    fn open_width(&self, line: &Line) -> i32 {
        line.width.max(self.px(WIDTH + FLARE * 2))
    }

    /// Deja a la vista ese tamaño, centrado en el borde superior.
    fn place(&mut self, gpu: &Gpu, width: i32, height: i32) -> Result<()> {
        let screen = self.monitor.rect;
        let left = screen.left + (screen.width() - self.wide) / 2;
        let frame = Rect {
            left,
            top: screen.top,
            right: left + self.wide,
            bottom: screen.top + self.strip + self.px(BODY_MAX),
        };
        let left = left + (self.wide - width) / 2;
        let rect = Rect {
            left,
            top: screen.top,
            right: left + width,
            bottom: screen.top + height,
        };
        if frame == self.frame && rect == self.rect {
            return Ok(());
        }
        if frame != self.frame {
            self.frame = frame;
            self.window.set_rect(frame)?;
            gpu.resize(&mut self.canvas, (frame.width(), frame.height()))?;
        }
        self.rect = rect;
        self.window.set_shape(self.part());
        // El recorte de la animación era del tamaño anterior.
        gpu.unveil(&self.canvas)
    }

    fn open(&mut self, gpu: &Gpu, state: &State, content: &Content) -> Result<()> {
        let was = self.phase;
        self.phase = Phase::Open;
        events::stop_tick(self.hwnd());
        if matches!(was, Phase::Open | Phase::Leaving) {
            return Ok(());
        }
        // Si se estaba recogiendo, vuelve a verse entero.
        let before = self.rect;
        self.hover = None;
        self.refresh(gpu, state, content)?;
        let from = Rect {
            bottom: before.height(),
            ..self.part()
        };
        gpu.reveal(&self.canvas, from, self.part(), self.motion())
    }

    /// Se recoge en la franja.
    fn close(&mut self, gpu: &Gpu) -> Result<()> {
        self.phase = Phase::Closing;
        let small = Rect {
            bottom: self.strip,
            ..self.part()
        };
        gpu.reveal(&self.canvas, self.part(), small, self.motion())?;
        events::schedule_tick(self.hwnd(), MOVE_MS);
        Ok(())
    }

    /// Segundos que tarda en abrirse, y el radio de sus esquinas.
    fn motion(&self) -> (f64, f32) {
        (f64::from(MOVE_MS) / 1000.0, self.px(ROUND + FLARE) as f32)
    }

    pub fn tick(&mut self, gpu: &Gpu, state: &State, content: &Content) -> Result<()> {
        events::stop_tick(self.hwnd());
        let (x, y) = window::cursor();
        let inside = self.rect.contains(x, y);
        match self.phase {
            Phase::Waiting if inside => {
                // Desde un hueco se abre lo suyo.
                let (x, y) = (x - self.frame.left, y - self.frame.top);
                if let Some(Spot::Tab(tab)) = self.spot_at(x, y) {
                    self.show(tab);
                }
                self.open(gpu, state, content)
            }
            Phase::Waiting => {
                self.phase = Phase::Resting;
                Ok(())
            }
            Phase::Leaving if inside || self.memo.is_some() || self.over => {
                self.phase = Phase::Open;
                Ok(())
            }
            Phase::Leaving => self.close(gpu),
            Phase::Closing => {
                self.phase = Phase::Resting;
                self.hover = None;
                self.scroll = 0;
                self.refresh(gpu, state, content)?;
                gpu.unveil(&self.canvas)
            }
            Phase::Resting | Phase::Open => Ok(()),
        }
    }

    /// Devuelve el archivo que se empieza a arrastrar.
    pub fn pointer(
        &mut self,
        gpu: &Gpu,
        state: &State,
        content: &Content,
        at: Option<(i32, i32)>,
    ) -> Result<Option<usize>> {
        const SLACK: i32 = 6;
        let Some((x, y)) = at else {
            self.hover = None;
            if self.phase == Phase::Waiting {
                self.phase = Phase::Resting;
                events::stop_tick(self.hwnd());
            }
            self.leave();
            return Ok(None);
        };
        match self.phase {
            Phase::Resting => {
                self.phase = Phase::Waiting;
                events::schedule_tick(self.hwnd(), DWELL_MS);
            }
            Phase::Leaving | Phase::Closing => self.open(gpu, state, content)?,
            Phase::Waiting | Phase::Open => {}
        }
        if self.phase == Phase::Open {
            self.hover = self.spot_at(x, y);
        }
        let Some((index, from_x, from_y)) = self.pressed else {
            return Ok(None);
        };
        if (x - from_x).abs().max((y - from_y).abs()) <= SLACK {
            return Ok(None);
        }
        self.pressed = None;
        Ok(Some(index))
    }

    /// Se recogerá, si el puntero no vuelve.
    pub fn leave(&mut self) {
        if self.phase == Phase::Open {
            self.phase = Phase::Leaving;
            events::schedule_tick(self.hwnd(), LINGER_MS);
        }
    }

    /// Claude Code pide algo: se abre sin que nadie lo toque y, si nadie hace
    /// caso, se recoge. A quien está escribiendo no se le molesta.
    pub fn summon(&mut self, gpu: &Gpu, state: &State, content: &Content) -> Result<()> {
        if self.covered || self.memo.is_some() {
            return Ok(());
        }
        self.show(Tab::Claude);
        self.open(gpu, state, content)?;
        let (x, y) = window::cursor();
        if !self.rect.contains(x, y) {
            self.phase = Phase::Leaving;
            events::schedule_tick(self.hwnd(), SUMMON_MS);
        }
        Ok(())
    }

    pub fn shows(&self, tab: Tab) -> bool {
        self.phase.is_spread() && self.tab == tab
    }

    /// Anota desde cuándo se ve la petición.
    fn notice(&mut self, content: &Content) {
        let id = content.claude.asks.first().map(|ask| ask.id);
        if self.asked.map(|(id, _)| id) != id {
            self.asked = id.map(|id| (id, Instant::now()));
            self.scroll = 0;
        }
    }

    /// La petición lleva un rato a la vista: el clic es para ella.
    pub fn is_settled(&self) -> bool {
        self.asked
            .is_some_and(|(_, since)| since.elapsed() > SETTLED)
    }

    /// Llegan archivos: se abre por la repisa.
    pub fn receive_drag(&mut self, gpu: &Gpu, state: &State, content: &Content) -> Result<()> {
        self.over = true;
        self.show(Tab::Shelf);
        self.open(gpu, state, content)
    }

    pub fn end_drag(&mut self) {
        self.over = false;
        self.pressed = None;
        self.leave();
    }

    pub fn press(&mut self, x: i32, y: i32) {
        self.pressed = match self.spot_at(x, y) {
            Some(Spot::File(index)) => Some((index, x, y)),
            _ => None,
        };
    }

    /// Se suelta el botón: lo que hay debajo.
    pub fn release(&mut self, x: i32, y: i32) -> Option<Spot> {
        self.pressed = None;
        self.spot_at(x, y)
    }

    pub fn show(&mut self, tab: Tab) {
        self.tab = tab;
        self.scroll = 0;
    }

    /// Pasa a otra pestaña, sin dar la vuelta. Devuelve si ha cambiado.
    pub fn turn(&mut self, steps: i32) -> bool {
        let index = TABS.iter().position(|(tab, _)| *tab == self.tab);
        let last = TABS.len() as i32 - 1;
        let next = (index.unwrap_or(0) as i32 + steps).clamp(0, last);
        let (tab, _) = TABS[next as usize];
        let changes = self.phase.is_spread() && tab != self.tab;
        if changes {
            self.show(tab);
        }
        changes
    }

    /// Recogido también vale: ahí se ve la carátula.
    pub fn is_over_media(&self) -> bool {
        !self.phase.is_spread() || (self.tab == Tab::Media && self.is_below_strip())
    }

    fn is_below_strip(&self) -> bool {
        window::cursor().1 >= self.rect.top + self.strip
    }

    /// Devuelve si hay algo que mover bajo el puntero.
    pub fn scroll(&mut self, notches: i32) -> bool {
        let useful = self.hidden > 0 && self.is_below_strip();
        if useful {
            self.scroll = (self.scroll - notches * self.px(WHEEL_STEP)).clamp(0, self.hidden);
        }
        useful
    }

    pub const fn is_writing(&self) -> bool {
        self.memo.is_some()
    }

    /// Empieza a escribir, o lleva el cursor a ese punto de la ventana.
    pub fn write(&mut self, gpu: &Gpu, note: &str, (x, y): (i32, i32)) {
        let page = self.page(gpu);
        let page_spot = match self.tab {
            Tab::Claude => Spot::Question,
            _ => Spot::Note,
        };
        let area = self.spots.iter().find(|(_, spot)| *spot == page_spot);
        let Some(&(area, _)) = area else { return };
        self.writing = self.tab;
        self.memo
            .get_or_insert_with(|| Memo::open(note, &self.window))
            .place(gpu, page, (x - area.left, y - area.top));
    }

    pub fn text(&mut self, letter: char) {
        self.follow = true;
        // Con Intro se envía: lo atiende `key`.
        if self.writing == Tab::Claude && letter == '\r' {
            return;
        }
        if let Some(memo) = &mut self.memo {
            memo.text(letter);
        }
    }

    /// Devuelve la pregunta que se envía.
    pub fn key(&mut self, gpu: &Gpu, key: Key) -> Option<String> {
        let page = self.page(gpu);
        self.follow = true;
        let memo = self.memo.as_mut()?;
        if self.writing != Tab::Claude || VIRTUAL_KEY(key.code) != VK_RETURN {
            memo.key(gpu, page, key);
            return None;
        }
        if key.shift {
            memo.text('\r');
            return None;
        }
        let question = memo.now().trim().to_owned();
        if question.is_empty() {
            return None;
        }
        memo.clear();
        Some(question)
    }

    /// Devuelve lo escrito, si se estaba escribiendo.
    pub fn stop_writing(&mut self) -> Option<(Tab, String)> {
        let memo = self.memo.take()?;
        let note = memo.now().to_owned();
        memo.close();
        Some((self.writing, note))
    }

    fn follow_caret(&mut self, gpu: &Gpu, visible: i32) {
        if !std::mem::take(&mut self.follow) {
            return;
        }
        if self.tab == Tab::Claude {
            // Se escribe arriba del todo.
            self.scroll = 0;
        } else if let Some(memo) = &self.memo {
            let (top, bottom) = memo.line(gpu, self.page(gpu));
            let start = self.px(FIRST_ROW);
            let lowest = start + bottom + self.px(8) - visible;
            self.scroll = self.scroll.min(start + top).max(lowest);
        }
    }

    fn page(&self, gpu: &Gpu) -> Page {
        if self.tab == Tab::Claude {
            return Sheet {
                gpu,
                dpi: self.monitor.dpi,
                width: self.content_width(),
            }
            .page();
        }
        Page {
            scale: self.scale(),
            width: self.content_width() - view::sides(self.monitor.dpi, FRAME),
        }
    }

    fn spot_at(&self, x: i32, y: i32) -> Option<Spot> {
        let mut spots = self.spots.iter();
        let (_, spot) = spots.find(|(area, _)| area.contains(x, y))?;
        Some(*spot)
    }

    /// Lo que se ve, en las coordenadas de la ventana.
    const fn part(&self) -> Rect {
        Rect {
            left: self.rect.left - self.frame.left,
            top: self.rect.top - self.frame.top,
            right: self.rect.right - self.frame.left,
            bottom: self.rect.bottom - self.frame.top,
        }
    }

    fn px(&self, logical: i32) -> i32 {
        scale(logical, self.monitor.dpi)
    }

    fn scale(&self) -> f32 {
        self.monitor.dpi as f32 / 96.0
    }
}

/// Un número que cabe en su sitio.
fn short(count: u32) -> String {
    match count {
        0..=99 => count.to_string(),
        _ => "99+".to_owned(),
    }
}

const fn centered(area: Rect, (width, height): (i32, i32)) -> Rect {
    let left = area.left + (area.width() - width) / 2;
    let top = area.top + (area.height() - height) / 2;
    Rect {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

fn file_name(path: &str) -> &str {
    let path = path.trim_end_matches('\\');
    path.rsplit('\\').next().unwrap_or(path)
}
