//! Vista previa: los widgets de verdad, en pequeño, con el tema que se edita.

use anyhow::Result;
use blazon_config::{Config, WidgetKind};
use blazon_core::{Edge, Rect, color::Rgb, scale};
use blazon_win::{media::Media, system::Usage};

use crate::{
    panel::view::Layout,
    render::{Font, Gpu, Painter},
    surface::{self, Skin},
    widgets::{
        Shared,
        face::{self, Face},
    },
};

const BAR: i32 = 30;
const GAP: i32 = 6;
const KINDS: [WidgetKind; 3] = [WidgetKind::Clock, WidgetKind::System, WidgetKind::Media];

pub struct Scene<'a> {
    pub gpu: &'a Gpu,
    pub skin: Skin<'a>,
    pub config: &'a Config,
    pub time: &'a str,
}

impl Scene<'_> {
    pub fn draw(&self, painter: &Painter, area: Rect) -> Result<()> {
        let palette = self.skin.palette;
        let radius = painter.px(10) as f32;
        let sky = palette.background.mix(Rgb::from_bytes(0, 0, 0), 0.25);
        let ground = palette.background.mix(palette.accent, 0.28);
        painter.gradient(area, radius, &[(0.0, sky, 1.0), (1.0, ground, 1.0)])?;
        painter.clipped(area, || {
            self.draw_bar(painter, area)?;
            let below = Rect {
                top: area.top + painter.px(BAR),
                ..area
            };
            self.draw_widgets(painter, below.inset(painter.px(GAP)))
        })?;
        painter.outline(area, radius, palette.text, 0.12)
    }

    fn draw_bar(&self, painter: &Painter, area: Rect) -> Result<()> {
        let Skin { palette, style } = self.skin;
        let strip = Rect {
            bottom: area.top + painter.px(BAR),
            ..area
        };
        surface::docked(painter, strip, Edge::Top, style.bar_opacity, palette, style)?;
        let symbols = [
            ('\u{E8FD}', palette.text),
            ('\u{E774}', palette.accent),
            ('\u{E8B7}', palette.text),
        ];
        for (index, (symbol, color)) in (0..).zip(symbols) {
            let left = strip.left + painter.px(6 + 28 * index);
            let cell = Rect {
                left,
                right: left + painter.px(28),
                ..strip
            };
            painter.glyph(symbol, cell, color)?;
        }
        let clock = Rect {
            left: strip.right - painter.px(96),
            ..strip
        };
        painter.label(self.time, Font::Strong, clock, palette.text, 1.0)
    }

    /// Contenido y tamaño de cada uno a esa escala.
    fn faces(&self, dpi: u32) -> [(Layout, (i32, i32)); KINDS.len()] {
        let shared = Shared {
            time: self.time.to_owned(),
            media: Some(Media {
                title: "Tu canción".into(),
                artist: "Quien la canta".into(),
                playing: true,
                cover: None,
                place: (0, 1),
            }),
            usage: Usage {
                cpu: 34,
                memory_used: 17 << 30,
                memory_total: 32 << 30,
                disk_used: 610 << 30,
                disk_total: 930 << 30,
            },
        };
        let style = &self.config.widgets;
        KINDS.map(|kind| {
            let width = scale(face::width(kind, style, 0), dpi);
            let cards = vec![face::card(kind, style, 0, &shared)];
            let layout = Layout::new(cards, width, dpi, face::frame(style));
            let height = layout.height + scale(face::base(style.frame), dpi);
            (layout, (width, height))
        })
    }

    /// Uno debajo de otro, tan grandes como quepan.
    fn draw_widgets(&self, painter: &Painter, area: Rect) -> Result<()> {
        let natural = self.faces(96);
        let widest = natural.iter().map(|(_, size)| size.0).max().unwrap_or(1);
        let total: i32 = natural.iter().map(|(_, size)| size.1).sum();
        let zoom = (area.width() as f32 / widest as f32).min(area.height() as f32 / total as f32);
        let dpi = (96.0 * zoom).floor().max(24.0) as u32;
        let faces = self.faces(dpi);
        let used: i32 = faces.iter().map(|(_, size)| size.1).sum();
        let space = (area.height() - used).max(0) / (KINDS.len() as i32 + 1);
        let mut top = area.top + space;
        let style = &self.config.widgets;
        for (layout, size) in &faces {
            let left = area.left + (area.width() - size.0) / 2;
            painter.placed((left, top), dpi as f32 / 96.0, |painter| {
                Face {
                    gpu: self.gpu,
                    layout,
                    style,
                    size: *size,
                    dpi,
                    opacity: style.opacity,
                }
                .draw(painter, self.skin, None)
            })?;
            top += size.1 + space;
        }
        Ok(())
    }
}
