//! Un widget: su ventana, detrás de todas las demás, y su diseño.

use anyhow::Result;
use blazon_config::{
    ClockDesign, Design, MediaDesign, SystemDesign, Widget as Config, WidgetFrame, WidgetKind,
    WidgetStyle, clamp_zoom,
};
use blazon_core::{
    Rect,
    color::{Palette, Rgb},
    input::TextInput,
    scale,
    tilt::Tilt,
};
use blazon_win::{clipboard, desktop, monitors::Monitor};
use windows::{
    Graphics::SizeInt32,
    Win32::{
        Foundation::{HINSTANCE, HWND},
        UI::{
            Input::KeyboardAndMouse::{
                VIRTUAL_KEY, VK_A, VK_BACK, VK_C, VK_DELETE, VK_DOWN, VK_END, VK_HOME, VK_LEFT,
                VK_RIGHT, VK_UP, VK_V, VK_X,
            },
            WindowsAndMessaging::{GetForegroundWindow, SetForegroundWindow},
        },
    },
};

use super::Shared;
use crate::{
    WIDGET_CLASS,
    blur::{Backdrop, Blur},
    clock,
    events::Key,
    panel::{
        content::{self, Card, Command, Row},
        view::{self, Frame, HitAction, Layout},
    },
    render::{Canvas, Font, Gpu, Painter},
    state::State,
    surface,
    window::Window,
};

// Medidas en píxeles lógicos.
/// Los widgets se alinean a esta cuadrícula al moverlos.
const GRID: i32 = 8;
const CLOSE: i32 = 24;
const MEMO_MIN: i32 = 96;
/// Sin caja, sitio alrededor para la luz y la sombra.
const HALO: i32 = 22;
/// Lo que se añade debajo para la base de cada marco.
const BASE: i32 = 30;
const FLOOR: i32 = 56;
const STRIPES: i32 = 18;
/// Cuánto más lejos queda el borde lejano de un widget muy girado.
const DEPTH: f32 = 0.42;
/// Un texto pegado más largo se corta.
const MAX_NOTE: usize = 20_000;

/// Lo último que se dibujó: si no cambia, no se repite.
#[derive(PartialEq)]
struct Drawn {
    cards: Vec<Card>,
    palette: Palette,
    hover: Option<usize>,
    editing: bool,
    rect: Rect,
}

pub struct Widget {
    // Se sueltan en este orden: superficie, desenfoque y ventana.
    canvas: Canvas,
    backdrop: Option<Backdrop>,
    window: Window,
    pub config: Config,
    style: WidgetStyle,
    monitor: Monitor,
    layout: Layout,
    rect: Rect,
    /// Lo que se aparta de otros, en píxeles. No se guarda.
    shift: i32,
    hover: Option<usize>,
    drawn: Option<Drawn>,
    tilt: Option<Tilt>,
    /// Ya se ha visto: no vuelve a encenderse.
    shown: bool,
    /// Meses que se ha alejado del actual.
    month: i32,
    /// Texto que se está escribiendo, y la ventana que tenía el foco.
    writing: Option<(TextInput, HWND)>,
    /// Se consultan sus datos cada poco.
    pub sampling: bool,
}

impl Widget {
    /// Falta [`Widget::refresh`] para que tenga tamaño y contenido.
    pub fn new(
        gpu: &Gpu,
        blur: Option<&Blur>,
        instance: HINSTANCE,
        style: WidgetStyle,
        config: Config,
        monitor: Monitor,
    ) -> Result<Self> {
        let rect = Rect {
            left: monitor.rect.left,
            top: monitor.rect.top,
            right: monitor.rect.left + 1,
            bottom: monitor.rect.top + 1,
        };
        let window = Window::grounded(instance, WIDGET_CLASS, rect)?;
        let backdrop = blur
            .filter(|_| style.frame == WidgetFrame::Card && style.blur && style.opacity < 1.0)
            .and_then(|blur| blur.attach(window.hwnd()).ok());
        Ok(Self {
            canvas: gpu.canvas(window.hwnd(), (1, 1))?,
            backdrop,
            window,
            config,
            style,
            monitor,
            layout: Layout::new(Vec::new(), 0, monitor.dpi, Frame::default()),
            rect,
            shift: 0,
            hover: None,
            drawn: None,
            tilt: None,
            shown: false,
            month: 0,
            writing: None,
            sampling: false,
        })
    }

    pub fn hwnd(&self) -> HWND {
        self.window.hwnd()
    }

    pub const fn rect(&self) -> Rect {
        self.rect
    }

    pub const fn monitor(&self) -> Monitor {
        self.monitor
    }

    /// Donde pide la configuración, sin apartarse.
    pub const fn wanted(&self) -> Rect {
        Rect {
            top: self.rect.top - self.shift,
            bottom: self.rect.bottom - self.shift,
            ..self.rect
        }
    }

    /// Lo que de verdad ocupa: la luz de alrededor puede pisar otra.
    pub fn body(&self, rect: Rect) -> Rect {
        rect.inset(self.px(self.frame().padding / 2))
    }

    pub fn shift_to(&mut self, shift: i32) -> Result<()> {
        if shift != self.shift {
            let rect = Rect {
                top: self.rect.top + shift - self.shift,
                bottom: self.rect.bottom + shift - self.shift,
                ..self.rect
            };
            self.shift = shift;
            self.rect = rect;
            self.window.set_rect(rect)?;
            if let Some(drawn) = &mut self.drawn {
                drawn.rect = rect;
            }
        }
        Ok(())
    }

    pub fn is_covered(&self) -> bool {
        desktop::is_covered(self.hwnd(), self.rect)
    }

    /// Detrás de todo, salvo mientras se escribe en él.
    pub fn settle(&self) {
        if self.writing.is_none() {
            desktop::settle(self.hwnd());
        }
    }

    pub fn raise(&self) -> Result<()> {
        self.window.set_on_top(true)
    }

    pub fn lower(&self) -> Result<()> {
        self.window.set_on_top(false)?;
        self.settle();
        Ok(())
    }

    /// Dibuja si ha cambiado algo y se ve.
    pub fn refresh(
        &mut self,
        gpu: &Gpu,
        shared: &Shared,
        state: &State,
        editing: bool,
    ) -> Result<()> {
        let first = self.drawn.is_none();
        if !first {
            self.turn(gpu, false)?;
        }
        let cards = self.cards(gpu, shared);
        let same = self.drawn.as_ref().is_some_and(|drawn| {
            drawn.palette == state.palette
                && drawn.hover == self.hover
                && drawn.editing == editing
                && drawn.rect == self.rect
                && drawn.cards == cards
        });
        if same || (!first && !editing && self.writing.is_none() && self.is_covered()) {
            return Ok(());
        }
        let width = self.width();
        self.layout = Layout::new(cards.clone(), width, self.dpi(), self.frame());
        self.hover = self.hover.filter(|&index| index < self.layout.hits.len());
        let base = match self.style.frame {
            WidgetFrame::Projection => self.px(BASE),
            WidgetFrame::Horizon => self.px(FLOOR),
            WidgetFrame::Stripes => self.px(STRIPES),
            WidgetFrame::Card | WidgetFrame::None | WidgetFrame::Rules => 0,
        };
        self.place(gpu, (width, self.layout.height + base))?;
        self.draw(gpu, state, editing)?;
        self.drawn = Some(Drawn {
            cards,
            palette: state.palette,
            hover: self.hover,
            editing,
            rect: self.rect,
        });
        if first && self.drawn.is_some() {
            self.turn(gpu, !self.shown)?;
            self.shown = true;
            self.window.show();
        }
        Ok(())
    }

    /// Girado hacia el centro de su pantalla, tanto más cuanto más lejos.
    fn wanted_tilt(&self) -> Option<Tilt> {
        let screen = self.monitor.rect;
        let middle = |rect: Rect| (rect.left + rect.right) as f32 / 2.0;
        let away = (middle(self.rect) - middle(screen)) / (screen.width() as f32 / 2.0);
        let depth = self.style.tilt * DEPTH * (away.abs() * 1.2).min(1.0);
        (depth > 0.02).then(|| Tilt {
            width: self.rect.width() as f32,
            height: self.rect.height() as f32,
            depth,
            right: away > 0.0,
        })
    }

    /// Lo gira el compositor: no hace falta volver a dibujarlo.
    fn turn(&mut self, gpu: &Gpu, appearing: bool) -> Result<()> {
        let switch_on = appearing
            && matches!(
                self.style.frame,
                WidgetFrame::Projection | WidgetFrame::Horizon
            );
        let tilt = self.wanted_tilt();
        if tilt != self.tilt || switch_on {
            self.tilt = tilt;
            gpu.pose(&self.canvas, tilt, switch_on)?;
        }
        Ok(())
    }

    /// El punto del dibujo que se ve en ese sitio de la ventana.
    fn flat(&self, x: i32, y: i32) -> (i32, i32) {
        self.tilt.map_or((x, y), |tilt| {
            let (x, y) = tilt.flatten((x as f32, y as f32));
            (x.round() as i32, y.round() as i32)
        })
    }

    /// Pasa al siguiente diseño de su clase.
    pub fn change_design(&mut self) {
        self.config.design = (self.config.design + 1) % self.config.kind.designs();
        self.drawn = None;
    }

    fn clock(&self, shared: &Shared) -> Card {
        let (time, date) = (shared.time.clone(), clock::long_date());
        let row = match self.style.clock.after(self.config.design) {
            ClockDesign::Ring => Row::Dial {
                time,
                date: short_date(),
                minute: u32::from(clock::now().wMinute),
            },
            ClockDesign::Sun => Row::Sun {
                time,
                date: short_date(),
            },
            ClockDesign::Hands => Row::Hands {
                hour: u32::from(clock::now().wHour),
                minute: u32::from(clock::now().wMinute),
                date: short_date(),
            },
            ClockDesign::Digits if self.is_bare() => Row::Digits { time, date },
            ClockDesign::Digits => Row::Clock { time, date },
        };
        content::card("", 0.0, vec![row])
    }

    fn cards(&self, gpu: &Gpu, shared: &Shared) -> Vec<Card> {
        vec![match self.config.kind {
            WidgetKind::Clock => self.clock(shared),
            WidgetKind::Media => match (&shared.media, self.media_design()) {
                (Some(media), MediaDesign::Cover) => {
                    content::card("", 0.85, vec![Row::Cover(media.clone())])
                }
                (media, _) => content::media(media.as_ref()),
            },
            WidgetKind::Calendar => content::month(self.month),
            WidgetKind::System => match self.system_design() {
                SystemDesign::Bars => content::system(shared.usage),
                SystemDesign::Arcs => {
                    let row = Row::Arcs(content::gauges(shared.usage));
                    content::card("Sistema", 0.4, vec![row])
                }
                SystemDesign::Rings => {
                    let row = Row::Rings(content::gauges(shared.usage));
                    content::card("Sistema", 0.4, vec![row])
                }
            },
            WidgetKind::Note => content::card("Nota", 0.15, vec![self.memo(gpu)]),
        }]
    }

    fn media_design(&self) -> MediaDesign {
        self.style.media.after(self.config.design)
    }

    fn system_design(&self) -> SystemDesign {
        self.style.system.after(self.config.design)
    }

    fn is_bare(&self) -> bool {
        self.style.frame != WidgetFrame::Card
    }

    fn memo(&self, gpu: &Gpu) -> Row {
        let text = match &self.writing {
            Some((input, _)) => input.text(),
            None => &self.config.text,
        };
        let height = gpu.paragraph_height(text, Font::Note, self.scale(), self.memo_width());
        Row::Memo {
            text: text.to_owned(),
            height: ((height / self.scale()).ceil() as i32 + 8).max(MEMO_MIN),
            caret: self
                .writing
                .as_ref()
                .map(|(input, _)| utf16_length(input.before_caret())),
            selected: self
                .writing
                .as_ref()
                .is_some_and(|(input, _)| input.is_selected()),
        }
    }

    fn draw(&self, gpu: &Gpu, state: &State, editing: bool) -> Result<()> {
        let palette = &state.palette;
        let opacity = if self.style.blur && self.backdrop.is_none() {
            self.style.opacity.max(0.85)
        } else {
            self.style.opacity
        };
        gpu.draw(&self.canvas, self.scale(), |painter| {
            let whole = self.whole();
            let radius = self.px(self.style.radius) as f32;
            let hover = self.hover.filter(|_| !editing);
            if self.is_bare() {
                self.draw_bare(gpu, painter, state, hover)?;
            } else {
                surface::floating(painter, whole, radius, opacity, palette, &state.style)?;
                self.layout.draw(gpu, painter, state, 0, hover)?;
            }
            if !editing {
                return Ok(());
            }
            // Un fondo tenue, para ver qué se coge.
            painter.fill(whole, radius, palette.accent, 0.08)?;
            painter.outline(whole, radius, palette.accent, 1.0)?;
            let close = self.close_area();
            painter.fill(close, close.height() as f32 / 2.0, palette.attention, 1.0)?;
            painter.label("✕", Font::Badge, close, palette.on_attention(), 1.0)
        })
    }

    /// Sin caja: lo dibujado, con su luz y su sombra.
    fn draw_bare(
        &self,
        gpu: &Gpu,
        painter: &Painter,
        state: &State,
        hover: Option<usize>,
    ) -> Result<()> {
        let style = &state.style;
        let palette = &state.palette;
        let accent = palette.accent;
        let light = surface::light(palette, style);
        let whole = self.whole();
        let projected = self.style.frame == WidgetFrame::Projection;
        painter.scanned(style.scanlines, whole, || {
            if projected {
                self.draw_beam(painter, accent)?;
            }
            painter.lit(light, |painter| {
                match self.style.frame {
                    WidgetFrame::Projection => self.draw_base(painter, accent)?,
                    WidgetFrame::Horizon => self.draw_floor(painter, palette)?,
                    WidgetFrame::Stripes => self.draw_stripes(painter, palette)?,
                    WidgetFrame::Rules => self.draw_rules(painter, accent)?,
                    WidgetFrame::Card | WidgetFrame::None => {}
                }
                self.layout.draw(gpu, painter, state, 0, hover)
            })
        })
    }

    /// Centro y radios de la base de un holograma.
    fn base(&self) -> ((f32, f32), (f32, f32)) {
        let unit = self.scale();
        let center = (
            self.rect.width() as f32 / 2.0,
            self.rect.height() as f32 - 20.0 * unit,
        );
        (center, (self.rect.width() as f32 * 0.27, 8.0 * unit))
    }

    fn draw_beam(&self, painter: &Painter, color: Rgb) -> Result<()> {
        let ((x, y), (wide, _)) = self.base();
        let edge = self.px(6) as f32;
        painter.beam(
            (x - wide, x + wide, y),
            (edge, self.rect.width() as f32 - edge, 0.0),
            color,
            0.34,
        )
    }

    fn draw_base(&self, painter: &Painter, color: Rgb) -> Result<()> {
        let (center, (wide, high)) = self.base();
        let unit = self.scale();
        painter.ellipse(center, (wide, high), 1.6 * unit, color, 0.95)?;
        painter.ellipse(center, (wide * 1.22, high * 1.35), unit, color, 0.3)?;
        painter.ellipse(center, (wide * 0.62, high * 0.55), 0.0, color, 0.55)
    }

    /// Rejilla en perspectiva: las líneas de fuga salen del centro y las
    /// horizontales se juntan al alejarse.
    fn draw_floor(&self, painter: &Painter, palette: &Palette) -> Result<()> {
        const FAN: i32 = 9;
        const DEEP: i32 = 6;
        let unit = self.scale();
        let (line, glow) = (palette.second.unwrap_or(palette.accent), palette.accent);
        let (left, right) = (10.0 * unit, self.rect.width() as f32 - 10.0 * unit);
        let bottom = self.rect.height() as f32 - 8.0 * unit;
        let top = bottom - (FLOOR - 10) as f32 * unit;
        let middle = (left + right) / 2.0;
        for step in -FAN..=FAN {
            let part = step as f32 / FAN as f32;
            let far = middle + part * (right - left) * 0.5;
            let near = middle + part * (right - left) * 1.5;
            // Las de los lados se salen: acaban donde acaba el suelo.
            let end = near.clamp(left, right);
            let share = if (near - far).abs() < 0.01 {
                1.0
            } else {
                (end - far) / (near - far)
            };
            let foot = (end, top + (bottom - top) * share);
            painter.line((far, top), foot, unit, line, 0.6)?;
        }
        for step in 1..=DEEP {
            let part = (step as f32 / DEEP as f32).powf(1.9);
            let y = top + (bottom - top) * part;
            painter.line((left, y), (right, y), unit, line, 0.35 + part * 0.4)?;
        }
        painter.line((left, top), (right, top), 2.0 * unit, glow, 1.0)
    }

    /// Tres franjas, cada una más corta que la de arriba.
    fn draw_stripes(&self, painter: &Painter, palette: &Palette) -> Result<()> {
        let end = palette.second.unwrap_or(palette.accent);
        let cool = Rgb::from_bytes(0x35, 0xD6, 0xD0);
        let bottom = self.rect.height() - self.px(STRIPES + 6);
        let side = self.px(HALO + 10);
        for (index, color) in (0..).zip([end, palette.accent, cool]) {
            let top = bottom + self.px(7) * index;
            let short = self.px(26) * index;
            let stripe = Rect {
                left: side + short,
                top,
                right: self.rect.width() - side - short,
                bottom: top + self.px(3),
            };
            painter.fill(stripe, self.px(2) as f32, color, 0.95)?;
        }
        Ok(())
    }

    /// Una línea arriba y otra abajo, con un rombo en medio.
    fn draw_rules(&self, painter: &Painter, color: Rgb) -> Result<()> {
        let unit = self.scale();
        let width = self.rect.width() as f32;
        let (middle, half) = (width / 2.0, width * 0.34);
        let (gap, gem) = (10.0 * unit, 3.5 * unit);
        for y in [11.0 * unit, self.rect.height() as f32 - 11.0 * unit] {
            for side in [-1.0, 1.0] {
                let (from, to) = (middle + gap * side, middle + half * side);
                painter.line((from, y), (to, y), unit, color, 0.8)?;
                painter.line(
                    (middle, y - gem),
                    (middle + gem * side, y),
                    unit,
                    color,
                    1.0,
                )?;
                painter.line(
                    (middle, y + gem),
                    (middle + gem * side, y),
                    unit,
                    color,
                    1.0,
                )?;
            }
        }
        Ok(())
    }

    /// Sin salirse de su monitor.
    fn place(&mut self, gpu: &Gpu, (width, height): (i32, i32)) -> Result<()> {
        let screen = self.monitor.rect;
        let offset = |logical| scale(logical, self.monitor.dpi);
        let fit = |start: i32, from: i32, to: i32| start.min(to).max(from);
        let left = screen.left + offset(self.config.x);
        let top = screen.top + offset(self.config.y) + self.shift;
        self.set_rect(
            gpu,
            sized(
                fit(left, screen.left, screen.right - width),
                fit(top, screen.top, screen.bottom - height),
                (width, height),
            ),
        )
    }

    fn set_rect(&mut self, gpu: &Gpu, rect: Rect) -> Result<()> {
        if rect == self.rect {
            return Ok(());
        }
        self.rect = rect;
        self.window.set_rect(rect)?;
        let size = (rect.width(), rect.height());
        gpu.resize(&mut self.canvas, size)?;
        if let Some(backdrop) = &self.backdrop {
            let size = SizeInt32 {
                Width: size.0,
                Height: size.1,
            };
            backdrop.resize(size, self.px(self.style.radius))?;
        }
        Ok(())
    }

    /// Sigue al puntero mientras se arrastra, en coordenadas de la pantalla.
    /// No vuelve a dibujar: solo se mueve la ventana.
    pub fn drag_to(&mut self, left: i32, top: i32, monitors: &[Monitor]) -> Result<()> {
        let size = (self.rect.width(), self.rect.height());
        let center = (left + size.0 / 2, top + size.1 / 2);
        let over = monitors
            .iter()
            .position(|monitor| monitor.rect.contains(center.0, center.1));
        if let Some(index) = over {
            self.config.monitor = index + 1;
            self.monitor = monitors[index];
        }
        let logical =
            |physical: i32| (f64::from(physical) * 96.0 / f64::from(self.monitor.dpi)).round();
        let snap = |physical: i32| (logical(physical) as i32 + GRID / 2).div_euclid(GRID) * GRID;
        let screen = self.monitor.rect;
        self.config.x = snap(left - screen.left);
        self.config.y = snap(top - screen.top);
        self.shift = 0;
        let offset = |logical| scale(logical, self.monitor.dpi);
        let rect = sized(
            (screen.left + offset(self.config.x)).clamp(screen.left, screen.right - size.0),
            (screen.top + offset(self.config.y)).clamp(screen.top, screen.bottom - size.1),
            size,
        );
        if rect != self.rect {
            self.rect = rect;
            self.window.set_rect(rect)?;
            if let Some(drawn) = &mut self.drawn {
                drawn.rect = rect;
            }
        }
        Ok(())
    }

    pub fn resize(&mut self, notches: i32) {
        self.config.zoom = clamp_zoom(self.config.zoom + notches as f32 * 0.1);
        self.drawn = None;
    }

    /// Devuelve si ha cambiado lo que se ve.
    pub fn pointer(&mut self, at: Option<(i32, i32)>) -> bool {
        let hover = at.and_then(|(x, y)| {
            let (x, y) = self.flat(x, y);
            self.hit_at(x, y)
        });
        let changed = hover != self.hover;
        self.hover = hover;
        changed
    }

    /// La orden que haya en ese punto, si no la puede atender él mismo.
    pub fn click(&mut self, gpu: &Gpu, x: i32, y: i32) -> Option<Command> {
        let (x, y) = self.flat(x, y);
        let hit = self.layout.hits[self.hit_at(x, y)?].clone();
        match hit.action {
            HitAction::Run(Command::Month(0)) => self.month = 0,
            HitAction::Run(Command::Month(months)) => self.month += months,
            HitAction::Run(command) => return Some(command),
            HitAction::Write => self.write(gpu, x - hit.area.left, y - hit.area.top),
            HitAction::Slide { .. } | HitAction::Tray(_) => {}
        }
        None
    }

    pub fn closes_at(&self, x: i32, y: i32) -> bool {
        let (x, y) = self.flat(x, y);
        self.close_area().contains(x, y)
    }

    /// Empieza a escribir, o lleva el cursor a ese punto del texto.
    fn write(&mut self, gpu: &Gpu, x: i32, y: i32) {
        if self.writing.is_none() {
            // SAFETY: Consulta de solo lectura.
            let previous = unsafe { GetForegroundWindow() };
            self.writing = Some((TextInput::lines(&self.config.text), previous));
            self.window.focus();
        }
        let width = self.memo_width();
        let scale = self.scale();
        if let Some((input, _)) = &mut self.writing {
            let at = (x as f32, y as f32);
            let index = gpu.index_at(input.text(), Font::Note, scale, width, at);
            input.place_caret(byte_at(input.text(), index));
        }
    }

    pub const fn is_writing(&self) -> bool {
        self.writing.is_some()
    }

    /// Guarda en la configuración lo escrito. Devuelve si ha cambiado.
    pub fn keep_text(&mut self) -> bool {
        match &self.writing {
            Some((input, _)) if input.text() != self.config.text => {
                input.text().clone_into(&mut self.config.text);
                true
            }
            _ => false,
        }
    }

    /// Deja de escribir y, si aún tiene el foco, lo devuelve.
    pub fn stop_writing(&mut self) {
        if let Some((_, previous)) = self.writing.take() {
            // SAFETY: Si la ventana anterior ya no existe, no hace nada.
            unsafe {
                if GetForegroundWindow() == self.hwnd() {
                    let _ = SetForegroundWindow(previous);
                }
            }
            self.settle();
        }
    }

    pub fn text(&mut self, letter: char) {
        if let Some((input, _)) = &mut self.writing {
            match letter {
                '\r' => input.insert("\n"),
                _ if letter.is_control() => {}
                _ => input.insert(letter.encode_utf8(&mut [0; 4])),
            }
        }
    }

    pub fn key(&mut self, gpu: &Gpu, key: Key) {
        let (hwnd, width, scale) = (self.hwnd(), self.memo_width(), self.scale());
        let Some((input, _)) = &mut self.writing else {
            return;
        };
        match VIRTUAL_KEY(key.code) {
            VK_LEFT => input.left(),
            VK_RIGHT => input.right(),
            VK_HOME if key.ctrl => input.home(),
            VK_END if key.ctrl => input.end(),
            VK_HOME => input.line_start(),
            VK_END => input.line_end(),
            VK_DELETE => input.delete(),
            VK_BACK if key.ctrl => input.backspace_word(),
            VK_BACK => input.backspace(),
            VK_A if key.ctrl => input.select_all(),
            code @ (VK_C | VK_X) if key.ctrl && input.is_selected() => {
                if clipboard::set(hwnd, input.text()).is_ok() && code == VK_X {
                    input.delete();
                }
            }
            VK_V if key.ctrl => {
                if let Some(text) = clipboard::get(hwnd) {
                    let start: String = text.chars().take(MAX_NOTE).collect();
                    input.insert(&start);
                }
            }
            code @ (VK_UP | VK_DOWN) => {
                let caret = utf16_length(input.before_caret());
                let (x, y, height) = gpu.caret_at(input.text(), Font::Note, scale, width, caret);
                let y = y + height * if code == VK_UP { -0.5 } else { 1.5 };
                let index = gpu.index_at(input.text(), Font::Note, scale, width, (x, y));
                input.place_caret(byte_at(input.text(), index));
            }
            _ => {}
        }
    }

    fn hit_at(&self, x: i32, y: i32) -> Option<usize> {
        let mut hits = self.layout.hits.iter();
        hits.position(|hit| hit.area.contains(x, y))
    }

    const fn whole(&self) -> Rect {
        Rect {
            left: 0,
            top: 0,
            right: self.rect.width(),
            bottom: self.rect.height(),
        }
    }

    fn close_area(&self) -> Rect {
        let (side, margin) = (self.px(CLOSE), self.px(6));
        let right = self.rect.width() - margin;
        Rect {
            left: right - side,
            top: margin,
            right,
            bottom: margin + side,
        }
    }

    fn width(&self) -> i32 {
        let design = self.config.design;
        let content = match self.config.kind {
            WidgetKind::Clock => match self.style.clock.after(design) {
                ClockDesign::Ring | ClockDesign::Hands => 256,
                ClockDesign::Sun => 280,
                ClockDesign::Digits if self.is_bare() => 420,
                ClockDesign::Digits => 320,
            },
            WidgetKind::Media => match self.media_design() {
                MediaDesign::Cover => 240,
                MediaDesign::Row => 340,
            },
            WidgetKind::Note => 260,
            WidgetKind::Calendar => 296,
            WidgetKind::System => match self.system_design() {
                SystemDesign::Bars => 260,
                SystemDesign::Arcs => 340,
                SystemDesign::Rings => 312,
            },
        };
        self.px(content + self.frame().padding * 2)
    }

    fn memo_width(&self) -> i32 {
        self.width() - view::sides(self.dpi(), self.frame())
    }

    fn frame(&self) -> Frame {
        Frame {
            padding: if self.is_bare() { HALO } else { 0 },
            radius: self.style.radius,
            bare: self.is_bare(),
        }
    }

    /// El tamaño elegido se aplica como si el monitor tuviera otra escala.
    fn dpi(&self) -> u32 {
        (self.monitor.dpi as f32 * self.config.zoom).round() as u32
    }

    fn px(&self, logical: i32) -> i32 {
        scale(logical, self.dpi())
    }

    fn scale(&self) -> f32 {
        self.dpi() as f32 / 96.0
    }
}

const fn sized(left: i32, top: i32, (width, height): (i32, i32)) -> Rect {
    Rect {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

fn short_date() -> String {
    clock::format_date("ddd d MMM", clock::today())
}

/// DirectWrite cuenta en unidades UTF-16.
fn utf16_length(text: &str) -> u32 {
    text.encode_utf16().count() as u32
}

fn byte_at(text: &str, units: u32) -> usize {
    let mut seen = 0;
    for (byte, letter) in text.char_indices() {
        if seen >= units {
            return byte;
        }
        seen += letter.len_utf16() as u32;
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_match_between_encodings() {
        let text = "añ🙂o";
        for (byte, _) in text.char_indices().chain([(text.len(), ' ')]) {
            assert_eq!(byte_at(text, utf16_length(&text[..byte])), byte);
        }
        // En mitad de un emoji se va al siguiente carácter.
        assert_eq!(byte_at(text, 3), text.len() - 1);
        assert_eq!(byte_at(text, 99), text.len());
    }
}
