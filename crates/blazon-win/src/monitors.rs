//! Monitores conectados.

use std::mem::size_of;

use blazon_core::Rect;
use windows::{
    Win32::{
        Foundation::{LPARAM, RECT, WPARAM},
        Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO},
        UI::{
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            WindowsAndMessaging::{
                HWND_BROADCAST, SPI_SETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
                SendNotifyMessageW, SystemParametersInfoW, WM_SETTINGCHANGE,
            },
        },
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

/// Lo que Windows deja a las ventanas maximizadas en ese monitor.
pub fn work_area(monitor: HMONITOR) -> Option<Rect> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: Estructura local con su tamaño.
    let known = unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool();
    known.then(|| crate::from_win(info.rcWork))
}

/// Lo fija sin pasar por Explorer: si se ha perdido sin que se entere, pedirle
/// otra vez el mismo sitio no cambia nada, porque cree que sigue reservado.
pub fn set_work_area(area: Rect) {
    let mut area = crate::to_win(area);
    // SAFETY: `area` solo se lee durante la llamada. El aviso se deja en cola,
    // para no esperar a aplicaciones que no respondan.
    unsafe {
        let set = SystemParametersInfoW(
            SPI_SETWORKAREA,
            0,
            Some((&raw mut area).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
        if set.is_ok() {
            let action = WPARAM(SPI_SETWORKAREA.0 as usize);
            let _ = SendNotifyMessageW(HWND_BROADCAST, WM_SETTINGCHANGE, action, LPARAM(0));
        }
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
