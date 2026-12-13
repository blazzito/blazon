//! Oculta la barra de tareas de Windows y la devuelve como estaba.
//!
//! Explorer vuelve a mostrar la barra si solo se oculta la ventana, así que se
//! activa su ocultación automática (que libera el espacio) y se hace
//! transparente e intangible. El ajuste original del usuario se guarda en disco
//! antes de tocar nada: así se puede restaurar aunque Blazon muera.

use std::{fs, io, mem::size_of, path::PathBuf};

use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM},
        UI::{
            Shell::{ABM_GETSTATE, ABM_SETSTATE, ABS_AUTOHIDE, APPBARDATA, SHAppBarMessage},
            WindowsAndMessaging::{
                FindWindowExW, GWL_EXSTYLE, GetWindowLongPtrW, GetWindowThreadProcessId, LWA_ALPHA,
                SetLayeredWindowAttributes, SetWindowLongPtrW, WS_EX_LAYERED, WS_EX_TRANSPARENT,
            },
        },
    },
    core::w,
};

const HIDDEN: isize = (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) as isize;

/// Oculta la barra en todos los monitores. Se puede repetir sin efectos, y
/// hay que hacerlo cuando Explorer reinicia o la vuelve a mostrar.
pub fn hide() -> io::Result<()> {
    let bars = windows();
    if bars.is_empty() || bars.iter().all(|&bar| is_hidden(bar)) {
        return Ok(());
    }
    let file = state_file();
    // Si el archivo ya existe viene de una sesión interrumpida, y guarda el
    // ajuste del usuario; el actual es el nuestro.
    if !file.exists() {
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder)?;
        }
        fs::write(&file, if autohides() { "1" } else { "0" })?;
    }
    set_autohide(true);
    for bar in bars {
        // SAFETY: Cambia el estilo de una ventana existente; si acaba de
        // cerrarse, las llamadas fallan sin más.
        unsafe {
            let style = GetWindowLongPtrW(bar, GWL_EXSTYLE);
            SetWindowLongPtrW(bar, GWL_EXSTYLE, style | HIDDEN);
            let _ = SetLayeredWindowAttributes(bar, COLORREF(0), 0, LWA_ALPHA);
        }
    }
    Ok(())
}

/// Devuelve la barra a su estado original. Sin efecto si no se ocultó.
pub fn restore() {
    let file = state_file();
    let Ok(original) = fs::read_to_string(&file) else {
        return;
    };
    let bars = windows();
    if bars.is_empty() {
        // Explorer no está: se conserva el archivo para intentarlo después.
        return;
    }
    for bar in bars {
        // SAFETY: Igual que en `hide`.
        unsafe {
            let _ = SetLayeredWindowAttributes(bar, COLORREF(0), 255, LWA_ALPHA);
            let style = GetWindowLongPtrW(bar, GWL_EXSTYLE);
            SetWindowLongPtrW(bar, GWL_EXSTYLE, style & !HIDDEN);
        }
    }
    set_autohide(original.trim() == "1");
    let _ = fs::remove_file(file);
}

fn is_hidden(bar: HWND) -> bool {
    // SAFETY: Consulta de solo lectura.
    unsafe { GetWindowLongPtrW(bar, GWL_EXSTYLE) & HIDDEN == HIDDEN }
}

fn state_file() -> PathBuf {
    crate::data_folder().join("taskbar-original")
}

fn windows() -> Vec<HWND> {
    let mut found = Vec::new();
    for class in [w!("Shell_TrayWnd"), w!("Shell_SecondaryTrayWnd")] {
        let mut previous = None;
        // SAFETY: Búsqueda de solo lectura con nombres estáticos.
        while let Ok(bar) = unsafe { FindWindowExW(None, previous, class, None) } {
            if !is_ours(bar) {
                found.push(bar);
            }
            previous = Some(bar);
        }
    }
    found
}

/// La barra principal de Explorer.
pub(crate) fn explorer_bar() -> Option<HWND> {
    windows().first().copied()
}

/// `tray` crea una ventana con la misma clase.
fn is_ours(bar: HWND) -> bool {
    let mut process = 0;
    // SAFETY: Consulta de solo lectura.
    unsafe { GetWindowThreadProcessId(bar, Some(&mut process)) };
    process == std::process::id()
}

fn autohides() -> bool {
    // SAFETY: La estructura está inicializada y solo se usa en la llamada.
    unsafe { SHAppBarMessage(ABM_GETSTATE, &mut state(0)) as u32 & ABS_AUTOHIDE != 0 }
}

fn set_autohide(enabled: bool) {
    let value = if enabled { ABS_AUTOHIDE } else { 0 };
    // SAFETY: Igual que en `autohides`.
    unsafe { SHAppBarMessage(ABM_SETSTATE, &mut state(value)) };
}

fn state(value: u32) -> APPBARDATA {
    APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: windows().first().copied().unwrap_or_default(),
        lParam: LPARAM(value as isize),
        ..Default::default()
    }
}
