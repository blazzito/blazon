//! Ventanas abiertas, agrupables por aplicación.

use std::{collections::HashMap, mem::size_of, path::Path};

use blazon_core::Rect;
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, HWND, LPARAM, POINT, RECT, WPARAM},
        Graphics::{
            Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
            Gdi::{
                GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
                MonitorFromWindow,
            },
        },
        Storage::Packaging::Appx::GetApplicationUserModelId,
        System::Threading::{
            OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
            QueryFullProcessImageNameW, TerminateProcess,
        },
        UI::{
            Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow},
            WindowsAndMessaging::{
                EnumWindows, FindWindowExW, GW_OWNER, GWL_EXSTYLE, GWL_STYLE, GetCursorPos,
                GetForegroundWindow, GetWindow, GetWindowLongPtrW, GetWindowPlacement,
                GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
                IsZoomed, PostMessageW, SW_MINIMIZE, SW_RESTORE, SW_SHOWMAXIMIZED,
                SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow,
                SetWindowPlacement, SetWindowPos, ShowWindowAsync, WINDOWPLACEMENT, WM_CLOSE,
                WPF_ASYNCWINDOWPLACEMENT, WS_CAPTION, WS_EX_APPWINDOW, WS_EX_NOACTIVATE,
                WS_EX_TOOLWINDOW, WS_POPUP,
            },
        },
    },
    core::{BOOL, PWSTR, Result, w},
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
    /// Se ha minimizado desde la pantalla completa, como hacen los juegos al
    /// perder el foco: dejan de dibujar y su miniatura sale negra.
    pub asleep: bool,
}

#[derive(Default)]
pub struct Tasks {
    /// AUMID de ventana → identidad abrible, si la aplicación está instalada.
    installed: HashMap<String, Option<String>>,
}

impl Tasks {
    /// Ventanas del escritorio virtual actual, de la más reciente a la menos.
    pub fn list(&mut self) -> Vec<Window> {
        // SAFETY: Consulta de solo lectura.
        let active = unsafe { GetForegroundWindow() };
        all()
            .into_iter()
            .filter(|&hwnd| !is_cloaked(hwnd))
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
            asleep: minimized && was_fullscreen(hwnd),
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

/// La baja sin cambiarle el tamaño.
pub fn lower(hwnd: HWND, by: i32) {
    let Some(now) = bounds(hwnd) else {
        return;
    };
    // SAFETY: Sin esperar a la otra aplicación. Si es de un administrador,
    // Windows no lo permite y se queda donde estaba.
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            None,
            now.left,
            now.top + by,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
        );
    }
}

/// Coloca una ventana maximizada en `free`. Sus bordes siguen sobresaliendo de
/// la pantalla, como los deja Windows.
pub fn refit(hwnd: HWND, screen: Rect, free: Rect) {
    let Some(now) = bounds(hwnd) else {
        return;
    };
    let to = blazon_core::refitted(now, screen, free);
    // SAFETY: Igual que en `lower`.
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            None,
            to.left,
            to.top,
            to.width(),
            to.height(),
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
        );
    }
}

pub fn is_maximized(hwnd: HWND) -> bool {
    // SAFETY: Consulta de solo lectura.
    unsafe { IsZoomed(hwnd) }.as_bool()
}

pub fn minimize(hwnd: HWND) {
    // SAFETY: Igual que en `activate`.
    unsafe {
        let _ = ShowWindowAsync(hwnd, SW_MINIMIZE);
    }
}

/// Una ventana que el usuario tiene cogida, y dónde estaba.
pub struct Held {
    pub hwnd: HWND,
    start: Rect,
    placement: WINDOWPLACEMENT,
}

impl Held {
    pub fn new(hwnd: HWND) -> Option<Self> {
        let mut placement = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        // SAFETY: Estructura local con su tamaño.
        unsafe { GetWindowPlacement(hwnd, &mut placement) }.ok()?;
        Some(Self {
            hwnd,
            start: bounds(hwnd)?,
            placement,
        })
    }

    /// La está moviendo. Windows avisa igual cuando solo cambia de tamaño.
    pub fn is_moving(&self) -> bool {
        bounds(self.hwnd).is_some_and(|now| now != self.start && !now.is_resized_from(self.start))
    }

    /// La deja entera y centrada en la pantalla donde está el puntero, con el
    /// tamaño que tenía; si estaba maximizada, como estaba.
    pub fn settle(&self) {
        // SAFETY: Estructuras locales. Sin esperar a la otra aplicación, y si
        // la ventana ya no existe no hacen nada.
        unsafe {
            if self.placement.showCmd == SW_SHOWMAXIMIZED.0 as u32 {
                let placement = WINDOWPLACEMENT {
                    flags: self.placement.flags | WPF_ASYNCWINDOWPLACEMENT,
                    ..self.placement
                };
                let _ = SetWindowPlacement(self.hwnd, &placement);
                return;
            }
            let mut pointer = POINT::default();
            let _ = GetCursorPos(&mut pointer);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let monitor = MonitorFromPoint(pointer, MONITOR_DEFAULTTONEAREST);
            if !GetMonitorInfoW(monitor, &mut info).as_bool() {
                return;
            }
            let place = self.start.centered_in(crate::from_win(info.rcWork));
            let _ = SetWindowPos(
                self.hwnd,
                None,
                place.left,
                place.top,
                place.width(),
                place.height(),
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
            );
        }
    }
}

fn bounds(hwnd: HWND) -> Option<Rect> {
    let mut rect = RECT::default();
    // SAFETY: Estructura local.
    unsafe { GetWindowRect(hwnd, &mut rect) }.ok()?;
    Some(crate::from_win(rect))
}

/// Pide a la ventana que se cierre; puede preguntar si hay algo sin guardar.
pub fn close(hwnd: HWND) {
    // SAFETY: Igual que en `activate`.
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

/// Las de todos los escritorios virtuales, de la más reciente a la menos.
pub(crate) fn all() -> Vec<HWND> {
    let mut handles: Vec<HWND> = Vec::new();
    // SAFETY: `handles` vive durante la enumeración, que es síncrona.
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&raw mut handles as isize));
    }
    handles.retain(|&hwnd| is_task(hwnd));
    handles
}

/// De quién son esas ventanas, sin repetir.
pub fn processes(windows: &[HWND]) -> Vec<u32> {
    let mut found: Vec<u32> = windows.iter().filter_map(|&hwnd| owner(hwnd)).collect();
    found.sort_unstable();
    found.dedup();
    found
}

/// Las de la Tienda están dentro de una ventana de `ApplicationFrameHost`, que
/// las comparte todas: hay que buscar la suya.
fn owner(hwnd: HWND) -> Option<u32> {
    let process = |hwnd| {
        let mut pid = 0;
        // SAFETY: Consulta de solo lectura.
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        (pid != 0).then_some(pid)
    };
    let host = process(hwnd)?;
    let path = Process::open(host).and_then(|process| process.path());
    let name = path.as_ref().and_then(|path| Path::new(path).file_name());
    if !name.is_some_and(|name| name.eq_ignore_ascii_case("ApplicationFrameHost.exe")) {
        return Some(host);
    }
    // SAFETY: Consulta de solo lectura.
    let inner = unsafe { FindWindowExW(Some(hwnd), None, w!("Windows.UI.Core.CoreWindow"), None) };
    process(inner.ok()?)
}

/// Lo termina sin avisarle: se pierde lo que no esté guardado.
pub fn kill(process: u32) -> Result<()> {
    // SAFETY: El identificador se cierra al soltar `process`.
    unsafe {
        let process = Process(OpenProcess(PROCESS_TERMINATE, false, process)?);
        TerminateProcess(process.0, 1)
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
        !title(hwnd).is_empty()
    }
}

/// Windows "encapota" las ventanas de otros escritorios virtuales y las de
/// apps suspendidas.
pub(crate) fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: `cloaked` tiene el tamaño declarado.
    unsafe {
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        );
    }
    cloaked != 0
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
        known
            && blazon_core::is_fullscreen(
                crate::from_win(rect),
                crate::from_win(info.rcMonitor),
                crate::from_win(info.rcWork),
                maximized,
            )
    }
}

/// Una ventana minimizada sin marco ni título vuelve a pantalla completa. Su
/// tamaño no ayuda: el que guarda Windows es el de antes de ocuparla.
fn was_fullscreen(hwnd: HWND) -> bool {
    // SAFETY: Consulta de solo lectura.
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
    style & WS_POPUP.0 != 0 && style & WS_CAPTION.0 == 0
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

/// El programa de una ventana.
pub(crate) fn program(window: isize) -> Option<String> {
    Process::of(HWND(window as _))?.path()
}

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: Lo abrió `open`.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
