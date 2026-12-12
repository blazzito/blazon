//! Desenfoque de lo que hay detrás de una barra.
//!
//! DirectComposition no ofrece este efecto, pero Windows.UI.Composition sí, y
//! ambos pueden convivir en una ventana: aquí se crea la capa de abajo, con el
//! desenfoque, y `render` dibuja encima la de arriba.

use anyhow::Result;
use windows::{
    Graphics::SizeInt32,
    System::DispatcherQueueController,
    UI::Composition::{
        CompositionRoundedRectangleGeometry, Compositor, Desktop::DesktopWindowTarget, SpriteVisual,
    },
    Win32::{
        Foundation::HWND,
        Graphics::Dwm::{DWMWA_USE_HOSTBACKDROPBRUSH, DwmSetWindowAttribute},
        System::WinRT::{
            Composition::ICompositorDesktopInterop, CreateDispatcherQueueController,
            DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions,
        },
    },
    core::{BOOL, Interface},
};
use windows_numerics::Vector2;

pub struct Blur {
    compositor: Compositor,
    /// El compositor necesita una cola en su hilo mientras viva.
    _queue: DispatcherQueueController,
}

/// Capa desenfocada de una ventana. Debe soltarse antes que ella.
pub struct Backdrop {
    _target: DesktopWindowTarget,
    visual: SpriteVisual,
    shape: CompositionRoundedRectangleGeometry,
}

impl Blur {
    pub fn new() -> Result<Self> {
        // SAFETY: La cola se crea para este hilo, que tiene bucle de mensajes.
        let queue = unsafe {
            CreateDispatcherQueueController(DispatcherQueueOptions {
                dwSize: size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_NONE,
            })?
        };
        Ok(Self {
            compositor: Compositor::new()?,
            _queue: queue,
        })
    }

    pub fn attach(&self, hwnd: HWND) -> Result<Backdrop> {
        let enabled = BOOL::from(true);
        // SAFETY: `hwnd` es una ventana viva de este proceso.
        let target = unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_HOSTBACKDROPBRUSH,
                (&raw const enabled).cast(),
                size_of::<BOOL>() as u32,
            )?;
            let interop: ICompositorDesktopInterop = self.compositor.cast()?;
            interop.CreateDesktopWindowTarget(hwnd, false)?
        };
        let visual = self.compositor.CreateSpriteVisual()?;
        visual.SetBrush(&self.compositor.CreateHostBackdropBrush()?)?;
        let shape = self.compositor.CreateRoundedRectangleGeometry()?;
        visual.SetClip(&self.compositor.CreateGeometricClipWithGeometry(&shape)?)?;
        target.SetRoot(&visual)?;
        Ok(Backdrop {
            _target: target,
            visual,
            shape,
        })
    }
}

impl Backdrop {
    pub fn resize(&self, size: SizeInt32, radius: i32) -> Result<()> {
        let size = Vector2 {
            X: size.Width as f32,
            Y: size.Height as f32,
        };
        self.visual.SetSize(size)?;
        self.shape.SetSize(size)?;
        self.shape.SetCornerRadius(Vector2 {
            X: radius as f32,
            Y: radius as f32,
        })?;
        Ok(())
    }
}
