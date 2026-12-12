//! Escritorios virtuales. Windows no ofrece una API pública para enumerarlos
//! ni cambiarlos: se leen del registro y se cambian con Ctrl+Win+flechas. Si
//! el registro no tiene lo esperado, se actúa como si hubiera uno solo.

use windows::{
    Win32::{
        System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_BINARY, RegGetValueW},
        UI::Input::KeyboardAndMouse::{VK_CONTROL, VK_LEFT, VK_LWIN, VK_RIGHT},
    },
    core::{PCWSTR, w},
};

use crate::{keys, signal::Signal};

const KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops");
const GUID_SIZE: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Desktops {
    pub count: usize,
    pub current: usize,
}

pub fn read() -> Desktops {
    let all = binary(w!("VirtualDesktopIDs")).unwrap_or_default();
    let current = binary(w!("CurrentVirtualDesktop")).unwrap_or_default();
    Desktops {
        count: (all.len() / GUID_SIZE).max(1),
        current: all
            .as_chunks::<GUID_SIZE>()
            .0
            .iter()
            .position(|id| id[..] == current[..])
            .unwrap_or(0),
    }
}

pub fn watch(signal: Signal) {
    crate::signal::watch_registry(KEY, signal);
}

pub fn switch_to(target: usize) {
    let Desktops { count, current } = read();
    let target = target.min(count - 1);
    let arrow = if target < current { VK_LEFT } else { VK_RIGHT };
    for _ in 0..target.abs_diff(current) {
        keys::chord(&[VK_CONTROL, VK_LWIN, arrow]);
    }
}

fn binary(name: PCWSTR) -> Option<Vec<u8>> {
    let mut size = 0;
    // SAFETY: La primera llamada pide el tamaño; la segunda llena un búfer de
    // ese tamaño, y falla si entretanto ha crecido.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            KEY,
            name,
            RRF_RT_REG_BINARY,
            None,
            None,
            Some(&mut size),
        )
        .ok()
        .ok()?;
        let mut data = vec![0u8; size as usize];
        RegGetValueW(
            HKEY_CURRENT_USER,
            KEY,
            name,
            RRF_RT_REG_BINARY,
            None,
            Some(data.as_mut_ptr().cast()),
            Some(&mut size),
        )
        .ok()
        .ok()?;
        data.truncate(size as usize);
        Some(data)
    }
}
