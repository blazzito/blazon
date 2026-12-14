//! Ventana del launcher: un campo de texto y la lista de lo encontrado.
//!
//! Se crea al abrirla y se destruye al cerrarla: cerrada no ocupa memoria.

use anyhow::Result;
use blazon_config::Launcher as LauncherConfig;
use blazon_core::{Rect, input::TextInput, scale};
use blazon_win::{clipboard, monitors::Monitor};
use windows::{
    Graphics::SizeInt32,
    Win32::{
        Foundation::{HINSTANCE, HWND},
        UI::{
            Input::KeyboardAndMouse::{
                VIRTUAL_KEY, VK_A, VK_BACK, VK_C, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME,
                VK_LEFT, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_TAB, VK_UP, VK_V,
            },
            WindowsAndMessaging::{GetForegroundWindow, SetForegroundWindow},
        },
    },
};

use crate::{
    LAUNCHER_CLASS,
    blur::{Backdrop, Blur},
    catalog::{Catalog, Choice, Found},
    events::Key,
    render::{Canvas, Font, Gpu, Painter},
    state::State,
    surface,
    window::Window,
};

// Medidas en píxeles lógicos.
const FIELD: i32 = 56;
const ROW: i32 = 44;
const PADDING: i32 = 8;
const ICON: i32 = 28;
const PLACEHOLDER: &str = "Busca una aplicación, un comando o calcula";
/// Nadie busca un documento entero.
const MAX_PASTE: usize = 200;

/// Qué hay que hacer tras una tecla o un clic.
pub enum Outcome {
    Stay,
    Close,
    Run { found: Found, admin: bool },
}

pub struct Launcher {
    // Se sueltan en este orden: superficie, desenfoque y ventana.
    canvas: Canvas,
    backdrop: Option<Backdrop>,
    window: Window,
    config: LauncherConfig,
    monitor: Monitor,
    /// Ventana activa antes de abrirlo.
    previous: HWND,
    input: TextInput,
    found: Vec<Found>,
    selected: usize,
    /// Primera fila a la vista.
    first: usize,
    /// La fila elegida espera una segunda confirmación.
    confirming: bool,
    /// El puntero solo elige cuando se mueve, no cuando la lista pasa por él.
    pointer: Option<(i32, i32)>,
    /// Alto del panel, que encoge con la lista. La ventana no cambia.
    height: i32,
}

impl Launcher {
    pub fn open(
        gpu: &Gpu,
        blur: Option<&Blur>,
        instance: HINSTANCE,
        config: LauncherConfig,
        monitor: Monitor,
        catalog: &Catalog,
        state: &State,
    ) -> Result<Self> {
        let px = |logical| scale(logical, monitor.dpi);
        let width = px(config.width).min(monitor.rect.width());
        let height = px(FIELD + PADDING * 2 + ROW * config.rows);
        let left = monitor.rect.left + (monitor.rect.width() - width) / 2;
        let top = monitor.rect.top + (monitor.rect.height() - height).max(0) * 2 / 5;
        let rect = Rect {
            left,
            top,
            right: left + width,
            bottom: top + height,
        };
        // SAFETY: Consulta de solo lectura.
        let previous = unsafe { GetForegroundWindow() };
        let window = Window::focusable(instance, LAUNCHER_CLASS, rect)?;
        let backdrop = blur
            .filter(|_| config.blur && config.opacity < 1.0)
            .and_then(|blur| blur.attach(window.hwnd()).ok());
        let mut launcher = Self {
            canvas: gpu.canvas(window.hwnd(), (width, height))?,
            backdrop,
            window,
            config,
            monitor,
            previous,
            input: TextInput::default(),
            found: Vec::new(),
            selected: 0,
            first: 0,
            confirming: false,
            pointer: None,
            height: 0,
        };
        launcher.search(catalog);
        launcher.draw(gpu, state)?;
        gpu.present()?;
        launcher.window.focus();
        Ok(launcher)
    }

    pub fn hwnd(&self) -> HWND {
        self.window.hwnd()
    }

    /// Al cerrarse no devolverá el foco: lo va a tomar otra ventana, y un juego
    /// a pantalla completa saldría y se escondería otra vez.
    pub fn forget_previous(&mut self) {
        self.previous = HWND::default();
    }

    /// Devuelve el foco a quien lo tenía, si nadie lo ha tomado ya.
    pub fn close(self) {
        // SAFETY: Si la ventana anterior ya no existe, no hace nada.
        unsafe {
            if GetForegroundWindow() == self.hwnd() {
                let _ = SetForegroundWindow(self.previous);
            }
        }
    }

    /// Busca de nuevo, porque cambió el texto o la lista de aplicaciones.
    pub fn search(&mut self, catalog: &Catalog) {
        self.found = catalog.search(self.input.text());
        self.selected = 0;
        self.first = 0;
        self.confirming = false;
    }

    pub fn text(&mut self, catalog: &Catalog, letter: char) {
        if !letter.is_control() {
            self.input.insert(letter.encode_utf8(&mut [0; 4]));
            self.search(catalog);
        }
    }

    pub fn key(&mut self, catalog: &Catalog, key: Key) -> Outcome {
        let before = self.input.text().len();
        let page = self.config.rows as isize;
        let selected = self.selected as isize;
        match VIRTUAL_KEY(key.code) {
            VK_ESCAPE => return Outcome::Close,
            VK_RETURN => return self.accept(key.ctrl && key.shift),
            VK_DOWN => self.step(1),
            VK_UP => self.step(-1),
            VK_TAB => self.step(if key.shift { -1 } else { 1 }),
            VK_NEXT => self.move_to(selected + page),
            VK_PRIOR => self.move_to(selected - page),
            VK_LEFT => self.input.left(),
            VK_RIGHT => self.input.right(),
            VK_HOME => self.input.home(),
            VK_END => self.input.end(),
            VK_DELETE => self.input.delete(),
            VK_BACK if key.ctrl => self.input.backspace_word(),
            VK_BACK => self.input.backspace(),
            VK_A if key.ctrl => self.input.select_all(),
            VK_C if key.ctrl && self.input.is_selected() => {
                let _ = clipboard::set(self.hwnd(), self.input.text());
            }
            VK_V if key.ctrl => {
                if let Some(text) = clipboard::get(self.hwnd()) {
                    let start: String = text.chars().take(MAX_PASTE).collect();
                    self.input.insert(&start);
                    self.search(catalog);
                }
            }
            _ => {}
        }
        if self.input.text().len() != before {
            self.search(catalog);
        }
        Outcome::Stay
    }

    /// Devuelve si ha cambiado algo.
    pub fn pointer(&mut self, x: i32, y: i32) -> bool {
        let moved = self
            .pointer
            .replace((x, y))
            .is_some_and(|old| old != (x, y));
        match self.row_at(x, y) {
            Some(row) if moved && row != self.selected => {
                self.selected = row;
                self.confirming = false;
                true
            }
            _ => false,
        }
    }

    pub fn click(&mut self, x: i32, y: i32) -> Outcome {
        // Bajo una lista corta, la ventana tiene una parte transparente.
        // Pulsarla es pulsar fuera.
        if y >= self.height {
            return Outcome::Close;
        }
        match self.row_at(x, y) {
            Some(row) => {
                self.confirming &= row == self.selected;
                self.selected = row;
                self.accept(false)
            }
            None => Outcome::Stay,
        }
    }

    /// Mueve la lista, y con ella la fila elegida si se sale de la vista.
    pub fn scroll(&mut self, rows: i32) {
        let visible = self.config.rows as usize;
        let last = self.found.len().saturating_sub(visible);
        self.first = self.first.saturating_add_signed(rows as isize).min(last);
        self.selected = self
            .selected
            .clamp(self.first, self.first + visible - 1)
            .min(self.found.len().saturating_sub(1));
        self.confirming = false;
    }

    fn accept(&mut self, admin: bool) -> Outcome {
        let Some(found) = self.found.get(self.selected) else {
            return Outcome::Stay;
        };
        if found.choice.needs_confirmation() && !self.confirming {
            self.confirming = true;
            return Outcome::Stay;
        }
        Outcome::Run {
            found: found.clone(),
            admin,
        }
    }

    /// Una fila más allá del final se vuelve al principio.
    fn step(&mut self, by: isize) {
        let count = self.found.len() as isize;
        if count > 0 {
            self.move_to((self.selected as isize + by).rem_euclid(count));
        }
    }

    fn move_to(&mut self, row: isize) {
        let last = self.found.len().saturating_sub(1);
        self.selected = (row.max(0) as usize).min(last);
        let visible = self.config.rows as usize;
        self.first = self
            .first
            .clamp((self.selected + 1).saturating_sub(visible), self.selected);
        self.confirming = false;
    }

    fn row_at(&self, x: i32, y: i32) -> Option<usize> {
        let visible = self.found.len().min(self.config.rows as usize);
        (0..visible)
            .find(|&line| self.row_area(line).contains(x, y))
            .map(|line| self.first + line)
    }

    fn row_area(&self, line: usize) -> Rect {
        let top = self.px(FIELD + PADDING + ROW * line as i32);
        Rect {
            left: self.px(PADDING),
            top,
            right: self.width() - self.px(PADDING),
            bottom: top + self.px(ROW),
        }
    }

    pub fn draw(&mut self, gpu: &Gpu, state: &State) -> Result<()> {
        let lines = self.found.len().clamp(1, self.config.rows as usize);
        let height = self.px(FIELD + PADDING * 2 + ROW * lines as i32);
        let radius = self.px(self.config.radius);
        if height != self.height {
            self.height = height;
            if let Some(backdrop) = &self.backdrop {
                let size = SizeInt32 {
                    Width: self.width(),
                    Height: height,
                };
                backdrop.resize(size, radius)?;
            }
        }
        let opacity = if self.config.blur && self.backdrop.is_none() {
            // Lo de detrás, sin desenfocar, estorba al leer.
            1.0
        } else {
            self.config.opacity
        };
        let palette = &state.palette;
        gpu.draw(&self.canvas, self.scale(), |painter| {
            let panel = Rect {
                left: 0,
                top: 0,
                right: self.width(),
                bottom: height,
            };
            surface::floating(
                painter,
                panel,
                radius as f32,
                opacity,
                palette,
                &state.style,
            )?;
            self.draw_field(gpu, painter, state)?;
            let line = Rect {
                top: self.px(FIELD),
                bottom: self.px(FIELD) + self.px(1),
                ..panel
            };
            painter.fill(line, 0.0, palette.text, 0.10)?;
            if self.found.is_empty() {
                let area = Rect {
                    left: self.px(FIELD),
                    ..self.row_area(0)
                };
                return painter.label("Sin resultados", Font::Row, area, palette.text, 0.6);
            }
            let visible = self.found.iter().enumerate().skip(self.first);
            for (line, (index, found)) in visible.take(lines).enumerate() {
                let selected = index == self.selected;
                self.draw_row(gpu, painter, state, found, selected, self.row_area(line))?;
            }
            Ok(())
        })
    }

    fn draw_field(&self, gpu: &Gpu, painter: &Painter, state: &State) -> Result<()> {
        let palette = &state.palette;
        let field = Rect {
            left: self.px(FIELD),
            top: 0,
            right: self.width() - self.px(20),
            bottom: self.px(FIELD),
        };
        let glass = Rect {
            left: 0,
            right: field.left,
            ..field
        };
        painter.glyph('\u{E721}', glass, palette.text)?;
        let width = |text| gpu.measure(text, Font::Input, self.scale()).0.ceil() as i32;
        let caret = width(self.input.before_caret());
        // Un texto más largo que el campo se desplaza hasta que se ve el cursor.
        let hidden = (caret + self.px(2) - field.width()).max(0);
        let text = Rect {
            left: field.left - hidden,
            // Con sitio de sobra: lo que no cabe lo recorta el campo.
            right: field.left + width(self.input.text()) + self.px(40),
            ..field
        };
        painter.clipped(field, || {
            if self.input.text().is_empty() {
                let area = Rect {
                    left: field.left + self.px(4),
                    ..field
                };
                painter.label(PLACEHOLDER, Font::Input, area, palette.text, 0.5)?;
            }
            if self.input.is_selected() {
                let mark = Rect {
                    right: text.left + caret,
                    ..text.inset_vertical(self.px(15))
                };
                painter.fill(mark, self.px(3) as f32, palette.accent, 0.4)?;
            }
            painter.label(self.input.text(), Font::Input, text, palette.text, 1.0)?;
            let line = Rect {
                left: text.left + caret,
                right: text.left + caret + self.px(2),
                ..text.inset_vertical(self.px(16))
            };
            painter.fill(line, 0.0, palette.accent, 1.0)
        })
    }

    fn draw_row(
        &self,
        gpu: &Gpu,
        painter: &Painter,
        state: &State,
        found: &Found,
        selected: bool,
        area: Rect,
    ) -> Result<()> {
        let palette = &state.palette;
        if selected {
            let stops = [(0.0, palette.accent, 0.24), (1.0, palette.accent, 0.06)];
            painter.gradient_along(area, self.px(8) as f32, &stops)?;
        }
        let inset = (area.height() - self.px(ICON)) / 2;
        let left = area.left + self.px(10);
        let picture = Rect {
            left,
            right: left + self.px(ICON),
            ..area.inset_vertical(inset)
        };
        let tint = (state.style.tinted && !selected).then_some(palette.accent);
        match (&found.choice, found.symbol) {
            (Choice::App(app), None) => painter.icon(app, picture, palette.text, tint)?,
            (_, symbol) => painter.glyph(symbol.unwrap_or('\u{E756}'), picture, palette.text)?,
        }
        let (hint, color, opacity) = if selected && self.confirming {
            ("Intro otra vez para confirmar", palette.attention, 1.0)
        } else {
            (found.hint, palette.text, 0.6)
        };
        let hint_width = gpu.measure(hint, Font::Hint, self.scale()).0.ceil() as i32;
        let right = area.right - self.px(14);
        let hint_area = Rect {
            left: right - hint_width - self.px(1),
            right,
            ..area
        };
        if found.new && color == palette.text {
            let badge = hint_area.inset_vertical(self.px(11));
            let badge = Rect {
                left: badge.left - self.px(9),
                right: badge.right + self.px(9),
                ..badge
            };
            let radius = badge.height() as f32 / 2.0;
            painter.fill(badge, radius, palette.accent, 0.22)?;
            painter.outline(badge, radius, palette.accent, 0.8)?;
            painter.label(hint, Font::Hint, hint_area, palette.accent, 1.0)?;
        } else {
            painter.label(hint, Font::Hint, hint_area, color, opacity)?;
        }
        let name = Rect {
            left: picture.right + self.px(12),
            right: hint_area.left - self.px(12),
            ..area
        };
        painter.label(&found.name, Font::Row, name, palette.text, 1.0)
    }

    fn width(&self) -> i32 {
        self.px(self.config.width).min(self.monitor.rect.width())
    }

    fn px(&self, logical: i32) -> i32 {
        scale(logical, self.monitor.dpi)
    }

    fn scale(&self) -> f32 {
        self.monitor.dpi as f32 / 96.0
    }
}
