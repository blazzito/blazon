//! Cómo se ve un widget: su contenido, sus medidas y su marco. No sabe en qué
//! ventana se dibuja: puede ser la suya o la vista previa de los ajustes.

use anyhow::Result;
use blazon_config::{
    ClockDesign, Design, MediaDesign, SystemDesign, WidgetFrame, WidgetKind, WidgetStyle,
};
use blazon_core::{
    Rect,
    color::{Palette, Rgb},
    scale,
};

use super::Shared;
use crate::{
    clock,
    panel::{
        content::{self, Card, Row},
        view::{Frame, Layout},
    },
    render::{Gpu, Painter},
    surface::{self, Skin},
};

// Medidas en píxeles lógicos.
/// Sin caja, sitio alrededor para la luz y la sombra.
const HALO: i32 = 22;
/// Lo que se añade debajo para la base de cada marco.
const BASE: i32 = 30;
const FLOOR: i32 = 56;
const STRIPES: i32 = 18;

fn is_bare(style: &WidgetStyle) -> bool {
    style.frame != WidgetFrame::Card
}

/// Reloj, multimedia o sistema, con el diseño que toque.
pub fn card(kind: WidgetKind, style: &WidgetStyle, design: usize, shared: &Shared) -> Card {
    match kind {
        WidgetKind::Media => match (&shared.media, style.media.after(design)) {
            (Some(media), MediaDesign::Cover) => {
                content::card("", 0.85, vec![Row::Cover(media.clone())])
            }
            (media, _) => content::media(media.as_ref()),
        },
        WidgetKind::System => {
            let gauges = content::gauges(shared.usage);
            let row = match style.system.after(design) {
                SystemDesign::Bars => return content::system(shared.usage),
                SystemDesign::Arcs => Row::Arcs(gauges),
                SystemDesign::Rings => Row::Rings(gauges),
            };
            content::card("Sistema", 0.4, vec![row])
        }
        _ => clock_card(style, design, shared.time.clone()),
    }
}

fn clock_card(style: &WidgetStyle, design: usize, time: String) -> Card {
    let short = || clock::format_date("ddd d MMM", clock::today());
    let now = clock::now();
    let (hour, minute) = (u32::from(now.wHour), u32::from(now.wMinute));
    let row = match style.clock.after(design) {
        ClockDesign::Ring => Row::Dial {
            time,
            date: short(),
            minute,
        },
        ClockDesign::Sun => Row::Sun {
            time,
            date: short(),
        },
        ClockDesign::Hands => Row::Hands {
            hour,
            minute,
            date: short(),
        },
        ClockDesign::Digits if is_bare(style) => Row::Digits {
            time,
            date: clock::long_date(),
        },
        ClockDesign::Digits => Row::Clock {
            time,
            date: clock::long_date(),
        },
    };
    content::card("", 0.0, vec![row])
}

/// Ancho lógico, con lo que le rodea.
pub fn width(kind: WidgetKind, style: &WidgetStyle, design: usize) -> i32 {
    let content = match kind {
        WidgetKind::Clock => match style.clock.after(design) {
            ClockDesign::Ring | ClockDesign::Hands => 256,
            ClockDesign::Sun => 280,
            ClockDesign::Digits if is_bare(style) => 420,
            ClockDesign::Digits => 320,
        },
        WidgetKind::Media => match style.media.after(design) {
            MediaDesign::Cover => 240,
            MediaDesign::Row => 340,
        },
        WidgetKind::Note => 260,
        WidgetKind::Calendar => 296,
        WidgetKind::System => match style.system.after(design) {
            SystemDesign::Bars => 260,
            SystemDesign::Arcs => 340,
            SystemDesign::Rings => 312,
        },
    };
    content + frame(style).padding * 2
}

/// Alto lógico que el marco añade por debajo.
pub const fn base(frame: WidgetFrame) -> i32 {
    match frame {
        WidgetFrame::Projection => BASE,
        WidgetFrame::Horizon => FLOOR,
        WidgetFrame::Stripes => STRIPES,
        WidgetFrame::Card | WidgetFrame::None | WidgetFrame::Rules => 0,
    }
}

pub fn frame(style: &WidgetStyle) -> Frame {
    Frame {
        padding: if is_bare(style) { HALO } else { 0 },
        radius: style.radius,
        bare: is_bare(style),
    }
}

/// Un widget listo para dibujarse desde la esquina.
pub struct Face<'a> {
    pub gpu: &'a Gpu,
    pub layout: &'a Layout,
    pub style: &'a WidgetStyle,
    pub size: (i32, i32),
    pub dpi: u32,
    /// Del fondo de la tarjeta, si la lleva.
    pub opacity: f32,
}

impl Face<'_> {
    pub fn draw(&self, painter: &Painter, skin: Skin, hover: Option<usize>) -> Result<()> {
        if is_bare(self.style) {
            return self.draw_bare(painter, skin, hover);
        }
        let radius = self.px(self.style.radius) as f32;
        surface::floating(
            painter,
            self.whole(),
            radius,
            self.opacity,
            skin.palette,
            skin.style,
        )?;
        self.layout.draw(self.gpu, painter, skin, 0, hover)
    }

    /// Sin caja: lo dibujado, con su luz y su sombra.
    fn draw_bare(
        &self,
        painter: &Painter,
        Skin { palette, style }: Skin,
        hover: Option<usize>,
    ) -> Result<()> {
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
                self.layout
                    .draw(self.gpu, painter, Skin { palette, style }, 0, hover)
            })
        })
    }

    /// Centro y radios de la base de un holograma.
    fn base(&self) -> ((f32, f32), (f32, f32)) {
        let unit = self.scale();
        let center = (self.size.0 as f32 / 2.0, self.size.1 as f32 - 20.0 * unit);
        (center, (self.size.0 as f32 * 0.27, 8.0 * unit))
    }

    fn draw_beam(&self, painter: &Painter, color: Rgb) -> Result<()> {
        let ((x, y), (wide, _)) = self.base();
        let edge = self.px(6) as f32;
        painter.beam(
            (x - wide, x + wide, y),
            (edge, self.size.0 as f32 - edge, 0.0),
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
        let (left, right) = (10.0 * unit, self.size.0 as f32 - 10.0 * unit);
        let bottom = self.size.1 as f32 - 8.0 * unit;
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
        let bottom = self.size.1 - self.px(STRIPES + 6);
        let side = self.px(HALO + 10);
        for (index, color) in (0..).zip([end, palette.accent, cool]) {
            let top = bottom + self.px(7) * index;
            let short = self.px(26) * index;
            let stripe = Rect {
                left: side + short,
                top,
                right: self.size.0 - side - short,
                bottom: top + self.px(3),
            };
            painter.fill(stripe, self.px(2) as f32, color, 0.95)?;
        }
        Ok(())
    }

    /// Una línea arriba y otra abajo, con un rombo en medio.
    fn draw_rules(&self, painter: &Painter, color: Rgb) -> Result<()> {
        let unit = self.scale();
        let width = self.size.0 as f32;
        let (middle, half) = (width / 2.0, width * 0.34);
        let (gap, gem) = (10.0 * unit, 3.5 * unit);
        for y in [11.0 * unit, self.size.1 as f32 - 11.0 * unit] {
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

    const fn whole(&self) -> Rect {
        Rect {
            left: 0,
            top: 0,
            right: self.size.0,
            bottom: self.size.1,
        }
    }

    fn px(&self, logical: i32) -> i32 {
        scale(logical, self.dpi)
    }

    fn scale(&self) -> f32 {
        self.dpi as f32 / 96.0
    }
}
