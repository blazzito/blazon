//! Nivel de volumen, a la vista un momento después de cambiarlo.

use anyhow::Result;
use blazon_core::{Rect, scale};
use blazon_win::{monitors::Monitor, volume::Level};
use windows::Win32::Foundation::{HINSTANCE, HWND};

use crate::{
    INDICATOR_CLASS, events, modules,
    render::{Canvas, Font, Gpu},
    state::State,
    surface,
    window::Window,
};

// Medidas en píxeles lógicos.
const SIZE: (i32, i32) = (280, 64);
const BOTTOM: i32 = 110;
const RADIUS: i32 = 16;
const VISIBLE_MS: u32 = 1400;

pub struct Indicator {
    // Se sueltan en este orden.
    canvas: Canvas,
    window: Window,
    monitor: Monitor,
}

impl Indicator {
    /// Abajo y en el centro del monitor.
    pub fn new(gpu: &Gpu, instance: HINSTANCE, monitor: Monitor) -> Result<Self> {
        let px = |logical| scale(logical, monitor.dpi);
        let (width, height) = (px(SIZE.0), px(SIZE.1));
        let left = monitor.rect.left + (monitor.rect.width() - width) / 2;
        let top = monitor.rect.bottom - px(BOTTOM) - height;
        let rect = Rect {
            left,
            top,
            right: left + width,
            bottom: top + height,
        };
        let window = Window::ornament(instance, INDICATOR_CLASS, rect)?;
        let canvas = gpu.canvas(window.hwnd(), (width, height))?;
        Ok(Self {
            canvas,
            window,
            monitor,
        })
    }

    pub fn hwnd(&self) -> HWND {
        self.window.hwnd()
    }

    pub fn monitor(&self) -> Monitor {
        self.monitor
    }

    /// Dibuja el nivel y vuelve a contar el tiempo que le queda.
    pub fn show(&self, gpu: &Gpu, state: &State, level: Level) -> Result<()> {
        let px = |logical| scale(logical, self.monitor.dpi);
        let palette = &state.palette;
        let (tone, opacity) = if level.muted {
            (palette.text, 0.4)
        } else {
            (palette.accent, 1.0)
        };
        let dpi = self.monitor.dpi as f32 / 96.0;
        gpu.draw(&self.canvas, dpi, |painter| {
            let whole = Rect {
                left: 0,
                top: 0,
                right: px(SIZE.0),
                bottom: px(SIZE.1),
            };
            let radius = px(RADIUS) as f32;
            if state.style.brackets {
                surface::floating(painter, whole, 0.0, 0.94, palette, &state.style)?;
            } else {
                painter.fill(whole, radius, palette.background, 0.96)?;
                painter.outline(whole, radius, tone, 0.7 * opacity)?;
            }
            let symbol = Rect {
                left: px(10),
                right: px(50),
                ..whole
            };
            let glyph = modules::volume_glyph(Some(level));
            painter.glyph(glyph, symbol, palette.text)?;
            let number = Rect {
                left: whole.right - px(76),
                right: whole.right - px(8),
                ..whole
            };
            let text = level.percent.to_string();
            painter.label(&text, Font::Huge, number, palette.text, opacity)?;
            let rail = Rect {
                left: symbol.right + px(4),
                right: number.left - px(4),
                ..whole.inset_vertical(px(27))
            };
            let round = rail.height() as f32 / 2.0;
            painter.fill(rail, round, palette.text, 0.12)?;
            let filled = Rect {
                right: rail.left + rail.width() * level.percent.min(100) as i32 / 100,
                ..rail
            };
            painter.fill(filled, round, tone, opacity)
        })?;
        self.window.show();
        events::schedule_tick(self.hwnd(), VISIBLE_MS);
        Ok(())
    }
}
