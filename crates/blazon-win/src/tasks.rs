//! Ventanas abiertas, agrupables por aplicación.

use std::{collections::HashMap, mem::size_of, path::Path};

use blazon_core::Rect;
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, HWND, LPARAM, RECT, WPARAM},
        Graphics::{
            Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
            Gdi::{
                GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
            },
        },
        Storage::Packaging::Appx::GetApplicationUserModelId,
        System::Threading::{
            OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
            QueryFullProcessImageNameW,
        },
        UI::{
            Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow},
            WindowsAndMessaging::{
                EnumWindows, GW_OWNER, GWL_EXSTYLE, GWL_STYLE, GetForegroundWindow, GetWindow,
                GetWindowLongPtrW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
                IsIconic, IsWindowVisible, IsZoomed, PostMessageW, SW_MINIMIZE, SW_RESTORE,
                SetForegroundWindow, ShowWindowAsync, WM_CLOSE, WS_CAPTION, WS_EX_APPWINDOW,
                WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
            },
        },
    },
    core::{BOOL, PWSTR},
};

use crate::apps;

#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub hwnd: HWND,
    /// Identidad de su aplicación, que también sirve para abrirla.
    pub app: String,
    pub title: String,
    pub monitor: HMONITOR,
    pub minimized: bool,
    pub active: bool,
    /// Ocupa su monitor entero, como un juego o un vídeo.
    pub fullscreen: bool,
}

#[derive(Default)]
pub struct Tasks {
    /// AUMID de ventana → identidad abrible, si la aplicación está instalada.
    installed: HashMap<String, Option<String>>,
}

impl Tasks {
    /// Ventanas del escritorio virtual actual, de la más reciente a la menos.
    pub fn list(&mut self) -> Vec<Window> {
        let mut handles: Vec<HWND> = Vec::new();
        // SAFETY: `handles` vive durante la enumeración, que es síncrona.
        unsafe {
            let _ = EnumWindows(Some(collect), LPARAM(&raw mut handles as isize));
        }
        // SAFETY: Consulta de solo lectura.
        let active = unsafe { GetForegroundWindow() };
        handles
            .into_iter()
            .filter(|&hwnd| is_task(hwnd))
            .filter_map(|hwnd| self.describe(hwnd, active))
            .collect()
    }

    fn describe(&mut self, hwnd: HWND, active: HWND) -> Option<Window> {
        // SAFETY: Consultas de solo lectura; si la ventana desaparece a mitad
        // devuelven valores vacíos.
        let (monitor, minimized) = unsafe {
            (
                MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
                IsIconic(hwnd).as_bool(),
            )
        };
        Some(Window {
            hwnd,
            app: self.identify(hwnd)?,
            title: title(hwnd),
            monitor,
            minimized,
            active: hwnd == active,
            fullscreen: !minimized && is_fullscreen(hwnd, monitor),
        })
    }

    fn identify(&mut self, hwnd: HWND) -> Option<String> {
        let process = Process::of(hwnd);
        let aumids = [
            window_aumid(hwnd),
            process.as_ref().and_then(Process::aumid),
        ];
        for aumid in aumids.into_iter().flatten() {
            let known = self
                .installed
                .entry(aumid)
                .or_insert_with_key(|aumid| apps::installed(aumid));
            if known.is_some() {
                return known.clone();
            }
        }
        process?.app()
    }
}

/// Identidad abrible de un proceso.
pub fn app_of(pid: u32) -> Option<String> {
    let process = Process::open(pid)?;
    let aumid = process.aumid().and_then(|aumid| apps::installed(&aumid));
    aumid.or_else(|| process.app())
}

/// Trae la ventana al frente, restaurándola si hace falta.
pub fn activate(hwnd: HWND) {
    // SAFETY: Si la ventana ya no existe, las llamadas no hacen nada.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindowAsync(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
}

pub fn minimize(hwnd: HWND) {
    // SAFETY: Igual que en `activate`.
    unsafe {
        let _ = ShowWindowAsync(hwnd, SW_MINIMIZE);
    }
}

/// Pide a la ventana que se cierre; puede preguntar si hay algo sin guardar.
pub fn close(hwnd: HWND) {
    // SAFETY: Igual que en `activate`.
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

unsafe extern "system" fn collect(hwnd: HWND, handles: LPARAM) -> BOOL {
    // SAFETY: `handles` es el Vec de `list`.
    unsafe { (*(handles.0 as *mut Vec<HWND>)).push(hwnd) };
    true.into()
}

/// Las mismas reglas que Alt+Tab.
fn is_task(hwnd: HWND) -> bool {
    // SAFETY: Consultas de solo lectura.
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            return false;
        }
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let forced = style & WS_EX_APPWINDOW.0 != 0;
        let hidden = style & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0;
        let owned = GetWindow(hwnd, GW_OWNER).is_ok_and(|owner| !owner.is_invalid());
        if !forced && (hidden || owned) {
            return false;
        }
        // Windows "encapota" las ventanas de otros escritorios virtuales y las
        // de apps suspendidas.
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        );
        cloaked == 0 && !title(hwnd).is_empty()
    }
}

fn is_fullscreen(hwnd: HWND, monitor: HMONITOR) -> bool {
    let mut rect = RECT::default();
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: Consultas de solo lectura sobre estructuras locales.
    unsafe {
        let known =
            GetWindowRect(hwnd, &mut rect).is_ok() && GetMonitorInfoW(monitor, &mut info).as_bool();
        // Una ventana maximizada normal también cubre el monitor si nadie
        // reserva espacio, pero conserva su barra de título.
        let caption = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_CAPTION.0 == WS_CAPTION.0;
        let maximized = caption && IsZoomed(hwnd).as_bool();
        let (window, screen): (Rect, Rect) =
            (crate::from_win(rect), crate::from_win(info.rcMonitor));
        known && !maximized && window.covers(screen)
    }
}

fn title(hwnd: HWND) -> String {
    let mut buffer = [0u16; 256];
    // SAFETY: Búfer local; no espera a la otra aplicación.
    let length = unsafe { GetWindowTextW(hwnd, &mut buffer) };
    String::from_utf16_lossy(&buffer[..length.max(0) as usize])
}

fn window_aumid(hwnd: HWND) -> Option<String> {
    // SAFETY: Consulta de solo lectura.
    let store: IPropertyStore = unsafe { SHGetPropertyStoreForWindow(hwnd) }.ok()?;
    apps::aumid(&store)
}

struct Process(HANDLE);

impl Process {
    fn of(hwnd: HWND) -> Option<Self> {
        let mut pid = 0;
        // SAFETY: Consulta de solo lectura.
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        Self::open(pid)
    }

    fn open(pid: u32) -> Option<Self> {
        // SAFETY: El identificador se cierra al soltarlo.
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
            .ok()
            .map(Self)
    }

    /// Su ejecutable, o el Explorador, que no se abre por su ruta.
    fn app(&self) -> Option<String> {
        let path = self.path()?;
        let name = Path::new(&path).file_name()?;
        if name.eq_ignore_ascii_case("explorer.exe") {
            return Some(apps::EXPLORER.to_owned());
        }
        Some(path)
    }

    /// Solo la tienen las aplicaciones empaquetadas, como las de la Tienda.
    fn aumid(&self) -> Option<String> {
        let mut buffer = [0u16; 256];
        let mut length = buffer.len() as u32;
        // SAFETY: Búfer local, con su tamaño.
        let read = unsafe {
            GetApplicationUserModelId(self.0, &mut length, Some(PWSTR(buffer.as_mut_ptr())))
        };
        // `length` incluye el cero final.
        read.is_ok()
            .then(|| String::from_utf16_lossy(&buffer[..length.saturating_sub(1) as usize]))
    }

    fn path(&self) -> Option<String> {
        let mut buffer = [0u16; 1024];
        let mut length = buffer.len() as u32;
        // SAFETY: Búfer local, con su tamaño.
        unsafe {
            QueryFullProcessImageNameW(
                self.0,
                PROCESS_NAME_WIN32,
                PWSTR(buffer.as_mut_ptr()),
                &mut length,
            )
            .ok()?;
        }
        Some(String::from_utf16_lossy(&buffer[..length as usize]))
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: Lo abrió `open`.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
