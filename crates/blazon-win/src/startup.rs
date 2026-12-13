//! Abrir Blazon al iniciar sesión en Windows.

use windows::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
        System::Registry::{
            HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW,
            RegSetKeyValueW,
        },
    },
    core::{HSTRING, PCWSTR, Result, w},
};

const KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const NAME: PCWSTR = w!("Blazon");

pub fn is_enabled() -> bool {
    // SAFETY: Solo se pregunta si existe, sin leer el valor.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            KEY,
            NAME,
            RRF_RT_REG_SZ,
            None,
            None,
            None,
        ) == ERROR_SUCCESS
    }
}

/// Apunta o quita el ejecutable que está en marcha.
pub fn set(enabled: bool) -> Result<()> {
    if !enabled {
        // SAFETY: Nombres estáticos.
        let error = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, KEY, NAME) };
        return if error == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            error.ok()
        };
    }
    let exe = std::env::current_exe()?;
    let line = HSTRING::from(format!("\"{}\"", exe.display()));
    // SAFETY: El texto acaba en cero, que cuenta en el tamaño.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            KEY,
            NAME,
            REG_SZ.0,
            Some(line.as_ptr().cast()),
            (line.len() as u32 + 1) * 2,
        )
        .ok()
    }
}
