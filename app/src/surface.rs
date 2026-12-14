//! Fondo de barras, paneles y buscador, según el tema.

use anyhow::Result;
use blazon_config::Style;
use blazon_core::{
    Edge, Rect,
    color::{Palette, Rgb},
};

use crate::render::{Light, Painter};

/// Intensidad del borde cuando el tema no pide uno de color.
const PLAIN_BORDER: f32 = 0.12;
/// Lo que se apagan las líneas de escaneo en un fondo, para poder leer encima.
const FAINT: f32 = 0.14;

/// Con qué se dibuja: colores y estilo.
#[derive(Clone, Copy)]
pub struct Skin<'a> {
    pub palette: &'a Palette,
    pub style: &'a Style,
}

/// Algo suelto en la pantalla: panel, buscador o barra separada del borde.
pub fn floating(
    painter: &Painter,
    area: Rect,
    radius: f32,
    opacity: f32,
    palette: &Palette,
    style: &Style,
) -> Result<()> {
    fill(painter, area, radius, opacity, palette, style)?;
    if style.border <= 0.0 {
        return painter.outline(area, radius, palette.text, PLAIN_BORDER);
    }
    if style.brackets {
        painter.outline(area, radius, palette.accent, style.border * 0.28)?;
        return painter.brackets(area, painter.px(12), palette.accent, style.border);
    }
    let fade = (style.border, style.border * 0.25);
    let colors = (palette.accent, palette.second.unwrap_or(palette.accent));
    let fade = if palette.second.is_some() {
        (fade.0, fade.0)
    } else {
        fade
    };
    painter.outline_fading(area, radius, colors, fade)
}

/// Pegado a un borde de la pantalla: solo se marca el lado contrario.
pub fn docked(
    painter: &Painter,
    area: Rect,
    edge: Edge,
    opacity: f32,
    palette: &Palette,
    style: &Style,
) -> Result<()> {
    fill(painter, area, 0.0, opacity, palette, style)?;
    if style.border > 0.0 {
        let line = edge.opposite().strip(area, painter.px(1).max(1));
        let end = palette.second.unwrap_or(palette.accent);
        let opacity = style.border * 0.8;
        let stops = [(0.0, palette.accent, opacity), (1.0, end, opacity)];
        if edge.is_vertical() {
            painter.gradient(line, 0.0, &stops)?;
        } else {
            painter.gradient_along(line, 0.0, &stops)?;
        }
    }
    Ok(())
}

/// Lo que cuelga del centro de una barra de arriba, o de la pantalla. `area`
/// empieza donde acaba la barra; con `lined`, continúa la línea de esta.
pub fn hanging(
    painter: &Painter,
    area: Rect,
    shape: (f32, f32),
    lined: bool,
    palette: &Palette,
    style: &Style,
) -> Result<()> {
    let line = painter.px(1).max(1);
    let cover = Rect {
        top: area.top - line,
        bottom: area.top,
        ..area
    };
    painter.fill(cover, 0.0, palette.background, 1.0)?;
    // En el centro de la pantalla, la línea de la barra va a medio camino.
    let color = palette
        .second
        .map_or(palette.accent, |second| palette.accent.mix(second, 0.5));
    let border = (lined && style.border > 0.0).then_some((color, style.border * 0.8));
    painter.hanging(area, shape, (palette.background, 1.0), border)
}

/// La sombra de lo que va sin fondo: lo contrario que el texto.
pub fn light(palette: &Palette, style: &Style) -> Light {
    let shade = if palette.text.lightness() > 0.5 {
        Rgb::from_bytes(0, 0, 0)
    } else {
        Rgb::from_bytes(255, 255, 255)
    };
    Light {
        glow: style.glow,
        shadow: style.shadow,
        color: palette.accent,
        shade,
    }
}

fn fill(
    painter: &Painter,
    area: Rect,
    radius: f32,
    opacity: f32,
    palette: &Palette,
    style: &Style,
) -> Result<()> {
    painter.fill(area, radius, palette.background, opacity)?;
    if style.scanlines > 0.0 {
        painter.scanlines(area, radius, palette.accent, style.scanlines * FAINT)?;
    }
    Ok(())
}
