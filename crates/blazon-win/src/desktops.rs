//! Escritorios virtuales. Windows no ofrece una API pública para enumerarlos
//! ni cambiarlos: se leen del registro y se manejan con sus atajos de teclado.
//! Si el registro no tiene lo esperado, se actúa como si hubiera uno solo.

use blazon_core::Rect;
use windows::{
    Win32::{
        Foundation::HWND,
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
            Registry::{HKEY_CURRENT_USER, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegGetValueW},
        },
        UI::{
            Input::KeyboardAndMouse::{VK_CONTROL, VK_D, VK_F4, VK_LEFT, VK_LWIN, VK_RIGHT},
            Shell::{IVirtualDesktopManager, VirtualDesktopManager},
            WindowsAndMessaging::{
                GetShellWindow, GetSystemMetrics, IsIconic, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
                SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
            },
        },
    },
    core::{GUID, HSTRING, PCWSTR, w},
};

use crate::{desktop, keys, signal::Signal, tasks};

const KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops");
const GUID_SIZE: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Desktops {
    pub count: usize,
    pub current: usize,
}

/// Un escritorio y lo que tiene abierto.
#[derive(Clone, Debug, PartialEq)]
pub struct Space {
    pub name: String,
    pub current: bool,
    /// De la más reciente a la menos. Las minimizadas no tienen sitio.
    pub windows: Vec<(HWND, Option<Rect>)>,
}

/// Todos, con sus ventanas.
pub fn spaces() -> Vec<Space> {
    let Desktops { count, current } = read();
    let ids = binary(w!("VirtualDesktopIDs")).unwrap_or_default();
    let ids: Vec<GUID> = ids.as_chunks().0.iter().map(guid).collect();
    let mut spaces: Vec<Space> = (0..count)
        .map(|index| Space {
            name: ids
                .get(index)
                .and_then(name)
                .unwrap_or_else(|| format!("Escritorio {}", index + 1)),
            current: index == current,
            windows: Vec::new(),
        })
        .collect();
    // SAFETY: COM ya está iniciado en este hilo.
    let manager: Option<IVirtualDesktopManager> =
        unsafe { CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_INPROC_SERVER) }.ok();
    for hwnd in tasks::all() {
        let index = if tasks::is_cloaked(hwnd) {
            // SAFETY: Consulta de solo lectura.
            let id = manager
                .as_ref()
                .and_then(|manager| unsafe { manager.GetWindowDesktopId(hwnd) }.ok());
            // Las del actual que no se ven son apps suspendidas.
            ids.iter()
                .position(|other| Some(*other) == id)
                .filter(|&index| index != current)
        } else {
            Some(current)
        };
        if let Some(index) = index {
            // SAFETY: Consulta de solo lectura.
            let minimized = unsafe { IsIconic(hwnd) }.as_bool();
            let place = (!minimized).then(|| desktop::frame(hwnd)).flatten();
            spaces[index].windows.push((hwnd, place));
        }
    }
    spaces
}

/// La que muestra el fondo, que ocupa todos los monitores.
pub fn wallpaper() -> HWND {
    // SAFETY: Consulta de solo lectura.
    unsafe { GetShellWindow() }
}

/// Lo que ocupan todos los monitores juntos.
pub fn screen() -> Rect {
    // SAFETY: Consultas de solo lectura.
    let [left, top, width, height] = [
        SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN,
        SM_CXVIRTUALSCREEN,
        SM_CYVIRTUALSCREEN,
    ]
    .map(|metric| unsafe { GetSystemMetrics(metric) });
    Rect {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

/// Crea uno al final y pasa a él.
pub fn create() {
    keys::chord(&[VK_CONTROL, VK_LWIN, VK_D]);
}

/// Cierra el actual. Windows lleva sus ventanas al de al lado.
pub fn close_current() {
    keys::chord(&[VK_CONTROL, VK_LWIN, VK_F4]);
}

pub fn read() -> Desktops {
    let (count, current) = stored();
    Desktops {
        count: count.max(1),
        current: current.unwrap_or(0),
    }
}

/// Windows escribe la lista y cuál es el actual por separado: al quitar uno
/// pasa un momento sin que coincidan.
pub fn is_settled() -> bool {
    stored().1.is_some()
}

/// Cuántos hay, y cuál es el actual.
fn stored() -> (usize, Option<usize>) {
    let all = binary(w!("VirtualDesktopIDs")).unwrap_or_default();
    let current = binary(w!("CurrentVirtualDesktop")).unwrap_or_default();
    let ids = all.as_chunks::<GUID_SIZE>().0;
    let current = ids.iter().position(|id| id[..] == current[..]);
    (ids.len(), current)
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

/// Como los guarda el registro.
fn guid(bytes: &[u8; GUID_SIZE]) -> GUID {
    let [a, b, c, d, e, f, g, h, rest @ ..] = *bytes;
    GUID {
        data1: u32::from_le_bytes([a, b, c, d]),
        data2: u16::from_le_bytes([e, f]),
        data3: u16::from_le_bytes([g, h]),
        data4: rest,
    }
}

/// El que le haya puesto el usuario.
fn name(id: &GUID) -> Option<String> {
    // SAFETY: La clave sigue a la vista mientras se usa el puntero.
    let key = HSTRING::from(format!("{}\\Desktops\\{{{id:?}}}", unsafe {
        KEY.display()
    }));
    let mut text = [0u16; 128];
    let mut size = size_of_val(&text) as u32;
    // SAFETY: Búfer local, con su tamaño.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            w!("Name"),
            RRF_RT_REG_SZ,
            None,
            Some(text.as_mut_ptr().cast()),
            Some(&mut size),
        )
        .ok()
        .ok()?;
    }
    let length = text.iter().position(|&unit| unit == 0)?;
    let name = String::from_utf16_lossy(&text[..length]);
    (!name.is_empty()).then_some(name)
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
