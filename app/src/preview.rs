//! Miniaturas en vivo de las ventanas de una aplicación, al dejar el puntero
//! sobre su icono en una barra. Solo existen mientras se usan y nunca quitan el
//! foco a la ventana activa.

use anyhow::Result;
use blazon_config::Launcher as Style;
use blazon_core::{Edge, Rect, scale};
use blazon_win::{tasks, thumbnails::Thumbnail};
use windows::{
    Graphics::SizeInt32,
    Win32::{
        Foundation::{HINSTANCE, HWND},
        Graphics::Gdi::HMONITOR,
    },
};

use crate::{
    PREVIEW_CLASS,
    blur::{Backdrop, Blur},
    events,
    panel::Anchor,
    render::{Canvas, Font, Gpu},
    state::State,
    surface,
    window::{self, Window},
};

// Medidas en píxeles lógicos.
const CARD: (i32, i32) = (232, 172);
const HEADER: i32 = 36;
const PADDING: i32 = 6;
/// Entre la miniatura y el borde de su tarjeta.
const INSET: i32 = 8;
const ICON: i32 = 18;
const BIG_ICON: i32 = 48;
const CLOSE: i32 = 28;
const MARGIN: i32 = 8;

/// Hay que quedarse un momento: cruzar la barra no las abre.
const DWELL_MS: u32 = 400;
/// Para poder ir del icono a las miniaturas.
const LINGER_MS: u32 = 300;

/// Windows guarda poco más que el título de algunas ventanas minimizadas.
const USEFUL: i32 = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Waiting,
    Open,
    Leaving,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    Window(HWND),
    Close(HWND),
}

struct Card {
    hwnd: HWND,
    area: Rect,
    thumbnail: Option<Thumbnail>,
}

pub struct Preview {
    // Se sueltan en este orden: miniaturas, superficie, desenfoque y ventana.
    cards: Vec<Card>,
    canvas: Canvas,
    backdrop: Option<Backdrop>,
    window: Window,
    style: Style,
    app: String,
    /// Pantalla a la que se limitan las ventanas, si la barra no las enseña
    /// todas.
    scope: Option<HMONITOR>,
    anchor: Anchor,
    rect: Rect,
    phase: Phase,
    hover: Option<Spot>,
}

impl Preview {
    /// Empieza a contar; no se ve hasta que pase el tiempo.
    pub fn new(
        gpu: &Gpu,
        blur: Option<&Blur>,
        instance: HINSTANCE,
        style: Style,
        app: String,
        (anchor, scope): (Anchor, Option<HMONITOR>),
    ) -> Result<Self> {
        let window = Window::new(instance, PREVIEW_CLASS, anchor.item)?;
        let backdrop = blur
            .filter(|_| style.blur && style.opacity < 1.0)
            .and_then(|blur| blur.attach(window.hwnd()).ok());
        events::schedule_tick(window.hwnd(), DWELL_MS);
        Ok(Self {
            cards: Vec::new(),
            canvas: gpu.canvas(window.hwnd(), (1, 1))?,
            backdrop,
            window,
            style,
            app,
            scope,
            anchor,
            rect: Rect::default(),
            phase: Phase::Waiting,
            hover: None,
        })
    }

    pub fn hwnd(&self) -> HWND {
        self.window.hwnd()
    }

    /// El puntero está en el icono de `app`. Si ya se veían las de otra, se
    /// cambian sin esperar. Devuelve si hay que dibujar.
    pub fn point(&mut self, app: &str, anchor: Anchor, scope: Option<HMONITOR>) -> bool {
        let other = self.app != app || self.anchor.item != anchor.item;
        if other {
            app.clone_into(&mut self.app);
            self.anchor = anchor;
            self.scope = scope;
            self.hover = None;
            if self.phase == Phase::Waiting {
                events::schedule_tick(self.hwnd(), DWELL_MS);
            }
        }
        self.stay();
        other
    }

    fn stay(&mut self) {
        if self.phase == Phase::Leaving {
            events::stop_tick(self.hwnd());
            self.phase = Phase::Open;
        }
    }

    /// El puntero se ha ido. Devuelve si ya se puede cerrar.
    pub fn leave(&mut self) -> bool {
        if self.phase == Phase::Open {
            self.phase = Phase::Leaving;
            events::schedule_tick(self.hwnd(), LINGER_MS);
        }
        self.phase == Phase::Waiting
    }

    /// Ha pasado el tiempo. Devuelve si se cierra.
    pub fn tick(&mut self) -> bool {
        events::stop_tick(self.hwnd());
        let (x, y) = window::cursor();
        match self.phase {
            Phase::Waiting if self.anchor.item.contains(x, y) => self.phase = Phase::Open,
            Phase::Waiting => return true,
            Phase::Leaving if self.rect.contains(x, y) || self.anchor.item.contains(x, y) => {
                self.phase = Phase::Open;
            }
            Phase::Leaving => return true,
            Phase::Open => {}
        }
        false
    }

    /// Devuelve si hay que dibujar.
    pub fn pointer(&mut self, at: Option<(i32, i32)>) -> bool {
        if at.is_some() {
            self.stay();
        } else {
            self.leave();
        }
        let hover = at.and_then(|(x, y)| self.spot_at(x, y));
        let changed = hover != self.hover;
        self.hover = hover;
        changed
    }

    pub fn spot_at(&self, x: i32, y: i32) -> Option<Spot> {
        let card = self.cards.iter().find(|card| card.area.contains(x, y))?;
        Some(if self.close_area(card.area).contains(x, y) {
            Spot::Close(card.hwnd)
        } else {
            Spot::Window(card.hwnd)
        })
    }

    /// Devuelve si sigue habiendo algo que enseñar.
    pub fn draw(&mut self, gpu: &Gpu, state: &State) -> Result<bool> {
        let mut windows = state.windows_of(&self.app, self.scope);
        // La lista va de la más reciente a la menos: cambiarían de sitio.
        windows.sort_by_key(|window| window.hwnd.0 as usize);
        if windows.is_empty() {
            return Ok(false);
        }
        if self.phase == Phase::Waiting {
            return Ok(true);
        }
        self.place(gpu, &windows.iter().map(|w| w.hwnd).collect::<Vec<_>>())?;
        let visible: Vec<bool> = self
            .cards
            .iter()
            .zip(&windows)
            .map(|(card, window)| self.show_thumbnail(card, window))
            .collect();

        let opacity = if self.style.blur && self.backdrop.is_none() {
            1.0
        } else {
            self.style.opacity
        };
        let radius = self.px(self.style.radius) as f32;
        let dpi = self.anchor.monitor.dpi as f32 / 96.0;
        let palette = &state.palette;
        gpu.draw(&self.canvas, dpi, |painter| {
            let whole = self.rect.at_origin();
            surface::floating(painter, whole, radius, opacity, palette, &state.style)?;
            let round = (radius - self.px(PADDING) as f32).max(0.0);
            for ((card, window), visible) in self.cards.iter().zip(&windows).zip(&visible) {
                let area = card.area.inset(self.px(1));
                let closing = self.hover == Some(Spot::Close(card.hwnd));
                let hover = closing || self.hover == Some(Spot::Window(card.hwnd));
                if hover {
                    painter.fill(area, round, palette.accent, 0.18)?;
                } else if window.active {
                    painter.fill(area, round, palette.text, 0.07)?;
                }
                let header = Rect {
                    left: area.left + self.px(INSET),
                    bottom: area.top + self.px(HEADER),
                    ..area
                };
                let icon = Rect {
                    right: header.left + self.px(ICON),
                    ..header.inset_vertical((header.height() - self.px(ICON)) / 2)
                };
                painter.icon(&self.app, icon, palette.text, None)?;
                let title = Rect {
                    left: icon.right + self.px(INSET),
                    right: area.right - self.px(if hover { CLOSE + 4 } else { INSET }),
                    ..header
                };
                painter.label(&window.title, Font::Row, title, palette.text, 1.0)?;
                if hover {
                    let close = self.close_area(card.area);
                    if closing {
                        painter.fill(close, self.px(6) as f32, palette.text, 0.16)?;
                    }
                    painter.glyph('\u{E711}', close, palette.text)?;
                }
                if !visible {
                    let size = self.px(BIG_ICON);
                    let big = self.scene(area).fitted(size, size);
                    painter.icon(&self.app, big, palette.text, None)?;
                }
            }
            Ok(())
        })?;
        self.window.show();
        Ok(true)
    }

    /// Coloca la miniatura con su proporción. Devuelve si se ve.
    fn show_thumbnail(&self, card: &Card, window: &tasks::Window) -> bool {
        let Some(thumbnail) = &card.thumbnail else {
            return false;
        };
        let (width, height) = thumbnail.size();
        let scene = self.scene(card.area);
        if width <= 0 || height <= 0 || window.asleep || (window.minimized && height < USEFUL) {
            thumbnail.hide();
            return false;
        }
        let area = scene.fitted(width, height);
        thumbnail.show(area, area);
        true
    }

    /// Una fila junto a la barra, o una columna si es vertical. Si no caben,
    /// siguen en otra.
    fn place(&mut self, gpu: &Gpu, windows: &[HWND]) -> Result<()> {
        let Anchor {
            edge,
            bar,
            item,
            monitor,
        } = self.anchor;
        let (margin, padding) = (self.px(MARGIN), self.px(PADDING));
        let free = monitor.rect.inset(margin);
        let (wide, high) = (self.px(CARD.0), self.px(CARD.1));
        let beside = if edge.is_vertical() {
            (free.width() - bar.width(), free.height())
        } else {
            (free.width(), free.height() - bar.height())
        };
        let columns = ((beside.0 - padding * 2) / wide).max(1) as usize;
        let rows = ((beside.1 - padding * 2) / high).max(1) as usize;
        let shown = windows.len().min(columns * rows);
        let along = shown.min(if edge.is_vertical() { rows } else { columns });
        let across = shown.div_ceil(along);
        let (columns, rows) = if edge.is_vertical() {
            (across, along)
        } else {
            (along, across)
        };
        let (width, height) = (
            columns as i32 * wide + padding * 2,
            rows as i32 * high + padding * 2,
        );

        let left = match edge {
            Edge::Left => bar.right + margin,
            Edge::Right => bar.left - margin - width,
            _ => (item.left + (item.width() - width) / 2).clamp(free.left, free.right - width),
        };
        let top = match edge {
            Edge::Top => bar.bottom + margin,
            Edge::Bottom => bar.top - margin - height,
            _ => (item.top + (item.height() - height) / 2).clamp(free.top, free.bottom - height),
        };
        let rect = Rect {
            left,
            top,
            right: left + width,
            bottom: top + height,
        };
        let same = self.cards.iter().map(|card| &card.hwnd);
        if !same.eq(&windows[..shown]) {
            self.cards = windows[..shown]
                .iter()
                .map(|&hwnd| Card {
                    hwnd,
                    area: Rect::default(),
                    thumbnail: Thumbnail::new(self.window.hwnd(), hwnd),
                })
                .collect();
        }
        for (index, card) in self.cards.iter_mut().enumerate() {
            let (column, row) = if edge.is_vertical() {
                (index / rows, index % rows)
            } else {
                (index % columns, index / columns)
            };
            let left = padding + column as i32 * wide;
            let top = padding + row as i32 * high;
            card.area = Rect {
                left,
                top,
                right: left + wide,
                bottom: top + high,
            };
        }
        if rect != self.rect {
            self.rect = rect;
            self.window.set_rect(rect)?;
            gpu.resize(&mut self.canvas, (width, height))?;
            if let Some(backdrop) = &self.backdrop {
                let size = SizeInt32 {
                    Width: width,
                    Height: height,
                };
                backdrop.resize(size, self.px(self.style.radius))?;
            }
        }
        Ok(())
    }

    /// Donde va la miniatura.
    fn scene(&self, card: Rect) -> Rect {
        Rect {
            left: card.left + self.px(INSET),
            top: card.top + self.px(HEADER),
            right: card.right - self.px(INSET),
            bottom: card.bottom - self.px(INSET),
        }
    }

    fn close_area(&self, card: Rect) -> Rect {
        let (side, gap) = (self.px(CLOSE), self.px((HEADER - CLOSE) / 2));
        Rect {
            left: card.right - gap - side,
            top: card.top + gap,
            right: card.right - gap,
            bottom: card.top + gap + side,
        }
    }

    fn px(&self, logical: i32) -> i32 {
        scale(logical, self.anchor.monitor.dpi)
    }
}
