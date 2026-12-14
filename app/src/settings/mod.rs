//! Ventana de ajustes. Solo existe mientras está abierta.
//!
//! No guarda nada: dice qué hay que cambiar y el shell lo escribe en los
//! archivos. Mientras se arrastra un control solo cambia la vista previa.

mod content;
mod preview;

use anyhow::Result;
use blazon_config::{Change, Config, Origin, Style};
use blazon_core::{
    Rect,
    color::{Palette, Rgb},
    input::TextInput,
    scale,
};
use blazon_win::{clipboard, monitors::Monitor};
use windows::Win32::{
    Foundation::{HINSTANCE, HWND},
    UI::{
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{
            VIRTUAL_KEY, VK_A, VK_BACK, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT,
            VK_RETURN, VK_RIGHT, VK_SPACE, VK_TAB, VK_UP, VK_V,
        },
        WindowsAndMessaging::GetForegroundWindow,
    },
};

use crate::{
    SETTINGS_CLASS,
    events::Key,
    panel::{
        content::{Command, Field, Target},
        controls::Sample,
        view::{Frame, HitAction, Layout},
    },
    render::{Canvas, Drawing, Font, Gpu, Painter},
    surface::{self, Skin},
    update::Status,
    window::Window,
};
use preview::Scene;

// Medidas en píxeles lógicos.
const SIZE: (i32, i32) = (1080, 760);
/// De aquí se arrastra la ventana, salvo el botón de cerrar.
pub const HEADER: i32 = 46;
pub const CLOSE: i32 = 46;
const PAGES: i32 = 168;
const PREVIEW: i32 = 400;
const MARGIN: i32 = 14;
const RADIUS: i32 = 12;
/// Lo que mueve un ajuste cada pulsación de las flechas.
const STEP: f32 = 0.02;
/// Contraste con el que aún se lee, en claridad percibida.
const READABLE: f32 = 0.35;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Themes,
    Colors,
    Letters,
    Effects,
    Widgets,
    Bar,
    System,
}

/// Cuál de los colores del tema se edita.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Accent,
    Second,
    Background,
    Text,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Knob {
    Hue,
    Saturation,
    Brightness,
    Tint,
    Variety,
    Weight,
    Glow,
    Shadow,
    Scanlines,
    Border,
    BarOpacity,
    PanelOpacity,
    PanelRadius,
    Tilt,
    CardRadius,
    CardOpacity,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Page(Page),
    Slot(Slot),
    Set(Change),
    SaveAs(String),
    Restore,
    Delete,
    Import,
    Export,
    EditWidgets,
    EditConfig,
    Startup(bool),
    CheckUpdates,
    Update,
}

/// Qué ha pasado con un clic o una tecla.
pub enum Outcome {
    Stay,
    Close,
    /// Así quedaría; aún no se guarda.
    Preview(Change),
    Run(Act),
}

/// Lo que los ajustes enseñan y no está en la configuración.
pub struct Facts {
    pub themes: Vec<Sample>,
    /// Nombre a la vista y valor.
    pub layouts: Vec<(String, String)>,
    pub origin: Origin,
    pub startup: bool,
    pub update: Status,
    pub text_fonts: Vec<String>,
    pub display_fonts: Vec<String>,
}

/// Dónde está el usuario.
struct Editing {
    page: Page,
    slot: Slot,
    /// Con un gris se perdería el tono: se guarda aparte del color.
    hsv: (f32, f32, f32),
    field: Option<(Field, TextInput)>,
    note: Option<&'static str>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Spot {
    Close,
    Page(usize),
    Body(usize),
}

/// La vista previa ya dibujada, y con qué: es lo más caro de la ventana y no
/// cambia al pasar el puntero o abrir otra página.
struct Preview {
    config: Config,
    palette: Palette,
    time: String,
    area: Rect,
    drawing: Option<Drawing>,
}

pub struct Settings {
    // Se sueltan en este orden: superficie y ventana.
    canvas: Canvas,
    window: Window,
    dpi: u32,
    size: (i32, i32),
    /// Con lo que se está arrastrando, aunque no se haya guardado.
    config: Config,
    palette: Palette,
    facts: Facts,
    editing: Editing,
    pages: Layout,
    body: Layout,
    preview: Option<Preview>,
    scroll: i32,
    hover: Option<Spot>,
    /// Ajuste que se arrastra y su recorrido.
    dragging: Option<(Knob, Rect)>,
    pending: Option<Change>,
}

impl Settings {
    /// Faltan [`Settings::draw`] y [`Settings::focus`] para que se vea.
    pub fn open(
        gpu: &Gpu,
        instance: HINSTANCE,
        monitor: Monitor,
        config: Config,
        palette: Palette,
        facts: Facts,
    ) -> Result<Self> {
        let dpi = monitor.dpi;
        let room = monitor.rect.inset(scale(40, dpi));
        let size = (
            scale(SIZE.0, dpi).min(room.width()),
            scale(SIZE.1, dpi).min(room.height()),
        );
        let left = room.left + (room.width() - size.0) / 2;
        let top = room.top + (room.height() - size.1) / 2;
        let rect = Rect {
            left,
            top,
            right: left + size.0,
            bottom: top + size.1,
        };
        let window = Window::independent(instance, SETTINGS_CLASS, rect)?;
        let empty = || Layout::new(Vec::new(), 0, dpi, Frame::default());
        Ok(Self {
            canvas: gpu.canvas(window.hwnd(), size)?,
            window,
            dpi,
            size,
            editing: Editing {
                page: Page::Themes,
                slot: Slot::Accent,
                hsv: palette.accent.hsv(),
                field: None,
                note: None,
            },
            config,
            palette,
            facts,
            pages: empty(),
            body: empty(),
            preview: None,
            scroll: 0,
            hover: None,
            dragging: None,
            pending: None,
        })
    }

    pub fn hwnd(&self) -> HWND {
        self.window.hwnd()
    }

    pub fn focus(&self) {
        self.window.focus();
    }

    pub fn has_focus(&self) -> bool {
        // SAFETY: Consulta de solo lectura.
        unsafe { GetForegroundWindow() == self.hwnd() }
    }

    /// Lo guardado ha cambiado. A mitad de un arrastre no se toca nada.
    pub fn update(&mut self, config: &Config, palette: Palette, facts: Facts) {
        self.facts = facts;
        if self.dragging.is_none() {
            self.show(config.clone(), palette);
        }
    }

    pub fn show(&mut self, config: Config, palette: Palette) {
        self.config = config;
        self.palette = palette;
        // Los controles siguen al color si ya no es el suyo.
        let color = content::shown(self.editing.slot, &self.palette);
        if Rgb::from_hsv(self.editing.hsv).to_hex() != color.to_hex() {
            self.editing.hsv = color.hsv();
        }
    }

    pub fn set_note(&mut self, note: &'static str) {
        self.editing.note = Some(note);
        self.scroll = 0;
    }

    /// La ventana ha pasado a un monitor con otra escala.
    pub fn rescale(&mut self, gpu: &Gpu) -> Result<()> {
        // SAFETY: Ventana propia.
        let dpi = unsafe { GetDpiForWindow(self.hwnd()) }.max(96);
        if dpi != self.dpi {
            let size = |side: i32| (f64::from(side) * f64::from(dpi) / f64::from(self.dpi)) as i32;
            self.size = (size(self.size.0), size(self.size.1));
            self.dpi = dpi;
            gpu.resize(&mut self.canvas, self.size)?;
        }
        Ok(())
    }

    fn spot_at(&self, x: i32, y: i32) -> Option<Spot> {
        if self.close_area().contains(x, y) {
            return Some(Spot::Close);
        }
        let find = |layout: &Layout, x, y| {
            let mut hits = layout.hits.iter();
            hits.position(|hit| hit.area.contains(x, y))
        };
        if x < self.px(PAGES) {
            return find(&self.pages, x, y - self.px(HEADER)).map(Spot::Page);
        }
        let area = self.body_area();
        if !area.contains(x, y) {
            return None;
        }
        find(&self.body, x - area.left, y - area.top + self.scroll).map(Spot::Body)
    }

    fn action(&self, spot: Spot) -> Option<&HitAction> {
        let hit = match spot {
            Spot::Close => None,
            Spot::Page(index) => self.pages.hits.get(index),
            Spot::Body(index) => self.body.hits.get(index),
        };
        hit.map(|hit| &hit.action)
    }

    /// Ajuste bajo el puntero, su recorrido y dónde está, de 0 a 100.
    fn knob(&self) -> Option<(Knob, Rect, u32)> {
        match self.action(self.hover?)? {
            HitAction::Slide {
                target: Target::Knob(knob),
                rail,
                percent,
            } => Some((*knob, *rail, *percent)),
            _ => None,
        }
    }

    /// Empieza a arrastrar si hay un ajuste en ese punto.
    pub fn press(&mut self, x: i32, y: i32) -> Outcome {
        self.cancel_drag();
        self.hover = self.spot_at(x, y);
        let Some((knob, rail, _)) = self.knob() else {
            return Outcome::Stay;
        };
        self.dragging = Some((knob, rail));
        self.editing.field = None;
        self.drag(x)
    }

    /// Se ha perdido el botón sin soltarlo aquí: no se guarda nada. Devuelve si
    /// se estaba arrastrando.
    pub fn cancel_drag(&mut self) -> bool {
        self.pending = None;
        self.dragging.take().is_some()
    }

    /// `None` si no hay nada que cambiar ni dibujar.
    pub fn pointer(&mut self, at: Option<(i32, i32)>) -> Option<Outcome> {
        if self.dragging.is_some() {
            return at.map(|(x, _)| self.drag(x));
        }
        let hover = at.and_then(|(x, y)| self.spot_at(x, y));
        let changed = hover != self.hover;
        self.hover = hover;
        changed.then_some(Outcome::Stay)
    }

    fn drag(&mut self, x: i32) -> Outcome {
        let Some((knob, rail)) = self.dragging else {
            return Outcome::Stay;
        };
        let x = x - self.body_area().left - rail.left;
        let change = self.turn(knob, x as f32 / rail.width().max(1) as f32);
        if self.pending.as_ref() == Some(&change) {
            return Outcome::Stay;
        }
        self.pending = Some(change.clone());
        Outcome::Preview(change)
    }

    fn turn(&mut self, knob: Knob, part: f32) -> Change {
        let part = part.clamp(0.0, 1.0);
        let hsv = &mut self.editing.hsv;
        match knob {
            // Al final vuelve a ser el rojo del principio.
            Knob::Hue => hsv.0 = part.min(0.999),
            Knob::Saturation => hsv.1 = part,
            Knob::Brightness => hsv.2 = part,
            _ => {}
        }
        content::change(knob, part, self.editing.slot, self.editing.hsv)
    }

    pub fn turn_to(&mut self, page: Page) {
        self.editing.page = page;
        self.scroll = 0;
    }

    /// Al soltar el botón izquierdo.
    pub fn click(&mut self, x: i32, y: i32) -> Outcome {
        if self.dragging.take().is_some() {
            let pending = self.pending.take();
            return pending.map_or(Outcome::Stay, |change| Outcome::Run(Act::Set(change)));
        }
        self.hover = self.spot_at(x, y);
        self.accept()
    }

    fn accept(&mut self) -> Outcome {
        self.editing.field = None;
        let Some(spot) = self.hover else {
            return Outcome::Stay;
        };
        if spot == Spot::Close {
            return Outcome::Close;
        }
        match self.action(spot).cloned() {
            Some(HitAction::Edit(field)) => self.edit(field),
            Some(HitAction::Run(Command::Act(act))) => {
                self.editing.note = None;
                match act {
                    Act::Page(page) => self.turn_to(page),
                    Act::Slot(slot) => {
                        self.editing.slot = slot;
                        self.editing.hsv = content::shown(slot, &self.palette).hsv();
                    }
                    act => return Outcome::Run(act),
                }
            }
            _ => {}
        }
        Outcome::Stay
    }

    /// Empieza a escribir, con lo que había seleccionado.
    fn edit(&mut self, field: Field) {
        let start = match field {
            Field::Hex => content::shown(self.editing.slot, &self.palette).to_hex(),
            Field::Author => self.config.about.author.clone(),
            Field::ThemeName => String::new(),
        };
        let mut input = TextInput::default();
        input.insert(&start);
        input.select_all();
        self.editing.field = Some((field, input));
    }

    pub fn text(&mut self, letter: char) {
        if let Some((_, input)) = &mut self.editing.field
            && !letter.is_control()
        {
            input.insert(letter.encode_utf8(&mut [0; 4]));
        }
    }

    pub fn key(&mut self, key: Key) -> Outcome {
        let code = VIRTUAL_KEY(key.code);
        if self.editing.field.is_some() {
            return self.field_key(code, key.ctrl);
        }
        match code {
            VK_ESCAPE => return Outcome::Close,
            VK_DOWN => self.step(1),
            VK_UP => self.step(-1),
            VK_TAB => self.step(if key.shift { -1 } else { 1 }),
            VK_LEFT => return self.nudge(-STEP),
            VK_RIGHT => return self.nudge(STEP),
            VK_RETURN => return self.accept(),
            // Al abrir un campo, el espacio se escribiría encima de su texto.
            VK_SPACE => {
                let edits = |spot| matches!(self.action(spot), Some(HitAction::Edit(_)));
                if !self.hover.is_some_and(edits) {
                    return self.accept();
                }
            }
            _ => {}
        }
        Outcome::Stay
    }

    fn field_key(&mut self, code: VIRTUAL_KEY, ctrl: bool) -> Outcome {
        let hwnd = self.hwnd();
        let Some((field, input)) = &mut self.editing.field else {
            return Outcome::Stay;
        };
        match code {
            VK_ESCAPE => self.editing.field = None,
            VK_RETURN => {
                let (field, text) = (*field, input.text().trim().to_owned());
                self.editing.field = None;
                self.editing.note = None;
                return self.written(field, text);
            }
            VK_LEFT => input.left(),
            VK_RIGHT => input.right(),
            VK_HOME => input.home(),
            VK_END => input.end(),
            VK_DELETE => input.delete(),
            VK_BACK if ctrl => input.backspace_word(),
            VK_BACK => input.backspace(),
            VK_A if ctrl => input.select_all(),
            VK_V if ctrl => {
                if let Some(text) = clipboard::get(hwnd) {
                    let start: String = text.trim().chars().take(60).collect();
                    input.insert(&start);
                }
            }
            _ => {}
        }
        Outcome::Stay
    }

    fn written(&self, field: Field, text: String) -> Outcome {
        match field {
            Field::ThemeName if text.is_empty() => Outcome::Stay,
            Field::ThemeName => Outcome::Run(Act::SaveAs(text)),
            Field::Author => Outcome::Run(Act::Set(Change::theme("about", "author", text))),
            Field::Hex => {
                let digits = text.trim_start_matches('#');
                // Lo que no es un color se deja como estaba.
                Rgb::from_hex(&format!("#{digits}")).map_or(Outcome::Stay, |color| {
                    Outcome::Run(Act::Set(content::set_color(self.editing.slot, color)))
                })
            }
        }
    }

    fn nudge(&mut self, by: f32) -> Outcome {
        self.knob().map_or(Outcome::Stay, |(knob, _, percent)| {
            // El grosor va a saltos mayores.
            let by = if knob == Knob::Weight { by * 3.2 } else { by };
            let change = self.turn(knob, percent as f32 / 100.0 + by);
            Outcome::Run(Act::Set(change))
        })
    }

    fn step(&mut self, by: isize) {
        let pages = (0..self.pages.hits.len()).map(Spot::Page);
        let body = (0..self.body.hits.len()).map(Spot::Body);
        let spots: Vec<Spot> = pages.chain(body).collect();
        let at = self
            .hover
            .and_then(|hover| spots.iter().position(|spot| *spot == hover));
        let next = at.map_or(0, |at| {
            (at as isize + by).rem_euclid(spots.len().max(1) as isize) as usize
        });
        self.hover = spots.get(next).copied();
        if let Some(Spot::Body(index)) = self.hover {
            // Que quede a la vista.
            let area = self.body.hits[index].area;
            let room = self.px(MARGIN);
            self.scroll = self
                .scroll
                .min(area.top - room)
                .max(area.bottom + room - self.body_area().height());
        }
    }

    pub fn wheel(&mut self, notches: i32) {
        self.scroll -= notches * self.px(64);
    }

    pub fn draw(&mut self, gpu: &Gpu, time: &str) -> Result<()> {
        let pages = vec![content::pages(self.editing.page)];
        let bare = Frame {
            padding: 6,
            radius: 8,
            bare: true,
        };
        self.pages = Layout::new(pages, self.px(PAGES), self.dpi, bare);
        let area = self.body_area();
        let cards = content::cards(&self.editing, &self.config, &self.palette, &self.facts);
        let frame = Frame {
            padding: 4,
            ..Frame::default()
        };
        self.body = Layout::new(cards, area.width(), self.dpi, frame);
        let hidden = self.body.height - area.height();
        self.scroll = self.scroll.clamp(0, hidden.max(0));

        // El tema que se edita puede ser ilegible; los ajustes, no.
        let palette = readable(self.palette);
        let style = Style {
            scanlines: 0.0,
            ..self.config.style.clone()
        };
        let skin = Skin {
            palette: &palette,
            style: &style,
        };
        let (pages_hover, body_hover) = match self.hover {
            Some(Spot::Page(index)) => (Some(index), None),
            Some(Spot::Body(index)) => (None, Some(index)),
            _ => (None, None),
        };
        let whole = Rect {
            left: 0,
            top: 0,
            right: self.size.0,
            bottom: self.size.1,
        };
        let mut preview = self.preview.take().filter(|preview| {
            preview.config == self.config
                && preview.palette == self.palette
                && preview.time == time
                && preview.area == self.preview_area()
        });
        gpu.draw(&self.canvas, self.scale(), |painter| {
            let radius = self.px(RADIUS) as f32;
            surface::floating(painter, whole, radius, 1.0, &palette, &style)?;
            self.draw_header(painter, &palette)?;
            painter.placed((0, self.px(HEADER)), self.scale(), |painter| {
                self.pages.draw(gpu, painter, skin, 0, pages_hover)
            })?;
            painter.clipped(area, || {
                painter.placed((area.left, area.top), self.scale(), |painter| {
                    self.body.draw(gpu, painter, skin, self.scroll, body_hover)
                })
            })?;
            self.draw_scrollbar(painter, &palette)?;
            let ready = match preview.take() {
                Some(ready) => ready,
                None => self.draw_preview(gpu, painter, time)?,
            };
            if let Some(drawing) = &ready.drawing {
                painter.show(drawing);
            }
            preview = Some(ready);
            Ok(())
        })?;
        self.preview = preview;
        Ok(())
    }

    fn draw_preview(&self, gpu: &Gpu, painter: &Painter, time: &str) -> Result<Preview> {
        let area = self.preview_area();
        let scene = Scene {
            gpu,
            skin: Skin {
                palette: &self.palette,
                style: &self.config.style,
            },
            config: &self.config,
            time,
        };
        Ok(Preview {
            config: self.config.clone(),
            palette: self.palette,
            time: time.to_owned(),
            area,
            drawing: painter.flatten(|painter| scene.draw(painter, area))?,
        })
    }

    fn draw_header(&self, painter: &Painter, palette: &Palette) -> Result<()> {
        let title = Rect {
            left: self.px(20),
            top: 0,
            right: self.size.0 - self.px(CLOSE),
            bottom: self.px(HEADER),
        };
        painter.label("Ajustes de Blazon", Font::Number, title, palette.text, 1.0)?;
        let close = self.close_area();
        if self.hover == Some(Spot::Close) {
            let inside = close.inset(self.px(7));
            painter.fill(inside, self.px(6) as f32, palette.attention, 0.9)?;
            return painter.glyph('\u{E711}', close, palette.on_attention());
        }
        painter.glyph('\u{E711}', close, palette.text)
    }

    /// Solo si hay más de lo que cabe.
    fn draw_scrollbar(&self, painter: &Painter, palette: &Palette) -> Result<()> {
        let area = self.body_area();
        if self.body.height <= area.height() {
            return Ok(());
        }
        let height = area.height() * area.height() / self.body.height;
        let top = area.top + area.height() * self.scroll / self.body.height;
        let bar = Rect {
            left: area.right + self.px(3),
            top,
            right: area.right + self.px(6),
            bottom: top + height,
        };
        painter.fill(bar, self.px(1) as f32, palette.text, 0.3)
    }

    fn close_area(&self) -> Rect {
        Rect {
            left: self.size.0 - self.px(CLOSE),
            top: 0,
            right: self.size.0,
            bottom: self.px(HEADER),
        }
    }

    fn preview_area(&self) -> Rect {
        Rect {
            left: self.size.0 - self.px(PREVIEW + MARGIN),
            top: self.px(HEADER + 4),
            right: self.size.0 - self.px(MARGIN),
            bottom: self.size.1 - self.px(MARGIN),
        }
    }

    fn body_area(&self) -> Rect {
        Rect {
            left: self.px(PAGES),
            top: self.px(HEADER),
            right: self.preview_area().left - self.px(MARGIN),
            bottom: self.size.1 - self.px(MARGIN - 4),
        }
    }

    fn px(&self, logical: i32) -> i32 {
        scale(logical, self.dpi)
    }

    fn scale(&self) -> f32 {
        self.dpi as f32 / 96.0
    }
}

fn readable(palette: Palette) -> Palette {
    let ground = palette.background.lightness();
    if (palette.text.lightness() - ground).abs() >= READABLE {
        return palette;
    }
    let level = if ground < 0.6 { 245 } else { 15 };
    Palette {
        text: Rgb::from_bytes(level, level, level),
        ..palette
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_stay_readable_with_any_theme() {
        let color = |hex| Rgb::from_hex(hex).unwrap();
        for (background, text) in [("#101010", "#151515"), ("#ffffff", "#eeeeee")] {
            let palette = Palette {
                background: color(background),
                text: color(text),
                ..Palette::new(color("#3fe0ff"), false, 0.5)
            };
            let fixed = readable(palette);
            let gap = fixed.text.lightness() - fixed.background.lightness();
            assert!(gap.abs() >= READABLE);
        }
    }
}
