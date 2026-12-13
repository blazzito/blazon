//! Controles de la ventana de ajustes.

use anyhow::Result;
use blazon_core::{
    Rect,
    color::{Palette, Rgb},
};

use super::{
    content::Field,
    view::{Layout, Look},
};
use crate::{
    render::{Family, Font},
    settings::{Act, Knob},
};

// Medidas en píxeles lógicos.
const CHIP: i32 = 34;
const CELL_GAP: i32 = 6;
const LABEL: i32 = 24;
pub const SWATCH: i32 = 78;
const TILE: i32 = 112;
const TILE_COLUMNS: i32 = 3;
const TILE_NAME: i32 = 26;
pub const KNOB: i32 = 46;
pub const SWITCH_ROW: i32 = 36;
pub const FIELD: i32 = 44;
const THUMB: i32 = 16;

/// Una opción entre varias.
#[derive(Clone, Debug, PartialEq)]
pub struct Chip {
    pub label: String,
    pub active: bool,
    pub act: Act,
    /// Para enseñar una letra con ella misma.
    pub family: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Swatch {
    pub name: &'static str,
    pub color: Rgb,
    pub active: bool,
    pub act: Act,
}

/// Un tema en la galería.
#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    pub label: String,
    /// Como se escribe en la configuración.
    pub name: String,
    pub palette: Palette,
    pub family: Family,
    pub active: bool,
}

/// Un valor entre un mínimo y un máximo.
#[derive(Clone, Debug, PartialEq)]
pub struct Dial {
    pub name: &'static str,
    pub detail: String,
    /// De 0 a 1.
    pub part: f32,
    pub knob: Knob,
    /// Colores del recorrido, si no es liso.
    pub track: Vec<Rgb>,
}

/// Campo de texto de una línea.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub field: Field,
    pub text: String,
    /// Bytes hasta el cursor, mientras se escribe.
    pub caret: Option<usize>,
    pub selected: bool,
    pub hint: &'static str,
}

const fn rows(count: usize, columns: i32) -> i32 {
    (count as i32 + columns - 1) / columns
}

pub const fn chips_height(name: &str, count: usize, columns: i32) -> i32 {
    let label = if name.is_empty() { 0 } else { LABEL };
    label + rows(count, columns) * (CHIP + CELL_GAP) + 2
}

pub const fn gallery_height(count: usize) -> i32 {
    rows(count, TILE_COLUMNS) * (TILE + CELL_GAP) + 2
}

impl Layout {
    fn cell(&self, area: Rect, index: usize, columns: i32, height: i32) -> Rect {
        let gap = self.px(CELL_GAP);
        let (column, row) = (index as i32 % columns, index as i32 / columns);
        let width = area.width() + gap;
        let top = area.top + (self.px(height) + gap) * row;
        Rect {
            left: area.left + width * column / columns,
            top,
            right: area.left + width * (column + 1) / columns - gap,
            bottom: top + self.px(height),
        }
    }

    pub fn chip(&self, name: &str, area: Rect, index: usize, columns: i32) -> Rect {
        let label = if name.is_empty() { 0 } else { self.px(LABEL) };
        let below = Rect {
            top: area.top + label,
            ..area
        };
        self.cell(below, index, columns, CHIP)
    }

    pub fn swatch(&self, area: Rect, index: usize) -> Rect {
        self.cell(area, index, 4, SWATCH - 8)
    }

    pub fn tile(&self, area: Rect, index: usize) -> Rect {
        self.cell(area, index, TILE_COLUMNS, TILE)
    }

    /// Recorrido de un ajuste, donde se mueve el centro del mando.
    pub fn groove(&self, area: Rect) -> Rect {
        let end = self.px(THUMB / 2);
        let top = area.top + self.px(29);
        Rect {
            left: area.left + end,
            top,
            right: area.right - end,
            bottom: top + self.px(6),
        }
    }

    pub fn entry(&self, area: Rect) -> Rect {
        area.inset_vertical(self.px(4))
    }
}

impl Look<'_> {
    fn round(&self, logical: i32) -> f32 {
        self.px(if self.style.brackets { 2 } else { logical }) as f32
    }

    pub fn chips(&self, name: &str, chips: &[Chip], columns: i32, area: Rect) -> Result<()> {
        let visible = self.at(area);
        if !name.is_empty() {
            let label = Rect {
                bottom: visible.top + self.px(LABEL - 4),
                ..visible
            };
            self.painter
                .label(name, Font::Hint, label, self.text, 0.7)?;
        }
        let radius = self.round(7);
        for (index, chip) in chips.iter().enumerate() {
            let cell = self.layout.chip(name, area, index, columns);
            let at = self.at(cell);
            let hover = if self.hovers(cell) { 0.07 } else { 0.0 };
            if chip.active {
                self.painter.fill(at, radius, self.tone, 0.24 + hover)?;
                self.painter.outline(at, radius, self.tone, 0.9)?;
            } else {
                self.painter.fill(at, radius, self.text, 0.06 + hover)?;
            }
            let inside = self.sides(at, 8);
            if let Some(name) = &chip.family {
                let family = Family {
                    name: name.clone(),
                    weight: 400,
                    italic: false,
                };
                self.painter
                    .sample(&chip.label, &family, 14.0, inside, self.text)?;
            } else {
                self.painter
                    .label(&chip.label, Font::Choice, inside, self.text, 1.0)?;
            }
        }
        Ok(())
    }

    fn sides(&self, area: Rect, logical: i32) -> Rect {
        Rect {
            left: area.left + self.px(logical),
            right: area.right - self.px(logical),
            ..area
        }
    }

    pub fn toggle(&self, name: &str, on: bool, area: Rect) -> Result<()> {
        let visible = self.at(area);
        if self.hovers(area) {
            let wide = self.sides(visible, -6);
            self.painter.fill(wide, self.round(6), self.text, 0.08)?;
        }
        let (width, height) = (self.px(36), self.px(20));
        let top = visible.top + (visible.height() - height) / 2;
        let switch = Rect {
            left: visible.right - width,
            top,
            right: visible.right,
            bottom: top + height,
        };
        self.switch_at(on, switch, 0.0)?;
        let label = Rect {
            right: switch.left - self.px(8),
            ..visible
        };
        self.painter.label(name, Font::Row, label, self.text, 1.0)
    }

    pub fn swatches(&self, swatches: &[Swatch], area: Rect) -> Result<()> {
        for (index, swatch) in swatches.iter().enumerate() {
            let cell = self.layout.swatch(area, index);
            let at = self.at(cell);
            let color = Rect {
                bottom: at.bottom - self.px(22),
                ..at
            };
            let radius = self.round(8);
            self.painter.fill(color, radius, swatch.color, 1.0)?;
            if swatch.active {
                self.painter.outline(color, radius, self.text, 1.0)?;
                let inner = color.inset(self.px(1));
                self.painter.outline(inner, radius, self.text, 1.0)?;
            } else {
                let opacity = if self.hovers(cell) { 0.6 } else { 0.2 };
                self.painter.outline(color, radius, self.text, opacity)?;
            }
            let name = Rect {
                top: color.bottom,
                ..at
            };
            let opacity = if swatch.active { 1.0 } else { 0.7 };
            self.painter
                .label(swatch.name, Font::Caption, name, self.text, opacity)?;
        }
        Ok(())
    }

    pub fn gallery(&self, samples: &[Sample], area: Rect) -> Result<()> {
        for (index, sample) in samples.iter().enumerate() {
            let cell = self.layout.tile(area, index);
            let at = self.at(cell);
            let picture = Rect {
                bottom: at.bottom - self.px(TILE_NAME),
                ..at
            };
            let Palette {
                background,
                text,
                accent,
                second,
                ..
            } = sample.palette;
            let end = second.unwrap_or(accent);
            let radius = self.round(8);
            self.painter.fill(picture, radius, background, 1.0)?;
            self.painter
                .gradient(picture, radius, &[(0.2, accent, 0.0), (1.0, end, 0.3)])?;
            let big = Rect {
                bottom: picture.bottom - self.px(14),
                ..picture
            };
            self.painter
                .sample("12:30", &sample.family, 30.0, big, text)?;
            let line = Rect {
                left: picture.left + self.px(18),
                top: picture.bottom - self.px(17),
                right: picture.right - self.px(18),
                bottom: picture.bottom - self.px(14),
            };
            self.painter
                .gradient_along(line, 1.0, &[(0.0, accent, 1.0), (1.0, end, 1.0)])?;
            if sample.active {
                for inset in [0, 1] {
                    let ring = picture.inset(self.px(inset));
                    self.painter.outline(ring, radius, self.tone, 1.0)?;
                }
            } else {
                let opacity = if self.hovers(cell) { 0.6 } else { 0.15 };
                self.painter.outline(picture, radius, self.text, opacity)?;
            }
            let name = Rect {
                top: picture.bottom,
                ..at
            };
            let (color, opacity) = if sample.active {
                (self.tone, 1.0)
            } else {
                (self.text, 0.85)
            };
            self.painter
                .label(&sample.label, Font::Choice, name, color, opacity)?;
        }
        Ok(())
    }

    pub fn knob(&self, dial: &Dial, area: Rect) -> Result<()> {
        let visible = self.at(area);
        let label = Rect {
            bottom: visible.top + self.px(24),
            ..visible
        };
        let left = self.right_label(&dial.detail, Font::Hint, label, self.text, 0.7)?;
        let name = Rect {
            right: left - self.px(8),
            ..label
        };
        self.painter
            .label(dial.name, Font::Hint, name, self.text, 0.9)?;
        let groove = self.layout.groove(area);
        let active = self
            .hover
            .is_some_and(|hover| hover.contains(groove.left, groove.top));
        let groove = self.at(groove);
        let end = self.px(THUMB / 2);
        let whole = Rect {
            left: groove.left - end,
            right: groove.right + end,
            ..groove
        };
        let radius = groove.height() as f32 / 2.0;
        let x = groove.left + (groove.width() as f32 * dial.part).round() as i32;
        if dial.track.is_empty() {
            self.painter.fill(whole, radius, self.text, 0.14)?;
            let filled = Rect { right: x, ..whole };
            let stops = [(0.0, self.tone, 1.0), (1.0, self.end, 1.0)];
            self.painter.gradient_along(filled, radius, &stops)?;
        } else {
            let last = (dial.track.len() - 1).max(1) as f32;
            let stops: Vec<_> = (0..)
                .zip(&dial.track)
                .map(|(index, &color)| (index as f32 / last, color, 1.0))
                .collect();
            self.painter.gradient_along(whole, radius, &stops)?;
        }
        let center = (x as f32, (groove.top + groove.bottom) as f32 / 2.0);
        let size = end as f32 + if active { self.scale() } else { 0.0 };
        let inner = size - self.scale();
        let white = Rgb::from_bytes(0xFB, 0xFC, 0xFD);
        let black = Rgb::from_bytes(0, 0, 0);
        self.painter
            .ellipse(center, (size, size), 0.0, black, 0.35)?;
        self.painter
            .ellipse(center, (inner, inner), 0.0, white, 1.0)
    }

    pub fn field(&self, entry: &Entry, area: Rect) -> Result<()> {
        let frame = self.layout.entry(area);
        let at = self.at(frame);
        let radius = self.round(7);
        self.painter.fill(at, radius, self.text, 0.07)?;
        let (color, opacity) = match entry.caret {
            Some(_) => (self.tone, 1.0),
            None if self.hovers(frame) => (self.text, 0.45),
            None => (self.text, 0.18),
        };
        self.painter.outline(at, radius, color, opacity)?;
        let inside = self.sides(at, 10);
        if entry.text.is_empty() && entry.caret.is_none() {
            return self
                .painter
                .label(entry.hint, Font::Row, inside, self.text, 0.5);
        }
        let end_of = |text: &str| {
            let width = self.gpu.measure(text, Font::Row, self.scale()).0;
            (inside.left + width.round() as i32).min(inside.right)
        };
        if entry.selected {
            let marked = Rect {
                right: end_of(&entry.text),
                ..inside.inset_vertical(self.px(7))
            };
            self.painter.fill(marked, 0.0, self.tone, 0.35)?;
        }
        self.painter
            .label(&entry.text, Font::Row, inside, self.text, 1.0)?;
        let Some(caret) = entry.caret else {
            return Ok(());
        };
        let left = end_of(&entry.text[..caret]);
        let line = Rect {
            left,
            right: left + self.px(1).max(1),
            ..inside.inset_vertical(self.px(8))
        };
        self.painter.fill(line, 0.0, self.tone, 1.0)
    }
}
