//! Reserva de espacio en los bordes mediante la API AppBar: Explorer encoge
//! el área de trabajo y las ventanas maximizadas no quedan bajo la barra.

use std::mem::size_of;

use blazon_core::{Edge, Rect};
use windows::{
    Win32::{
        Foundation::HWND,
        UI::{
            Shell::{
                ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE,
                ABM_SETPOS, APPBARDATA, SHAppBarMessage,
            },
            WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_POPUP},
        },
    },
    core::w,
};

use crate::{from_win, to_win};

/// Espacio reservado para una ventana. Se libera al soltarlo.
pub struct AppBar {
    hwnd: HWND,
    reserved: Option<Rect>,
}

impl AppBar {
    /// Explorer enviará sus avisos (`ABN_*`) a `hwnd` como `callback`.
    pub fn register(hwnd: HWND, callback: u32) -> Self {
        let mut data = data(hwnd);
        data.uCallbackMessage = callback;
        // SAFETY: `data` está inicializado y solo se usa durante la llamada.
        unsafe { SHAppBarMessage(ABM_NEW, &mut data) };
        Self {
            hwnd,
            reserved: None,
        }
    }

    /// Reserva `thickness` píxeles en `edge` y devuelve el lugar concedido,
    /// que puede estar desplazado por otras barras en el mismo borde.
    pub fn reserve(&mut self, monitor: Rect, edge: Edge, thickness: i32) -> Rect {
        let mut data = data(self.hwnd);
        data.uEdge = match edge {
            Edge::Left => ABE_LEFT,
            Edge::Top => ABE_TOP,
            Edge::Right => ABE_RIGHT,
            Edge::Bottom => ABE_BOTTOM,
        };
        data.rc = to_win(edge.strip(monitor, thickness));
        // SAFETY: Igual que en `register`.
        unsafe { SHAppBarMessage(ABM_QUERYPOS, &mut data) };
        let granted = edge.strip(from_win(data.rc), thickness);
        // Reservar avisa a las demás barras; repetirlo sin cambios haría que
        // las de dos monitores se avisaran entre sí sin parar.
        if self.reserved != Some(granted) {
            data.rc = to_win(granted);
            // SAFETY: Igual que en `register`.
            unsafe { SHAppBarMessage(ABM_SETPOS, &mut data) };
            self.reserved = Some(granted);
        }
        granted
    }

    /// La próxima reserva se hará aunque no cambie: al despertar o al cambiar
    /// de pantallas, Windows puede olvidar la anterior.
    pub fn forget(&mut self) {
        self.reserved = None;
    }
}

impl Drop for AppBar {
    fn drop(&mut self) {
        // SAFETY: Igual que en `register`.
        unsafe { SHAppBarMessage(ABM_REMOVE, &mut data(self.hwnd)) };
    }
}

/// Hace que Explorer recalcule las reservas y descarte las de procesos muertos.
pub fn purge_dead() {
    // SAFETY: Ventana auxiliar invisible, creada y destruida en este hilo.
    unsafe {
        if let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            None,
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        ) {
            drop(AppBar::register(hwnd, 0));
            let _ = DestroyWindow(hwnd);
        }
    }
}

fn data(hwnd: HWND) -> APPBARDATA {
    APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: hwnd,
        ..Default::default()
    }
}
