//! Ventanas que viven sobre el escritorio, detrás de todas las demás.

use std::ffi::c_void;

use blazon_core::{Rect, is_covered_by};
use windows::{
    Win32::{
        Foundation::{HWND, RECT},
        Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
        System::Threading::GetCurrentProcessId,
        UI::WindowsAndMessaging::{
            FindWindowExW, GET_WINDOW_CMD, GW_HWNDNEXT, GW_HWNDPREV, GWL_EXSTYLE, GetWindow,
            GetWindowLongPtrW, GetWindowThreadProcessId, HWND_BOTTOM, HWND_TOP, IsIconic,
            IsWindowVisible, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos, WS_EX_LAYERED,
            WS_EX_TRANSPARENT,
        },
    },
    core::w,
};

/// Devuelve la ventana a su sitio: encima del escritorio y debajo del resto.
///
/// «Mostrar escritorio» no minimiza las ventanas, sino que sube el escritorio
/// por encima de todas: entonces hay que subir con él.
pub fn settle(hwnd: HWND) {
    let place = if let Some(desktop) = beyond(hwnd, GW_HWNDPREV).find(|&other| is_desktop(other)) {
        beyond(desktop, GW_HWNDPREV).next().unwrap_or(HWND_TOP)
    } else {
        let mut below = beyond(hwnd, GW_HWNDNEXT);
        if !below.any(|other| is_shown(other) && !is_own(other) && !is_desktop(other)) {
            return;
        }
        HWND_BOTTOM
    };
    // SAFETY: Ventana propia.
    unsafe {
        let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        let _ = SetWindowPos(hwnd, Some(place), 0, 0, 0, 0, keep);
    }
}

/// Si las ventanas de otros programas tapan del todo `area`, que ocupa `hwnd`.
pub fn is_covered(hwnd: HWND, area: Rect) -> bool {
    let above: Vec<Rect> = beyond(hwnd, GW_HWNDPREV)
        .filter(|&other| is_shown(other) && !is_own(other) && is_opaque(other))
        .filter_map(frame)
        .collect();
    is_covered_by(area, &above)
}

/// Las ventanas que siguen a `hwnd` en esa dirección.
fn beyond(hwnd: HWND, direction: GET_WINDOW_CMD) -> impl Iterator<Item = HWND> {
    // El orden puede cambiar mientras se recorre: se pone un tope.
    const MAX: usize = 2000;
    let next = move |from: &HWND| {
        // SAFETY: Consulta de solo lectura.
        let next = unsafe { GetWindow(*from, direction) };
        next.ok().filter(|next| !next.is_invalid())
    };
    std::iter::successors(next(&hwnd), next).take(MAX)
}

fn is_desktop(hwnd: HWND) -> bool {
    // SAFETY: Consulta de solo lectura.
    unsafe {
        IsWindowVisible(hwnd).as_bool()
            && FindWindowExW(Some(hwnd), None, w!("SHELLDLL_DefView"), None).is_ok()
    }
}

fn is_own(hwnd: HWND) -> bool {
    let mut process = 0;
    // SAFETY: Consulta de solo lectura.
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut process));
        process == GetCurrentProcessId()
    }
}

fn is_shown(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: `cloaked` tiene el tamaño declarado.
    unsafe {
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast::<c_void>(),
            size_of::<u32>() as u32,
        );
        cloaked == 0 && IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool()
    }
}

/// Ante la duda, no lo es: como mucho se dibuja de más.
fn is_opaque(hwnd: HWND) -> bool {
    // SAFETY: Consulta de solo lectura.
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
    style & (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) == 0
}

/// Lo que se ve de la ventana, sin el borde invisible para cambiar su tamaño.
pub(crate) fn frame(hwnd: HWND) -> Option<Rect> {
    let mut rect = RECT::default();
    // SAFETY: `rect` tiene el tamaño declarado.
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut rect).cast::<c_void>(),
            size_of::<RECT>() as u32,
        )
        .ok()?;
    }
    Some(Rect {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    })
}
