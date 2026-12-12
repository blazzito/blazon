//! Menús contextuales nativos.

use windows::{
    Win32::{
        Foundation::{HWND, POINT},
        UI::WindowsAndMessaging::{
            AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, GetForegroundWindow, HMENU,
            MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING, SetForegroundWindow, TPM_NOANIMATION,
            TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
        },
    },
    core::{HSTRING, PCWSTR},
};

pub enum Entry<T> {
    Command(String, T),
    /// Como una orden, con marca de "este es el actual".
    Checked(String, T),
    /// Encabeza las filas que siguen; no se puede elegir.
    Title(String),
    Separator,
}

/// Muestra el menú junto al puntero y devuelve lo elegido. Windows atiende
/// los mensajes mientras tanto; los eventos quedan en cola hasta que se cierra.
pub fn show<T>(owner: HWND, entries: Vec<Entry<T>>) -> Option<T> {
    // SAFETY: El menú se crea y se destruye aquí, y `owner` es de este hilo.
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        let mut values = Vec::new();
        fill(menu, entries, &mut values);
        let mut pointer = POINT::default();
        let _ = GetCursorPos(&mut pointer);
        // Sin estar en primer plano, el menú no se cerraría al pulsar fuera.
        let previous = GetForegroundWindow();
        let _ = SetForegroundWindow(owner);
        // Con el fundido de apertura, Windows 11 (visto en la 26300.10251) deja
        // el menú en blanco y solo pinta la fila bajo el puntero. En los
        // submenús no se puede quitar: por eso no los hay.
        let chosen = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NOANIMATION | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            pointer.x,
            pointer.y,
            None,
            owner,
            None,
        );
        // Si se pulsó otra ventana, ya es ella la activa.
        if GetForegroundWindow() == owner {
            let _ = SetForegroundWindow(previous);
        }
        let _ = DestroyMenu(menu);
        values.into_iter().nth((chosen.0 as usize).checked_sub(1)?)
    }
}

/// Las órdenes se numeran desde 1 según su posición en `values`.
unsafe fn fill<T>(menu: HMENU, entries: Vec<Entry<T>>, values: &mut Vec<T>) {
    for entry in entries {
        let (flags, text, id) = match entry {
            Entry::Command(text, value) => {
                values.push(value);
                (MF_STRING, text, values.len())
            }
            Entry::Checked(text, value) => {
                values.push(value);
                (MF_STRING | MF_CHECKED, text, values.len())
            }
            Entry::Title(text) => (MF_STRING | MF_GRAYED, text, 0),
            Entry::Separator => (MF_SEPARATOR, String::new(), 0),
        };
        // El ampersand marcaría una tecla de acceso.
        let text = HSTRING::from(text.replace('&', "&&"));
        // SAFETY: La cadena vive durante la llamada.
        unsafe {
            let _ = AppendMenuW(menu, flags, id, PCWSTR(text.as_ptr()));
        }
    }
}
