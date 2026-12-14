//! Una barra: su ventana, su espacio reservado y sus elementos.

use anyhow::Result;
use blazon_config::{Bar as BarConfig, Mode, Style, Tasks, Visibility};
use blazon_core::{Edge, Rect, layout, scale};
use blazon_win::{
    appbar::AppBar,
    monitors::{self, Monitor},
};
use windows::{
    Graphics::SizeInt32,
    Win32::{
        Foundation::{HINSTANCE, HWND, POINT},
        Graphics::Gdi::HMONITOR,
        UI::WindowsAndMessaging::GetCursorPos,
    },
};

use crate::{
    BAR_CLASS,
    blur::{Backdrop, Blur},
    events::WM_APPBAR,
    log,
    modules::{self, Action, Content, Item},
    panel::Anchor,
    render::{Canvas, Font, Gpu, Painter},
    state::{Mark, Scope, State},
    surface,
    window::{self, Window},
};

// Medidas en píxeles lógicos.
const PADDING: i32 = 6;
const GAP: i32 = 2;
const DOT: i32 = 18;
const DOT_ACTIVE: i32 = 32;
const DOT_THICKNESS: i32 = 8;
/// Mientras se arrastra algo, para acertar con facilidad.
const DOT_TARGET: i32 = 44;
/// Con menos opacidad que esta, el tema no quiere fondo.
const CLEAR: f32 = 0.15;
/// Lo que queda a la vista de una barra oculta, para poder llamarla.
const PEEK: i32 = 2;

/// Dónde va una barra.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub edge: Edge,
    /// Forma parte de un marco: sus líneas no casarían con las esquinas.
    pub framed: bool,
    pub monitor: Monitor,
}

pub struct Bar {
    // Se sueltan en este orden: superficie, reserva, desenfoque y ventana.
    canvas: Canvas,
    appbar: AppBar,
    backdrop: Option<Backdrop>,
    window: Window,
    config: BarConfig,
    edge: Edge,
    framed: bool,
    monitor: Monitor,
    /// Franja concedida por Explorer, márgenes incluidos.
    strip: Rect,
    rect: Rect,
    items: Vec<(Item, Rect)>,
    hover: Option<usize>,
    /// Hay algo a pantalla completa en este monitor: no se dibuja.
    covered: bool,
    /// Solo con `autohide`.
    tucked: bool,
    /// El centro es del notch.
    hollow: bool,
}

impl Bar {
    /// Aparece ya en su sitio previsto; falta [`Bar::place`] para reservarlo.
    pub fn new(
        gpu: &Gpu,
        blur: Option<&Blur>,
        instance: HINSTANCE,
        config: BarConfig,
        Place {
            edge,
            framed,
            monitor,
        }: Place,
        state: &State,
    ) -> Result<Self> {
        let start = Rect {
            right: monitor.rect.left + 1,
            bottom: monitor.rect.top + 1,
            ..monitor.rect
        };
        let window = Window::new(instance, BAR_CLASS, start)?;
        let backdrop = match blur {
            Some(blur)
                if config.blur && config.opacity.unwrap_or(state.style.bar_opacity) < 1.0 =>
            {
                blur.attach(window.hwnd())
                    .inspect_err(|error| log(&format!("barra sin desenfoque: {error:#}")))
                    .ok()
            }
            _ => None,
        };
        let mut bar = Self {
            canvas: gpu.canvas(window.hwnd(), (1, 1))?,
            appbar: AppBar::register(window.hwnd(), WM_APPBAR),
            backdrop,
            window,
            tucked: config.visibility == Visibility::Autohide,
            config,
            edge,
            framed,
            monitor,
            strip: Rect::default(),
            rect: Rect::default(),
            items: Vec::new(),
            hover: None,
            covered: false,
            hollow: false,
        };
        bar.strip = bar.edge().strip(monitor.rect, bar.thickness());
        bar.refresh(gpu, state)?;
        bar.window.show();
        Ok(bar)
    }

    pub fn hwnd(&self) -> HWND {
        self.window.hwnd()
    }

    pub fn monitor(&self) -> HMONITOR {
        self.monitor.handle
    }

    /// Pantalla a la que se limitan las ventanas, si no las muestra todas.
    pub fn tasks_monitor(&self) -> Option<HMONITOR> {
        self.scope().monitor
    }

    fn scope(&self) -> Scope {
        let everything = match self.config.tasks {
            Tasks::All => true,
            Tasks::Main => self.monitor.is_primary(),
            Tasks::Monitor => false,
        };
        Scope {
            monitor: (!everything).then_some(self.monitor.handle),
            unopened: everything || self.config.tasks == Tasks::Monitor,
        }
    }

    /// Pide su sitio a Explorer y, si no es el que tenía, se mueve a él.
    /// Explorer avisa muchas veces sin que cambie nada.
    pub fn place(&mut self, gpu: &Gpu, state: &State) -> Result<()> {
        let thickness = self.thickness();
        let strip = if self.config.visibility == Visibility::Always {
            self.appbar
                .reserve(self.monitor.rect, self.edge(), thickness)
        } else {
            self.edge().strip(self.monitor.rect, thickness)
        };
        if strip == self.strip {
            return Ok(());
        }
        self.strip = strip;
        self.refresh(gpu, state)
    }

    /// Windows ha dejado de respetar su sitio: las ventanas maximizadas
    /// quedarían debajo.
    pub fn is_forgotten(&self) -> bool {
        self.config.visibility == Visibility::Always
            && monitors::work_area(self.monitor.handle)
                .is_some_and(|free| free.intersects(self.strip))
    }

    /// Reserva de nuevo el espacio, por si Windows lo ha olvidado.
    pub fn reclaim(&mut self, gpu: &Gpu, state: &State) -> Result<()> {
        self.appbar.forget();
        self.place(gpu, state)
    }

    /// Recalcula los elementos y su posición, y dibuja.
    pub fn refresh(&mut self, gpu: &Gpu, state: &State) -> Result<()> {
        if self.covered {
            return Ok(());
        }
        let vertical = self.edge().is_vertical();
        let groups = self.groups(state);
        let lengths = groups.each_ref().map(|group| {
            group
                .iter()
                .map(|item| self.length(gpu, state, item))
                .collect::<Vec<i32>>()
        });
        let (padding, gap) = (self.px(PADDING), self.px(GAP));

        let mut rect = self.strip.inset(self.margin());
        let available = if vertical {
            rect.height()
        } else {
            rect.width()
        };
        let mut length = available;
        if self.config.mode == Mode::Island {
            length = layout::fit(padding, gap, &lengths).min(available);
            let offset = (available - length) / 2;
            if vertical {
                rect.top += offset;
                rect.bottom = rect.top + length;
            } else {
                rect.left += offset;
                rect.right = rect.left + length;
            }
        }

        let positions = layout::arrange(length, padding, gap, &lengths);
        self.items.clear();
        for ((items, lengths), starts) in groups.into_iter().zip(&lengths).zip(&positions) {
            for ((item, &length), &start) in items.into_iter().zip(lengths).zip(starts) {
                let area = if vertical {
                    Rect {
                        left: 0,
                        top: start,
                        right: rect.width(),
                        bottom: start + length,
                    }
                } else {
                    Rect {
                        left: start,
                        top: 0,
                        right: start + length,
                        bottom: rect.height(),
                    }
                };
                self.items.push((item, area));
            }
        }
        if self.hover.is_some_and(|index| index >= self.items.len()) {
            self.hover = None;
        }

        if rect != self.rect {
            self.rect = rect;
            self.move_window()?;
            gpu.resize(&mut self.canvas, (rect.width(), rect.height()))?;
            if let Some(backdrop) = &self.backdrop {
                let size = SizeInt32 {
                    Width: rect.width(),
                    Height: rect.height(),
                };
                backdrop.resize(size, self.radius())?;
            }
        }
        self.draw(gpu, state)
    }

    /// Elemento y acción bajo un punto de la ventana.
    pub fn action_at(&self, x: i32, y: i32) -> Option<&Action> {
        self.index_at(x, y).map(|index| &self.items[index].0.action)
    }

    /// Dónde está en la pantalla el elemento que hace `action`.
    pub fn anchor(&self, action: &Action) -> Option<Anchor> {
        let (_, area) = self.items.iter().find(|(item, _)| item.action == *action)?;
        Some(Anchor {
            edge: self.edge(),
            bar: self.rect,
            item: Rect {
                left: self.rect.left + area.left,
                top: self.rect.top + area.top,
                right: self.rect.left + area.right,
                bottom: self.rect.top + area.bottom,
            },
            monitor: self.monitor,
        })
    }

    /// Ese punto de la pantalla, si está en la barra, en sus coordenadas.
    pub fn local(&self, x: i32, y: i32) -> Option<(i32, i32)> {
        let inside = self.rect.contains(x, y) && !self.covered;
        inside.then(|| (x - self.rect.left, y - self.rect.top))
    }

    /// Junto al puntero, para lo que no abre un elemento.
    pub fn anchor_at_pointer(&self) -> Anchor {
        let (x, y) = window::cursor();
        let (left, top) = (
            x.clamp(self.rect.left, self.rect.right - 1),
            y.clamp(self.rect.top, self.rect.bottom - 1),
        );
        Anchor {
            edge: self.edge(),
            bar: self.rect,
            item: Rect {
                left,
                top,
                right: left + 1,
                bottom: top + 1,
            },
            monitor: self.monitor,
        }
    }

    /// Acción del elemento bajo el puntero.
    pub fn hovered(&self) -> Option<&Action> {
        self.hover.map(|index| &self.items[index].0.action)
    }

    pub fn pointer(&mut self, gpu: &Gpu, state: &State, at: Option<(i32, i32)>) -> Result<()> {
        if self.tucked && at.is_some() {
            self.tucked = false;
            self.move_window()?;
        }
        let hover = at.and_then(|(x, y)| self.index_at(x, y));
        if hover == self.hover || self.covered {
            return Ok(());
        }
        self.hover = hover;
        self.draw(gpu, state)
    }

    pub fn autohides(&self) -> bool {
        self.config.visibility == Visibility::Autohide
    }

    /// Esconde la barra, salvo que el puntero haya vuelto.
    pub fn tuck(&mut self) -> Result<()> {
        let mut pointer = POINT::default();
        // SAFETY: Estructura local.
        unsafe { GetCursorPos(&mut pointer)? };
        if self.autohides() && !self.tucked && !self.rect.contains(pointer.x, pointer.y) {
            self.tucked = true;
            self.move_window()?;
        }
        Ok(())
    }

    /// Deja el centro libre para el notch, o lo recupera.
    pub fn set_hollow(&mut self, gpu: &Gpu, state: &State, hollow: bool) -> Result<()> {
        if hollow == self.hollow {
            return Ok(());
        }
        self.hollow = hollow;
        self.refresh(gpu, state)
    }

    /// Se aparta de las aplicaciones a pantalla completa, y vuelve después.
    pub fn set_covered(&mut self, gpu: &Gpu, state: &State, covered: bool) -> Result<()> {
        if covered == self.covered {
            return Ok(());
        }
        self.covered = covered;
        self.window.set_on_top(!covered)?;
        self.refresh(gpu, state)
    }

    fn groups(&self, state: &State) -> [Vec<Item>; 3] {
        let scope = self.scope();
        let mut groups = [&self.config.start, &self.config.center, &self.config.end].map(|group| {
            group
                .iter()
                .flat_map(|&module| modules::items(module, state, scope))
                .collect::<Vec<Item>>()
        });
        if self.hollow {
            groups[1].clear();
        }
        if state.warning().is_some() {
            groups[0].push(modules::warning());
        }
        if state.update.is_some() {
            groups[0].push(modules::update());
        }
        groups
    }

    /// Lo que ocupa un elemento a lo largo de la barra.
    fn length(&self, gpu: &Gpu, state: &State, item: &Item) -> i32 {
        match &item.content {
            Content::Glyph(_) | Content::Image(_) | Content::Warning => {
                self.px((self.config.size * 5 / 6).max(30))
            }
            Content::App { .. } => self.px(self.config.size - 2),
            Content::Dot if state.carrying => self.px(DOT_TARGET),
            Content::Dot if item.active => self.px(DOT_ACTIVE),
            Content::Dot => self.px(DOT),
            Content::Clock => {
                let lines = self.clock(state);
                let along = lines.iter().map(|(text, font)| {
                    let (width, height) = gpu.measure(text, *font, self.scale());
                    if self.edge().is_vertical() {
                        height
                    } else {
                        width
                    }
                });
                let length = if self.edge().is_vertical() {
                    along.sum::<f32>()
                } else {
                    along.fold(0.0, f32::max)
                };
                length.ceil() as i32 + self.px(16)
            }
        }
    }

    /// Líneas del reloj según el sitio que haya.
    fn clock(&self, state: &State) -> Vec<(String, Font)> {
        if self.edge().is_vertical() {
            return state
                .time
                .split([':', ' ', '\u{202F}', '\u{A0}'])
                .filter(|part| !part.is_empty())
                .map(|part| (part.to_owned(), Font::Strong))
                .collect();
        }
        let both = !state.date.is_empty();
        if both && self.config.size >= 40 {
            return vec![
                (state.time.clone(), Font::Strong),
                (state.date.clone(), Font::Small),
            ];
        }
        let text = if both {
            format!("{}   {}", state.date, state.time)
        } else {
            state.time.clone()
        };
        vec![(text, Font::Strong)]
    }

    fn draw(&self, gpu: &Gpu, state: &State) -> Result<()> {
        let palette = &state.palette;
        gpu.draw(&self.canvas, self.scale(), |painter| {
            let area = Rect {
                left: 0,
                top: 0,
                right: self.rect.width(),
                bottom: self.rect.height(),
            };
            let opacity = self.opacity(&state.style);
            match self.config.mode {
                Mode::Docked if self.framed => {
                    painter.fill(area, 0.0, palette.background, opacity)?;
                }
                Mode::Docked => {
                    surface::docked(painter, area, self.edge, opacity, palette, &state.style)?;
                }
                Mode::Floating | Mode::Island => {
                    let radius = self.radius() as f32;
                    surface::floating(painter, area, radius, opacity, palette, &state.style)?;
                }
            }
            let items = |painter: &Painter| {
                for (index, (item, area)) in self.items.iter().enumerate() {
                    let hover = self.hover == Some(index);
                    self.draw_item(gpu, painter, state, item, *area, hover)?;
                }
                Ok(())
            };
            if opacity > CLEAR {
                return items(painter);
            }
            // Directamente sobre el fondo de pantalla: hace falta contraste.
            painter.lit(surface::light(palette, &state.style), items)
        })
    }

    fn draw_item(
        &self,
        gpu: &Gpu,
        painter: &Painter,
        state: &State,
        item: &Item,
        area: Rect,
        hover: bool,
    ) -> Result<()> {
        let palette = &state.palette;
        if item.content != Content::Dot && (hover || item.active) {
            let tint = if hover { 0.14 } else { 0.08 };
            let inset = area.inset(self.px(3));
            if state.style.brackets {
                painter.fill(inset, 0.0, palette.accent, tint)?;
                painter.brackets(inset, self.px(6), palette.accent, 0.4 + tint * 3.0)?;
            } else {
                painter.fill(inset, self.px(8) as f32, palette.text, tint)?;
            }
        }
        match &item.content {
            Content::Glyph(symbol) => painter.glyph(*symbol, area, palette.text),
            Content::Image(image) => {
                let side = self.px(16);
                let place = centered(area, side, side, false);
                match image {
                    Some(image) => painter.image(image, place),
                    None => painter.glyph('\u{ECAA}', place, palette.text),
                }
            }
            Content::Warning => painter.glyph('\u{E7BA}', area, palette.attention),
            Content::Clock => {
                let lines = self.clock(state);
                painter.lines(&lines, area, palette.text)
            }
            Content::Dot if state.carrying => {
                let place = area.inset(self.px(3));
                let radius = self.px(6) as f32;
                let (color, opacity, text) = if hover && !item.active {
                    (palette.accent, 1.0, palette.background)
                } else {
                    (palette.text, 0.16, palette.text)
                };
                painter.fill(place, radius, color, opacity)?;
                let Action::Desktop(index) = item.action else {
                    return Ok(());
                };
                let number = (index + 1).to_string();
                let opacity = if item.active { 0.45 } else { 1.0 };
                painter.label(&number, Font::Small, place, text, opacity)
            }
            Content::Dot => {
                let mark = centered(
                    area,
                    self.px(DOT_THICKNESS),
                    self.px(if item.active {
                        DOT_ACTIVE - 10
                    } else {
                        DOT_THICKNESS
                    }),
                    self.edge().is_vertical(),
                );
                let (color, opacity) = match (item.active, hover) {
                    (true, _) => (palette.accent, 1.0),
                    (false, true) => (palette.text, 0.7),
                    (false, false) => (palette.text, 0.35),
                };
                painter.fill(mark, self.px(DOT_THICKNESS) as f32 / 2.0, color, opacity)
            }
            Content::App {
                app,
                windows,
                flashing,
                mark,
            } => {
                let side = self.px(self.config.size / 2);
                let picture = centered(area, side, side, false);
                // Bajo el puntero, con sus colores.
                let tint = (state.style.tinted && !hover).then_some(palette.accent);
                painter.icon(app, picture, palette.text, tint)?;
                if let Some(mark) = mark {
                    self.draw_mark(gpu, painter, state, mark, picture)?;
                }
                if *windows == 0 {
                    return Ok(());
                }
                let (color, opacity) = match (flashing, item.active) {
                    (true, _) => (palette.attention, 1.0),
                    (false, true) => (palette.accent, 1.0),
                    (false, false) => (palette.text, 0.45),
                };
                let length = self.px(match (item.active, windows) {
                    (true, _) => 16,
                    (false, 1) => 5,
                    (false, _) => 10,
                });
                let mark = self.marker(area, length);
                painter.fill(mark, self.px(3) as f32 / 2.0, color, opacity)
            }
        }
    }

    /// El aviso, sobre la esquina superior derecha del icono.
    fn draw_mark(
        &self,
        gpu: &Gpu,
        painter: &Painter,
        state: &State,
        mark: &Mark,
        icon: Rect,
    ) -> Result<()> {
        let palette = &state.palette;
        let corner = (icon.right + self.px(4), icon.top - self.px(5));
        let place = |width: i32, height: i32| Rect {
            left: corner.0 - width,
            top: corner.1,
            right: corner.0,
            bottom: corner.1 + height,
        };
        match mark {
            Mark::Image(image) => {
                let side = self.px(16);
                painter.image(image, place(side, side))
            }
            Mark::Text(text) if text.is_empty() => {
                let side = self.px(9);
                painter.fill(place(side, side), side as f32 / 2.0, palette.attention, 1.0)
            }
            Mark::Text(text) => {
                let height = self.px(15);
                let width = gpu.measure(text, Font::Badge, self.scale()).0.ceil() as i32;
                let area = place((width + self.px(8)).max(height), height);
                painter.fill(area, height as f32 / 2.0, palette.attention, 1.0)?;
                painter.label(text, Font::Badge, area, palette.on_attention(), 1.0)
            }
        }
    }

    /// Marca de "abierta", en el lado del elemento que da al borde.
    fn marker(&self, area: Rect, length: i32) -> Rect {
        let thickness = self.px(3);
        let middle = centered(area, thickness, length, self.edge().is_vertical());
        let side = self.edge().strip(area.inset(self.px(4)), thickness);
        if self.edge().is_vertical() {
            Rect {
                left: side.left,
                right: side.right,
                ..middle
            }
        } else {
            Rect {
                top: side.top,
                bottom: side.bottom,
                ..middle
            }
        }
    }

    fn move_window(&self) -> Result<()> {
        let rect = if self.tucked {
            let edge = self.edge().strip(self.monitor.rect, self.px(PEEK));
            if self.edge().is_vertical() {
                Rect {
                    left: edge.left,
                    right: edge.right,
                    ..self.rect
                }
            } else {
                Rect {
                    top: edge.top,
                    bottom: edge.bottom,
                    ..self.rect
                }
            }
        } else {
            self.rect
        };
        self.window.set_rect(rect)
    }

    fn index_at(&self, x: i32, y: i32) -> Option<usize> {
        self.items
            .iter()
            .position(|(_, area)| area.contains(x, y))
            .filter(|_| !self.tucked)
    }

    fn edge(&self) -> Edge {
        self.edge
    }

    /// Grosor de la franja reservada, márgenes incluidos.
    fn thickness(&self) -> i32 {
        self.px(self.config.size) + self.margin() * 2
    }

    fn margin(&self) -> i32 {
        match self.config.mode {
            Mode::Docked => 0,
            Mode::Floating | Mode::Island => self.px(self.config.margin),
        }
    }

    /// Franja que ocupa en su borde, si está pegada a él y siempre a la vista.
    pub fn docked_strip(&self) -> Option<(Edge, Rect)> {
        let fixed = self.config.mode == Mode::Docked && !self.autohides();
        fixed.then(|| (self.edge(), self.strip))
    }

    /// El sitio que ocupa siempre, pegada al borde o separada de él.
    pub fn reserved_strip(&self) -> Option<(Edge, Rect)> {
        (!self.autohides()).then(|| (self.edge(), self.strip))
    }

    /// Sin el desenfoque que pide el tema, un fondo muy transparente no se
    /// leería: se hace casi opaco.
    pub fn opacity(&self, style: &Style) -> f32 {
        let opacity = self.config.opacity.unwrap_or(style.bar_opacity);
        if self.config.blur && self.backdrop.is_none() && opacity > CLEAR {
            opacity.max(if style.glow > 0.0 { 0.75 } else { 0.92 })
        } else {
            opacity
        }
    }

    fn radius(&self) -> i32 {
        match self.config.mode {
            Mode::Docked => 0,
            Mode::Floating | Mode::Island => self.px(self.config.radius),
        }
    }

    fn px(&self, logical: i32) -> i32 {
        scale(logical, self.monitor.dpi)
    }

    fn scale(&self) -> f32 {
        self.monitor.dpi as f32 / 96.0
    }
}

/// Rectángulo centrado en `area`; `length` va a lo largo de la barra.
fn centered(area: Rect, thickness: i32, length: i32, vertical: bool) -> Rect {
    let (width, height) = if vertical {
        (thickness, length)
    } else {
        (length, thickness)
    };
    let left = area.left + (area.width() - width) / 2;
    let top = area.top + (area.height() - height) / 2;
    Rect {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}
