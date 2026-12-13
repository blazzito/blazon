//! Fondo de barras, paneles y buscador, según el tema.

use anyhow::Result;
use blazon_config::Style;
use blazon_core::{Edge, Rect, color::Palette};

use crate::render::Painter;

/// Intensidad del borde cuando el tema no pide uno de color.
const PLAIN_BORDER: f32 = 0.12;
/// Lo que se apagan las líneas de escaneo en un fondo, para poder leer encima.
const FAINT: f32 = 0.14;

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
    painter.outline_fading(area, radius, palette.accent, fade)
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
        painter.fill(line, 0.0, palette.accent, style.border * 0.8)?;
    }
    Ok(())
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
