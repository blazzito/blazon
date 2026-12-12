//! Monitores conectados.

use blazon_core::Rect;
use windows::{
    Win32::{
        Foundation::{LPARAM, RECT},
        Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR},
        UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
    },
    core::BOOL,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Monitor {
    pub handle: HMONITOR,
    pub rect: Rect,
    pub dpi: u32,
}

impl Monitor {
    /// El monitor principal es, por definición, el que está en el origen.
    pub const fn is_primary(&self) -> bool {
        self.rect.left == 0 && self.rect.top == 0
    }
}

pub fn all() -> Vec<Monitor> {
    let mut found: Vec<Monitor> = Vec::new();
    // SAFETY: `found` vive durante toda la enumeración, que es síncrona.
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(collect), LPARAM(&raw mut found as isize));
    }
    found
}

unsafe extern "system" fn collect(
    handle: HMONITOR,
    _: HDC,
    rect: *mut RECT,
    found: LPARAM,
) -> BOOL {
    let (mut dpi, mut dpi_y) = (96, 96);
    // SAFETY: `found` es el Vec de `all` y Windows entrega un `rect` válido.
    unsafe {
        let _ = GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
        (*(found.0 as *mut Vec<Monitor>)).push(Monitor {
            handle,
            rect: crate::from_win(*rect),
            dpi,
        });
    }
    true.into()
}
