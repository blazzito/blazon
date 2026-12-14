//! Oculta los iconos del escritorio de Windows y los devuelve como estaban.
//!
//! Solo se oculta la lista que los dibuja, dentro de Explorer: ni se tocan los
//! archivos ni se cambia el ajuste del usuario, y reiniciar Explorer los
//! devuelve pase lo que pase. Antes se deja una marca en disco, para que el
//! guardián los enseñe aunque Blazon muera.

use std::{fs, io, path::PathBuf};

use windows::{
    Win32::{
        Foundation::HWND,
        UI::{
            Shell::{SHELLSTATEA, SHGetSetSettings, SSF_HIDEICONS},
            WindowsAndMessaging::{
                FindWindowExW, IsWindowVisible, SW_HIDE, SW_SHOWNA, ShowWindowAsync,
            },
        },
    },
    core::{PCWSTR, w},
};

/// Oculta los iconos. Se puede repetir, y hay que hacerlo cuando Explorer
/// reinicia o los vuelve a enseñar. Devuelve `false` si no había nada que
/// ocultar: o ya lo estaban, o los tenía ocultos el usuario.
pub fn hide() -> io::Result<bool> {
    let Some(list) = list().filter(|&list| is_visible(list)) else {
        return Ok(false);
    };
    let mark = mark();
    if let Some(folder) = mark.parent() {
        fs::create_dir_all(folder)?;
    }
    fs::write(&mark, "")?;
    show(list, false);
    Ok(true)
}

/// Los vuelve a enseñar, salvo que el usuario los quiera ocultos. Sin efecto si
/// no se ocultaron.
pub fn restore() {
    let mark = mark();
    if !mark.exists() {
        return;
    }
    // Sin Explorer se conserva la marca, para intentarlo después.
    if let Some(list) = list() {
        if !hidden_by_user() {
            show(list, true);
        }
        let _ = fs::remove_file(mark);
    }
}

/// Si se ven los iconos de Windows.
pub fn are_shown() -> bool {
    list().is_some_and(is_visible)
}

/// «Mostrar iconos del escritorio», en el menú de Windows.
pub fn hidden_by_user() -> bool {
    let mut state = SHELLSTATEA::default();
    // SAFETY: Estructura local; solo se rellena lo que pide la máscara.
    unsafe { SHGetSetSettings(Some(&mut state), SSF_HIDEICONS, false) };
    // `fHideIcons` es el bit 12 del primer grupo.
    state._bitfield1 as u32 & (1 << 12) != 0
}

fn mark() -> PathBuf {
    crate::data_folder().join("desktop-icons-hidden")
}

/// La lista de iconos. Cuelga de `Progman` o, según el fondo, de un `WorkerW`.
pub fn list() -> Option<HWND> {
    for class in [w!("Progman"), w!("WorkerW")] {
        let mut previous = None;
        while let Some(top) = child(None, previous, class) {
            if let Some(view) = child(Some(top), None, w!("SHELLDLL_DefView")) {
                return child(Some(view), None, w!("SysListView32"));
            }
            previous = Some(top);
        }
    }
    None
}

fn child(parent: Option<HWND>, after: Option<HWND>, class: PCWSTR) -> Option<HWND> {
    // SAFETY: Búsqueda de solo lectura con nombres estáticos.
    unsafe { FindWindowExW(parent, after, class, None) }.ok()
}

fn is_visible(list: HWND) -> bool {
    // SAFETY: Consulta de solo lectura.
    unsafe { IsWindowVisible(list) }.as_bool()
}

fn show(list: HWND, visible: bool) {
    // SAFETY: No espera a Explorer; si la ventana ya no existe, falla sin más.
    unsafe {
        let _ = ShowWindowAsync(list, if visible { SW_SHOWNA } else { SW_HIDE });
    }
}
