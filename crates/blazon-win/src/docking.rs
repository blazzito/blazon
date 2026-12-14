//! Medir y colocar ventanas de otros programas, para acoplarlas.
//!
//! Los sitios son los de la parte que se ve: casi todas tienen alrededor un
//! borde transparente para cambiar su tamaño.

use blazon_core::{Rect, tiles::Tile};
use windows::Win32::{
    Foundation::{HWND, LPARAM, POINT, RECT, WPARAM},
    UI::{
        Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON, VK_SHIFT},
        WindowsAndMessaging::{
            GWL_STYLE, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, IsIconic, IsWindow,
            IsWindowVisible, IsZoomed, MINMAXINFO, SM_CXMINTRACK, SM_CYMINTRACK, SMTO_ABORTIFHUNG,
            SW_SHOWNOACTIVATE, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOZORDER,
            SendMessageTimeoutW, SetWindowPos, ShowWindowAsync, WM_GETMINMAXINFO, WS_THICKFRAME,
        },
    },
};

use crate::{desktop, tasks};

/// Más pequeñas no sirven para nada, aunque el programa lo permita.
const LEAST: (i32, i32) = (200, 120);
/// Lo que se espera a que un programa conteste.
const PATIENCE_MS: u32 = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// A la vista, con su tamaño.
    Here,
    /// Maximizada: al restaurarla vuelve a su sitio.
    Zoomed,
    /// En otro escritorio virtual.
    Elsewhere,
    /// Cerrada, oculta o minimizada.
    Gone,
}

pub fn standing(hwnd: HWND) -> Standing {
    // SAFETY: Consultas de solo lectura.
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool()
            || !IsWindowVisible(hwnd).as_bool()
            || IsIconic(hwnd).as_bool()
        {
            Standing::Gone
        } else if tasks::is_cloaked(hwnd) {
            Standing::Elsewhere
        } else if IsZoomed(hwnd).as_bool() {
            Standing::Zoomed
        } else {
            Standing::Here
        }
    }
}

/// Dónde está lo que se ve de ella.
pub fn place(hwnd: HWND) -> Option<Rect> {
    desktop::frame(hwnd)
}

/// Lo que hace falta saber para acoplarla. `None` si no se puede: tiene un
/// tamaño fijo, no contesta o es de un administrador.
pub fn measure(hwnd: HWND) -> Option<Tile> {
    // SAFETY: Consulta de solo lectura.
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
    if style & WS_THICKFRAME.0 == 0 {
        return None;
    }
    // SAFETY: Consultas de solo lectura.
    let track = unsafe {
        (
            GetSystemMetrics(SM_CXMINTRACK),
            GetSystemMetrics(SM_CYMINTRACK),
        )
    };
    let mut limits = MINMAXINFO {
        ptMinTrackSize: POINT {
            x: track.0,
            y: track.1,
        },
        ptMaxTrackSize: POINT {
            x: i32::MAX,
            y: i32::MAX,
        },
        ..Default::default()
    };
    // SAFETY: Windows copia la estructura de ida y vuelta entre los procesos, y
    // no espera más de lo dicho.
    let answered = unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_GETMINMAXINFO,
            WPARAM(0),
            LPARAM(&raw mut limits as isize),
            SMTO_ABORTIFHUNG,
            PATIENCE_MS,
            None,
        )
    };
    if answered.0 == 0 && !can_reach(hwnd) {
        return None;
    }
    let margins = margins(hwnd)?;
    Some(Tile {
        id: hwnd.0 as isize,
        least: (
            (limits.ptMinTrackSize.x - margins.left - margins.right).max(LEAST.0),
            (limits.ptMinTrackSize.y - margins.top - margins.bottom).max(LEAST.1),
        ),
    })
}

/// Cero puede ser la respuesta o un fallo: se repite con un mensaje que no hace
/// nada y que Windows corta igual si la ventana es de un administrador.
fn can_reach(hwnd: HWND) -> bool {
    // SAFETY: El cambio a «sin cambios» no tiene efecto en la ventana.
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{SWP_NOMOVE, SWP_NOSIZE};
        let nothing = SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
        SetWindowPos(hwnd, None, 0, 0, 0, 0, nothing).is_ok()
    }
}

/// Lo que sobresale la ventana de lo que se ve, por cada lado.
fn margins(hwnd: HWND) -> Option<Rect> {
    let mut whole = RECT::default();
    // SAFETY: Estructura local.
    let zoomed = unsafe {
        GetWindowRect(hwnd, &mut whole).ok()?;
        IsZoomed(hwnd).as_bool()
    };
    let seen = place(hwnd)?;
    Some(Rect {
        left: seen.left - whole.left,
        // Solo maximizada sobresale por arriba.
        top: if zoomed { 0 } else { seen.top - whole.top },
        right: whole.right - seen.right,
        bottom: whole.bottom - seen.bottom,
    })
}

/// La lleva ahí sin activarla y sin esperar al programa.
pub fn put(hwnd: HWND, to: Rect) {
    let Some(margins) = margins(hwnd) else {
        return;
    };
    // SAFETY: Si la ventana ya no existe, no hacen nada.
    unsafe {
        if IsZoomed(hwnd).as_bool() {
            let _ = ShowWindowAsync(hwnd, SW_SHOWNOACTIVATE);
        } else if place(hwnd) == Some(to) {
            return;
        }
        let _ = SetWindowPos(
            hwnd,
            None,
            to.left - margins.left,
            to.top - margins.top,
            to.width() + margins.left + margins.right,
            to.height() + margins.top + margins.bottom,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
        );
    }
}

/// Hay un botón del ratón pulsado ahora mismo.
pub fn is_button_down() -> bool {
    // Cualquiera de los dos: pueden estar cambiados para zurdos.
    // SAFETY: Consulta de solo lectura.
    [VK_LBUTTON, VK_RBUTTON]
        .iter()
        .any(|key| unsafe { GetAsyncKeyState(i32::from(key.0)) } < 0)
}

/// Mayúsculas está pulsada ahora mismo.
pub fn is_shift_down() -> bool {
    // SAFETY: Consulta de solo lectura.
    unsafe { GetAsyncKeyState(i32::from(VK_SHIFT.0)) < 0 }
}
