//! Esquinas redondeadas del área de trabajo: cuatro piezas diminutas por
//! monitor que prolongan las barras pegadas, por las que pasa el ratón.

use anyhow::Result;
use blazon_core::Rect;
use windows::Win32::{Foundation::HINSTANCE, Graphics::Gdi::HMONITOR};

use crate::{
    CORNER_CLASS,
    render::{Canvas, Gpu},
    state::State,
    window::Window,
};

pub struct Corners {
    // La superficie se suelta antes que su ventana.
    pieces: Vec<(Canvas, Window)>,
    monitor: HMONITOR,
    area: Rect,
    radius: i32,
    opacity: f32,
    covered: bool,
}

impl Corners {
    /// `area` es lo que dejan libre las barras.
    pub fn new(
        gpu: &Gpu,
        instance: HINSTANCE,
        monitor: HMONITOR,
        area: Rect,
        radius: i32,
        opacity: f32,
    ) -> Result<Self> {
        let pieces = places(area, radius)
            .into_iter()
            .map(|rect| {
                let window = Window::ornament(instance, CORNER_CLASS, rect)?;
                Ok((gpu.canvas(window.hwnd(), (radius, radius))?, window))
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            pieces,
            monitor,
            area,
            radius,
            opacity,
            covered: false,
        })
    }

    pub const fn monitor(&self) -> HMONITOR {
        self.monitor
    }

    pub fn show(&self) {
        for (_, window) in &self.pieces {
            window.show();
        }
    }

    pub fn set_area(&mut self, area: Rect) -> Result<()> {
        if area != self.area {
            self.area = area;
            for ((_, window), rect) in self.pieces.iter().zip(places(area, self.radius)) {
                window.set_rect(rect)?;
            }
        }
        Ok(())
    }

    pub fn set_covered(&mut self, covered: bool) -> Result<()> {
        if covered != self.covered {
            self.covered = covered;
            for (_, window) in &self.pieces {
                window.set_on_top(!covered)?;
            }
        }
        Ok(())
    }

    pub fn draw(&self, gpu: &Gpu, state: &State) -> Result<()> {
        let side = self.radius;
        // El centro del arco es la esquina de la pieza que mira al interior.
        let centers = [(side, side), (0, side), (side, 0), (0, 0)];
        for ((canvas, _), center) in self.pieces.iter().zip(centers) {
            gpu.draw(canvas, 1.0, |painter| {
                painter.outside_arc(center, side, state.palette.background, self.opacity)
            })?;
        }
        Ok(())
    }
}

/// Arriba a la izquierda, arriba a la derecha, abajo a la izquierda y abajo a
/// la derecha.
fn places(area: Rect, side: i32) -> [Rect; 4] {
    let at = |left, top| Rect {
        left,
        top,
        right: left + side,
        bottom: top + side,
    };
    let (right, bottom) = (area.right - side, area.bottom - side);
    [
        at(area.left, area.top),
        at(right, area.top),
        at(area.left, bottom),
        at(right, bottom),
    ]
}
