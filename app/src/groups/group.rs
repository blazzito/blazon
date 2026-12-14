//! Un grupo: su ventana, detrás de todas las demás, y los iconos que reúne.

use anyhow::Result;
use blazon_config::{Group as Config, WidgetFrame, WidgetStyle};
use blazon_core::{
    Rect,
    groups::{Grid, Selection},
    scale,
};
use blazon_win::{desktop, drag::Door, monitors::Monitor, shell_items::Item};
use windows::{
    Graphics::SizeInt32,
    Win32::Foundation::{HINSTANCE, HWND},
};

use super::finder::{Finder, Wish};
use crate::{
    GROUP_CLASS,
    blur::{Backdrop, Blur},
    events::{self, Key},
    render::{Canvas, Font, Gpu, Painter},
    state::State,
    surface::{self, Skin},
    window::Window,
};

// Medidas en píxeles lógicos.
const HEADER: i32 = 36;
const PADDING: i32 = 10;
const CELL: (i32, i32) = (86, 92);
const ICON: i32 = 48;
/// Esquina de la que se tira para cambiar el tamaño.
const GRIP: i32 = 18;
/// Los grupos se alinean a esta cuadrícula, como los widgets.
const SNAP: i32 = 8;
/// De uno nuevo.
const COLUMNS: i32 = 4;
const ROWS: i32 = 4;
/// Del fondo, si el tema no dibuja tarjetas: sin él no se leerían los nombres.
const OPACITY: f32 = 0.55;

/// Tamaño lógico de uno nuevo con `count` iconos.
pub fn natural(count: usize) -> (i32, i32) {
    let rows = (count as i32 + COLUMNS - 1) / COLUMNS;
    (
        COLUMNS * CELL.0 + PADDING * 2,
        HEADER + rows.clamp(1, ROWS) * CELL.1 + PADDING,
    )
}

/// Lo que hay bajo el puntero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    Header,
    Fold,
    Find,
    Item(usize),
    Grip,
    Empty,
}

pub struct Group {
    // Se sueltan en este orden: superficie, desenfoque y ventana.
    canvas: Canvas,
    backdrop: Option<Backdrop>,
    /// Se cierra antes que la ventana.
    _door: Option<Door>,
    window: Window,
    pub config: Config,
    /// El nombre con el que está guardado, que puede estar cambiando.
    pub name: String,
    style: WidgetStyle,
    monitor: Monitor,
    rect: Rect,
    all: Vec<Item>,
    /// Los que se ven: todos o los que encuentra el buscador.
    items: Vec<Item>,
    finder: Option<Finder>,
    pub selection: Selection,
    /// En píxeles.
    scroll: i32,
    hover: Option<Spot>,
    /// Falta dibujarlo.
    stale: bool,
    shown: bool,
}

impl Group {
    /// Falta [`Group::refresh`] para que se vea.
    pub fn new(
        gpu: &Gpu,
        blur: Option<&Blur>,
        instance: HINSTANCE,
        style: WidgetStyle,
        config: Config,
        monitor: Monitor,
    ) -> Result<Self> {
        let rect = place(&config, &monitor);
        let window = Window::grounded(instance, GROUP_CLASS, rect)?;
        let backdrop = blur
            .filter(|_| style.blur)
            .and_then(|blur| blur.attach(window.hwnd()).ok());
        let group = Self {
            canvas: gpu.canvas(window.hwnd(), (rect.width(), rect.height()))?,
            backdrop,
            _door: Door::open(window.hwnd(), events::dropped).ok(),
            window,
            name: config.name.clone(),
            config,
            style,
            monitor,
            rect,
            all: Vec::new(),
            items: Vec::new(),
            finder: None,
            selection: Selection::default(),
            scroll: 0,
            hover: None,
            stale: true,
            shown: false,
        };
        group.fit_backdrop()?;
        Ok(group)
    }

    pub fn hwnd(&self) -> HWND {
        self.window.hwnd()
    }

    pub const fn rect(&self) -> Rect {
        self.rect
    }

    /// Si lo guardado en `config` es este grupo.
    pub fn is_of(&self, config: &Config) -> bool {
        config.class == self.config.class && (config.class.is_some() || config.name == self.name)
    }

    /// Lo que ocupa desplegado, aunque ahora no lo esté.
    pub fn whole_rect(&self) -> Rect {
        Rect {
            bottom: self.rect.top + self.px(self.config.height),
            ..self.rect
        }
    }

    /// Detrás de todo, salvo mientras se busca en él.
    pub fn settle(&self) {
        if self.finder.is_none() {
            desktop::settle(self.hwnd());
        }
    }

    pub fn set_items(&mut self, items: Vec<Item>) {
        if items != self.all {
            self.all = items;
            self.filter();
        }
    }

    fn filter(&mut self) {
        self.items = match &self.finder {
            Some(finder) => finder.filter(&self.all),
            None => self.all.clone(),
        };
        self.selection.clear();
        // Intro abrirá el primero.
        let searching = self.finder.as_ref().is_some_and(|it| !it.is_empty());
        if searching && !self.items.is_empty() {
            self.selection.click(0, false, false);
        }
        self.scroll = 0;
        self.hover = None;
        self.stale = true;
    }

    /// Se está escribiendo en él: lo que se busca o su nombre.
    pub const fn is_writing(&self) -> bool {
        self.finder.is_some()
    }

    pub fn start_naming(&mut self) {
        self.finder = Some(Finder::rename(&self.config.name));
        self.window.focus();
        self.stale = true;
    }

    /// Empieza a buscar o lo deja. Plegado no se vería lo encontrado.
    pub fn toggle_search(&mut self, gpu: &Gpu) -> Result<()> {
        if self.finder.is_some() {
            self.stop_search();
            return Ok(());
        }
        if self.config.collapsed {
            self.fold(gpu)?;
        }
        self.finder = Some(Finder::new());
        self.window.focus();
        self.filter();
        Ok(())
    }

    /// Deja de escribir, y se queda con el nombre si era eso.
    pub fn stop_search(&mut self) {
        if let Some(finder) = self.finder.take() {
            if let Some(name) = finder.name() {
                self.config.name = name;
            }
            finder.leave(self.hwnd());
            self.filter();
            self.settle();
        }
    }

    pub fn text(&mut self, letter: char) {
        let wish = self.finder.as_mut().map(|finder| finder.text(letter));
        if matches!(wish, Some(Wish::Search)) {
            self.filter();
        }
    }

    /// Devuelve lo que hay que abrir.
    pub fn key(&mut self, key: Key) -> Vec<String> {
        let hwnd = self.hwnd();
        let Some(finder) = &mut self.finder else {
            return Vec::new();
        };
        self.stale = true;
        match finder.key(hwnd, key) {
            Wish::Nothing => {}
            Wish::Search => self.filter(),
            Wish::Step(by) => self.step(by),
            Wish::Open if finder.is_naming() => self.stop_search(),
            Wish::Open => return self.chosen(),
            Wish::Close => {
                // Escapar deja el nombre como estaba.
                let name = self.config.name.clone();
                self.stop_search();
                self.config.name = name;
            }
        }
        Vec::new()
    }

    fn step(&mut self, by: isize) {
        let count = self.items.len() as isize;
        if count == 0 {
            return;
        }
        let next = match self.selection.iter().next() {
            Some(index) => (index as isize + by).rem_euclid(count),
            None => 0,
        } as usize;
        self.selection.click(next, false, false);
        // Que se vea.
        let (area, body) = (self.grid().area(next), self.body());
        self.scroll = self
            .scroll
            .min(area.top)
            .max(area.bottom - body.height())
            .max(0);
    }

    /// Hay que dibujarlo otra vez.
    pub const fn touch(&mut self) {
        self.stale = true;
    }

    pub fn restyle(&mut self, style: &WidgetStyle) {
        self.style = style.clone();
        self.stale = true;
    }

    /// Dibuja si ha cambiado algo y se ve.
    pub fn refresh(&mut self, gpu: &Gpu, state: &State) -> Result<()> {
        if !self.stale || (self.shown && desktop::is_covered(self.hwnd(), self.rect)) {
            return Ok(());
        }
        self.scroll_by(0);
        gpu.draw(&self.canvas, self.scale(), |painter| {
            self.draw(gpu, painter, state.skin())
        })?;
        self.stale = false;
        if !self.shown {
            self.shown = true;
            self.window.show();
        }
        Ok(())
    }

    fn draw(&self, gpu: &Gpu, painter: &Painter, skin: Skin) -> Result<()> {
        let Skin { palette, style } = skin;
        let whole = Rect {
            left: 0,
            top: 0,
            right: self.rect.width(),
            bottom: self.rect.height(),
        };
        let opacity = match self.style.frame {
            WidgetFrame::Card if self.backdrop.is_some() => self.style.opacity,
            WidgetFrame::Card => self.style.opacity.max(OPACITY),
            _ => OPACITY,
        };
        let radius = self.px(self.style.radius) as f32;
        surface::floating(painter, whole, radius, opacity, palette, style)?;
        self.draw_header(gpu, painter, skin)?;
        if self.config.collapsed {
            return Ok(());
        }

        let body = self.body();
        let grid = self.grid();
        painter.clipped(body, || {
            for (index, item) in self.items.iter().enumerate() {
                let cell = self.cell(grid, index);
                if cell.intersects(body) {
                    self.draw_item(painter, skin, item, index, cell)?;
                }
            }
            Ok(())
        })?;
        if self.all.is_empty() {
            let hint = "Arrastra aquí lo que quieras";
            painter.label(hint, Font::Caption, body, palette.text, 0.55)?;
        }
        self.draw_scrollbar(painter, skin, grid)?;
        if self.hover == Some(Spot::Grip) {
            let unit = self.scale();
            let (right, bottom) = (whole.right as f32 - 5.0, whole.bottom as f32 - 5.0);
            for step in [5.0, 9.0, 13.0] {
                let (from, to) = ((right - step * unit, bottom), (right, bottom - step * unit));
                painter.line(from, to, unit, palette.text, 0.6)?;
            }
        }
        Ok(())
    }

    fn draw_header(&self, gpu: &Gpu, painter: &Painter, skin: Skin) -> Result<()> {
        let palette = skin.palette;
        let (fold, find) = (self.fold_area(), self.find_area());
        let title = Rect {
            left: self.px(PADDING + 6),
            top: 0,
            right: find.left - self.px(32),
            bottom: self.px(HEADER),
        };
        match &self.finder {
            Some(finder) => finder.draw(gpu, painter, skin, self.scale(), title)?,
            None => {
                let name = &self.config.name;
                painter.label(name, Font::Heading, title, palette.accent, 1.0)?;
            }
        }
        let count = Rect {
            left: title.right,
            right: find.left,
            ..title
        };
        let number = self.items.len().to_string();
        painter.label(&number, Font::Small, count, palette.text, 0.55)?;
        let arrow = if self.config.collapsed {
            '\u{E70D}'
        } else {
            '\u{E70E}'
        };
        let lens = if self.finder.is_some() {
            '\u{E711}'
        } else {
            '\u{E721}'
        };
        for (spot, area, symbol) in [(Spot::Find, find, lens), (Spot::Fold, fold, arrow)] {
            if self.hover == Some(spot) {
                let round = area.height() as f32 / 2.0;
                painter.fill(area, round, palette.text, 0.12)?;
            }
            painter.placed((area.left, area.top), self.scale() * 0.75, |painter| {
                let side = Rect {
                    left: 0,
                    top: 0,
                    right: area.width(),
                    bottom: area.height(),
                };
                painter.glyph(symbol, side, palette.text)
            })?;
        }
        Ok(())
    }

    fn draw_item(
        &self,
        painter: &Painter,
        Skin { palette, style }: Skin,
        item: &Item,
        index: usize,
        cell: Rect,
    ) -> Result<()> {
        let chosen = self.selection.has(index);
        if chosen || self.hover == Some(Spot::Item(index)) {
            let back = cell.inset(self.px(2));
            let radius = self.px(6) as f32;
            let opacity = if chosen { 0.3 } else { 0.14 };
            painter.fill(back, radius, palette.accent, opacity)?;
            if chosen {
                painter.outline(back, radius, palette.accent, 0.6)?;
            }
        }
        let side = self.px(ICON);
        let left = cell.left + (cell.width() - side) / 2;
        let top = cell.top + self.px(7);
        let picture = Rect {
            left,
            top,
            right: left + side,
            bottom: top + side,
        };
        let tint = style.tinted.then_some(palette.accent);
        painter.icon(&item.path, picture, palette.text, tint)?;
        let name = Rect {
            left: cell.left + self.px(4),
            top: picture.bottom + self.px(3),
            right: cell.right - self.px(4),
            bottom: cell.bottom - self.px(1),
        };
        painter.label(&item.name, Font::Tile, name, palette.text, 1.0)
    }

    /// Solo si hay más de lo que cabe.
    fn draw_scrollbar(&self, painter: &Painter, skin: Skin, grid: Grid) -> Result<()> {
        let body = self.body();
        let total = grid.height();
        if total <= body.height() {
            return Ok(());
        }
        let height = body.height() * body.height() / total;
        let top = body.top + body.height() * self.scroll / total;
        let bar = Rect {
            left: body.right + self.px(3),
            top,
            right: body.right + self.px(6),
            bottom: top + height,
        };
        painter.fill(bar, self.px(1) as f32, skin.palette.text, 0.35)
    }

    /// Donde van los iconos.
    fn body(&self) -> Rect {
        let padding = self.px(PADDING);
        Rect {
            left: padding,
            top: self.px(HEADER),
            right: self.rect.width() - padding,
            bottom: self.rect.height() - padding,
        }
    }

    fn fold_area(&self) -> Rect {
        let side = self.px(24);
        let top = (self.px(HEADER) - side) / 2;
        let right = self.rect.width() - top;
        Rect {
            left: right - side,
            top,
            right,
            bottom: top + side,
        }
    }

    fn find_area(&self) -> Rect {
        let fold = self.fold_area();
        let step = fold.width() + self.px(2);
        Rect {
            left: fold.left - step,
            right: fold.right - step,
            ..fold
        }
    }

    fn grip(&self) -> Rect {
        let (right, bottom) = (self.rect.width(), self.rect.height());
        Rect {
            left: right - self.px(GRIP),
            top: bottom - self.px(GRIP),
            right,
            bottom,
        }
    }

    fn grid(&self) -> Grid {
        let cell = (self.px(CELL.0), self.px(CELL.1));
        Grid::new(self.body().width(), cell, self.items.len())
    }

    /// Una casilla, en la ventana y con lo que se haya desplazado.
    fn cell(&self, grid: Grid, index: usize) -> Rect {
        let (area, body) = (grid.area(index), self.body());
        Rect {
            left: body.left + area.left,
            top: body.top + area.top - self.scroll,
            right: body.left + area.right,
            bottom: body.top + area.bottom - self.scroll,
        }
    }

    pub fn spot(&self, x: i32, y: i32) -> Spot {
        if self.fold_area().contains(x, y) {
            return Spot::Fold;
        }
        if self.find_area().contains(x, y) {
            return Spot::Find;
        }
        if y < self.px(HEADER) {
            return Spot::Header;
        }
        if self.grip().contains(x, y) {
            return Spot::Grip;
        }
        let body = self.body();
        if !body.contains(x, y) {
            return Spot::Empty;
        }
        self.grid()
            .at(x - body.left, y - body.top + self.scroll)
            .map_or(Spot::Empty, Spot::Item)
    }

    pub fn pointer(&mut self, at: Option<(i32, i32)>) {
        let hover = at
            .map(|(x, y)| self.spot(x, y))
            .filter(|spot| !matches!(spot, Spot::Header | Spot::Empty));
        if hover != self.hover {
            self.hover = hover;
            self.stale = true;
        }
    }

    /// Las claves de los elegidos.
    pub fn chosen_keys(&self) -> Vec<String> {
        self.selection
            .iter()
            .filter_map(|index| Some(self.items.get(index)?.key.clone()))
            .collect()
    }

    /// Las rutas de los elegidos.
    pub fn chosen(&self) -> Vec<String> {
        self.selection
            .iter()
            .filter_map(|index| Some(self.items.get(index)?.path.clone()))
            .collect()
    }

    pub fn clear_selection(&mut self) {
        self.stale |= self.selection.clear();
    }

    /// Positivo hacia abajo, en píxeles lógicos.
    pub fn scroll_by(&mut self, distance: i32) {
        let hidden = self.grid().height() - self.body().height();
        let scroll = (self.scroll + self.px(distance)).clamp(0, hidden.max(0));
        if scroll != self.scroll {
            self.scroll = scroll;
            self.hover = None;
            self.stale = true;
        }
    }

    pub fn fold(&mut self, gpu: &Gpu) -> Result<()> {
        self.stop_search();
        self.config.collapsed = !self.config.collapsed;
        self.selection.clear();
        self.fit(gpu)
    }

    /// Lo lleva a un punto de la pantalla, sin salirse de los monitores.
    pub fn move_to(
        &mut self,
        gpu: &Gpu,
        (left, top): (i32, i32),
        monitors: &[Monitor],
    ) -> Result<()> {
        let (width, height) = (self.rect.width(), self.rect.height());
        let center = (left + width / 2, top + self.px(HEADER) / 2);
        let over = monitors
            .iter()
            .position(|monitor| monitor.rect.contains(center.0, center.1));
        if let Some(index) = over {
            self.config.monitor = index + 1;
            self.monitor = monitors[index];
        }
        let screen = self.monitor.rect;
        let left = left.min(screen.right - width).max(screen.left);
        let top = top.min(screen.bottom - height).max(screen.top);
        self.config.x = snap(left - screen.left, self.monitor.dpi);
        self.config.y = snap(top - screen.top, self.monitor.dpi);
        self.fit(gpu)
    }

    /// Lleva la esquina de abajo a un punto de la pantalla.
    pub fn stretch_to(&mut self, gpu: &Gpu, right: i32, bottom: i32) -> Result<()> {
        let dpi = self.monitor.dpi;
        let smallest = (CELL.0 * 2 + PADDING * 2, HEADER + CELL.1 + PADDING);
        self.config.width = snap(right - self.rect.left, dpi).max(smallest.0);
        self.config.height = snap(bottom - self.rect.top, dpi).max(smallest.1);
        self.fit(gpu)
    }

    /// Pone la ventana como diga la configuración.
    fn fit(&mut self, gpu: &Gpu) -> Result<()> {
        let rect = place(&self.config, &self.monitor);
        if rect == self.rect {
            return Ok(());
        }
        let size = (rect.width(), rect.height());
        let moved = size == (self.rect.width(), self.rect.height());
        self.rect = rect;
        self.window.set_rect(rect)?;
        if moved {
            return Ok(());
        }
        gpu.resize(&mut self.canvas, size)?;
        self.stale = true;
        self.fit_backdrop()
    }

    fn fit_backdrop(&self) -> Result<()> {
        if let Some(backdrop) = &self.backdrop {
            let size = SizeInt32 {
                Width: self.rect.width(),
                Height: self.rect.height(),
            };
            backdrop.resize(size, self.px(self.style.radius))?;
        }
        Ok(())
    }

    fn px(&self, logical: i32) -> i32 {
        scale(logical, self.monitor.dpi)
    }

    fn scale(&self) -> f32 {
        self.monitor.dpi as f32 / 96.0
    }
}

fn snap(physical: i32, dpi: u32) -> i32 {
    let logical = (f64::from(physical) * 96.0 / f64::from(dpi)).round() as i32;
    (logical + SNAP / 2).div_euclid(SNAP) * SNAP
}

/// Lo que ocupa desplegado uno guardado.
pub fn whole_place(config: &Config, monitors: &[Monitor]) -> Rect {
    let index = config.monitor.clamp(1, monitors.len().max(1)) - 1;
    let open = Config {
        collapsed: false,
        ..config.clone()
    };
    monitors
        .get(index)
        .map_or_else(Rect::default, |monitor| place(&open, monitor))
}

/// Dentro de su monitor, aunque la configuración diga otra cosa.
fn place(config: &Config, monitor: &Monitor) -> Rect {
    let screen = monitor.rect;
    let px = |logical: i32| scale(logical.clamp(-20_000, 20_000), monitor.dpi);
    let height = if config.collapsed {
        HEADER
    } else {
        config.height
    };
    let width = px(config.width).min(screen.width()).max(1);
    let height = px(height).min(screen.height()).max(1);
    let left = (screen.left + px(config.x))
        .min(screen.right - width)
        .max(screen.left);
    let top = (screen.top + px(config.y))
        .min(screen.bottom - height)
        .max(screen.top);
    Rect {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}
