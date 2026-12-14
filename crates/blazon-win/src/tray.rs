//! Bandeja del sistema y avisos sobre los iconos de las aplicaciones.
//!
//! Las aplicaciones mandan ambas cosas a la primera ventana que encuentran de
//! la clase `Shell_TrayWnd`, la barra de Explorer. Aquí se crea otra por encima
//! que anota lo que llega y se lo reenvía a Explorer sin cambios: él sigue al
//! día, y si Blazon desaparece no se pierde nada.
//!
//! Vive en su propio hilo porque las aplicaciones esperan la respuesta.

use std::{
    cell::Cell,
    collections::HashMap,
    ffi::c_void,
    sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc::channel},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Foundation::{CloseHandle, HWND, LPARAM, LRESULT, WPARAM},
        System::{
            DataExchange::COPYDATASTRUCT,
            LibraryLoader::GetModuleHandleW,
            Threading::{INFINITE, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
        },
        UI::{
            Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
            Shell::{NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION},
            WindowsAndMessaging::{
                AllowSetForegroundWindow, ChangeWindowMessageFilterEx, CreateWindowExW,
                DefWindowProcW, DestroyWindow, DispatchMessageW, EVENT_OBJECT_LOCATIONCHANGE,
                EVENT_OBJECT_SHOW, FindWindowW, GWLP_USERDATA, GetMessageW, GetPropW,
                GetWindowLongPtrW, GetWindowThreadProcessId, HICON, HWND_BROADCAST, HWND_TOPMOST,
                IsWindow, KillTimer, MSG, MSGFLT_ALLOW, OBJID_WINDOW, PostMessageW,
                PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SMTO_ABORTIFHUNG,
                SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SendMessageTimeoutW, SetPropW, SetTimer,
                SetWindowLongPtrW, SetWindowPos, WINEVENT_OUTOFCONTEXT, WM_APP, WM_COMMAND,
                WM_CONTEXTMENU, WM_COPYDATA, WM_DESTROY, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
                WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_TIMER,
                WM_USER, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
                WS_EX_TRANSPARENT, WS_POPUP,
            },
        },
    },
    core::{Result, w},
};

use crate::{
    apps::Icon,
    promoted::{self, Promoted},
    signal::Signal,
    taskbar, tasks,
};

/// `wParam` del aviso `TaskbarCreated` que envía Blazon, para reconocerlo.
pub const OWN_BROADCAST: usize = 0x424C_5A4E;

/// Petición a la ventana desde otros hilos.
const WM_STOP: u32 = WM_APP + 1;

/// `ITaskbarList3::SetOverlayIcon`, tal como llega a la barra.
const WM_OVERLAY: u32 = WM_USER + 79;
/// Margen de mensajes de `ITaskbarList` que se aceptan y reenvían.
const LAST_TASKBAR_MESSAGE: u32 = WM_USER + 0x100;

/// `dwData` de los mensajes de `Shell_NotifyIcon`.
const COPY_NOTIFY_ICON: usize = 1;
const FORWARD_TIMEOUT_MS: u32 = 3000;

/// Al ocultar la barra de Explorer, él la vuelve a subir unas cuantas veces. Lo
/// que se mande mientras tanto no llega aquí: se espera a que pase este rato
/// sin que lo haga.
const CALM_MS: u32 = 500;
/// Después, si la sube ya no es por eso.
const SETTLING: Duration = Duration::from_secs(10);
const ANNOUNCE: usize = 1;

const NIN_SELECT: u32 = WM_USER;

#[derive(Clone, Debug, PartialEq)]
pub struct TrayIcon {
    pub key: Key,
    window: isize,
    id: u32,
    callback: u32,
    version: u32,
    hidden: bool,
    pub tip: String,
    pub image: Option<Arc<Icon>>,
    /// El usuario lo quiere siempre a la vista.
    pub promoted: bool,
}

/// Qué icono es, aunque cambie de aspecto.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    Window(isize, u32),
    Guid([u8; 16]),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Left,
    Double,
    Middle,
    Right,
}

#[derive(Default)]
struct Contents {
    icons: Vec<TrayIcon>,
    /// Aviso que cada ventana ha puesto sobre su icono.
    overlays: HashMap<isize, Arc<Icon>>,
}

/// Lo que necesita el procedimiento de ventana.
struct Host {
    contents: Arc<Mutex<Contents>>,
    changed: Signal,
    real: HWND,
}

/// Al soltarla, las aplicaciones vuelven a hablar directamente con Explorer.
pub struct Tray {
    contents: Arc<Mutex<Contents>>,
    window: isize,
    thread: Option<JoinHandle<()>>,
    promoted: Vec<Promoted>,
}

impl Tray {
    /// `changed` avisa de que cambió un icono o un aviso.
    pub fn new(changed: Signal) -> Option<Self> {
        let contents = Arc::<Mutex<Contents>>::default();
        let (sender, created) = channel();
        let shared = Arc::clone(&contents);
        let thread = thread::spawn(move || {
            // SAFETY: La ventana se crea, se usa y se destruye en este hilo.
            unsafe {
                host(shared, changed, |window| {
                    sender.send(window).unwrap_or_default()
                })
            }
        });
        let window = created.recv().ok()?;
        Some(Self {
            contents,
            window,
            thread: Some(thread),
            promoted: promoted::read(),
        })
    }

    /// El usuario ha cambiado cuáles quiere siempre a la vista.
    pub fn reload_promoted(&mut self) {
        self.promoted = promoted::read();
    }

    /// Iconos que se pueden mostrar, en el orden en que aparecieron.
    pub fn icons(&self) -> Vec<TrayIcon> {
        let mut contents = lock(&self.contents);
        // Un programa que se cierra de golpe no retira su icono.
        contents.icons.retain(|icon| exists(icon.window));
        let visible = contents.icons.iter().filter(|icon| icon.is_visible());
        let icons: Vec<TrayIcon> = visible.cloned().collect();
        drop(contents);
        let promoted = |icon: &TrayIcon| {
            let guid = match icon.key {
                Key::Guid(guid) => Some(guid),
                Key::Window(..) => None,
            };
            let mut known = self.promoted.iter();
            known.any(|known| known.is(|| tasks::program(icon.window), icon.id, guid))
        };
        icons
            .into_iter()
            .map(|icon| TrayIcon {
                promoted: promoted(&icon),
                ..icon
            })
            .collect()
    }

    pub fn overlays(&self) -> HashMap<isize, Arc<Icon>> {
        let mut contents = lock(&self.contents);
        contents.overlays.retain(|&window, _| exists(window));
        contents.overlays.clone()
    }

    fn post(&self, message: u32) {
        let window = HWND(self.window as _);
        // SAFETY: Mensaje sin punteros; si la ventana no existe, falla.
        unsafe {
            let _ = PostMessageW(Some(window), message, WPARAM(0), LPARAM(0));
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.post(WM_STOP);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl TrayIcon {
    /// Los de volumen, red o batería de Windows sobran: la barra ya los tiene.
    /// El de extraer dispositivos, de la misma familia, sí es útil.
    fn is_visible(&self) -> bool {
        let system = matches!(
            self.key,
            Key::Guid([kind, 0xAE, 0x20, 0x78, ..]) if kind != 0x78
        );
        !self.hidden && !system && self.image.is_some() && self.callback != 0
    }

    /// Entrega la pulsación al programa como lo haría Explorer. `x` e `y`, en
    /// la pantalla, le dicen dónde abrir su menú.
    pub fn press(&self, press: Press, x: i32, y: i32) {
        let window = HWND(self.window as _);
        let modern = self.version >= 3;
        let messages: &[u32] = match press {
            Press::Left if modern => &[WM_LBUTTONDOWN, WM_LBUTTONUP, NIN_SELECT],
            Press::Left => &[WM_LBUTTONDOWN, WM_LBUTTONUP],
            Press::Double => &[WM_LBUTTONDBLCLK, WM_LBUTTONUP],
            Press::Middle => &[WM_MBUTTONDOWN, WM_MBUTTONUP],
            Press::Right if modern => &[WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU],
            Press::Right => &[WM_RBUTTONDOWN, WM_RBUTTONUP],
        };
        // SAFETY: Mensajes sin punteros.
        unsafe {
            let mut process = 0;
            GetWindowThreadProcessId(window, Some(&mut process));
            let _ = AllowSetForegroundWindow(process);
            for &message in messages {
                let (wparam, lparam) = if self.version >= 4 {
                    (pack(x, y), pack(message as i32, self.id as i32))
                } else {
                    (self.id as usize, message as usize)
                };
                let _ = PostMessageW(
                    Some(window),
                    self.callback,
                    WPARAM(wparam),
                    LPARAM(lparam as isize),
                );
            }
        }
    }
}

const fn pack(low: i32, high: i32) -> usize {
    ((low as u16 as u32) | ((high as u16 as u32) << 16)) as usize
}

/// Crea la ventana, la anuncia con `created` y atiende hasta que se cierra.
unsafe fn host(contents: Arc<Mutex<Contents>>, changed: Signal, created: impl FnOnce(isize)) {
    let Some(real) = taskbar::explorer_bar() else {
        return;
    };
    let mut host = Host {
        contents,
        changed,
        real,
    };
    // SAFETY: `host` vive más que la ventana, que se destruye antes de volver.
    unsafe {
        let Ok(window) = create(&raw mut host) else {
            return;
        };
        created(window.0 as isize);
        watch_explorer(real, window);
        let moves = watch_order(real);
        SetTimer(Some(window), ANNOUNCE, CALM_MS, None);
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            DispatchMessageW(&message);
        }
        let _ = UnhookWinEvent(moves);
    }
}

/// Las aplicaciones vuelven a añadir sus iconos al recibirlo.
fn announce() {
    // SAFETY: Mensaje sin punteros.
    unsafe {
        let message = RegisterWindowMessageW(w!("TaskbarCreated"));
        let mark = WPARAM(OWN_BROADCAST);
        let _ = PostMessageW(Some(HWND_BROADCAST), message, mark, LPARAM(0));
    }
}

/// Explorer sube a veces su barra, y entonces recibiría él los mensajes. Cuando
/// la toca, se vuelve a poner la nuestra por encima.
unsafe fn watch_order(real: HWND) -> HWINEVENTHOOK {
    let mut process = 0;
    // SAFETY: El gancho se atiende en este hilo, que lo retira al terminar.
    unsafe {
        let thread = GetWindowThreadProcessId(real, Some(&mut process));
        SetWinEventHook(
            EVENT_OBJECT_SHOW,
            EVENT_OBJECT_LOCATIONCHANGE,
            None,
            Some(real_changed),
            process,
            thread,
            WINEVENT_OUTOFCONTEXT,
        )
    }
}

unsafe extern "system" fn real_changed(
    _: HWINEVENTHOOK,
    _: u32,
    window: HWND,
    object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    // SAFETY: Consultas de solo lectura, y una ventana de este hilo.
    unsafe {
        let Ok(first) = FindWindowW(w!("Shell_TrayWnd"), None) else {
            return;
        };
        if object == OBJID_WINDOW.0 && first == window {
            let ours = OURS.get();
            if !ours.is_invalid() && first != ours {
                raise(ours);
                if STARTED.with(Instant::elapsed) < SETTLING {
                    SetTimer(Some(ours), ANNOUNCE, CALM_MS, None);
                }
            }
        }
    }
}

thread_local! {
    /// La ventana de este hilo, para `real_changed`.
    static OURS: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static STARTED: Instant = Instant::now();
}

unsafe fn create(host: *mut Host) -> Result<HWND> {
    let class = w!("Shell_TrayWnd");
    // SAFETY: Lo garantiza quien llama; los nombres son estáticos.
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        // Si ya estaba registrada, por un reinicio de Explorer, sirve igual.
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: class,
            ..Default::default()
        });
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TRANSPARENT,
            class,
            w!("Blazon"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )?;
        SetWindowLongPtrW(window, GWLP_USERDATA, host as isize);
        // También los programas con menos permisos tienen icono.
        for message in [WM_COPYDATA]
            .into_iter()
            .chain(WM_USER..LAST_TASKBAR_MESSAGE)
        {
            let _ = ChangeWindowMessageFilterEx(window, message, MSGFLT_ALLOW, None);
        }
        // Así encuentra ITaskbarList la ventana a la que hablar.
        SetPropW(
            window,
            w!("TaskbandHWND"),
            Some(windows::Win32::Foundation::HANDLE(window.0)),
        )?;
        OURS.set(window);
        // Empieza a contar.
        STARTED.with(|_| ());
        raise(window);
        Ok(window)
    }
}

/// Un Explorer que arranca y encuentra otra barra puede creer que ya hay un
/// escritorio. Por eso la nuestra se retira en cuanto el actual termina.
unsafe fn watch_explorer(real: HWND, window: HWND) {
    let mut process = 0;
    // SAFETY: El identificador se cierra en el hilo que espera.
    unsafe {
        GetWindowThreadProcessId(real, Some(&mut process));
        let Ok(explorer) = OpenProcess(PROCESS_SYNCHRONIZE, false, process) else {
            return;
        };
        let (explorer, window) = (explorer.0 as isize, window.0 as isize);
        thread::spawn(move || {
            let explorer = windows::Win32::Foundation::HANDLE(explorer as _);
            WaitForSingleObject(explorer, INFINITE);
            let _ = CloseHandle(explorer);
            let _ = PostMessageW(Some(HWND(window as _)), WM_STOP, WPARAM(0), LPARAM(0));
        });
    }
}

unsafe fn raise(window: HWND) {
    // SAFETY: Ventana de este hilo.
    unsafe {
        let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        let _ = SetWindowPos(window, Some(HWND_TOPMOST), 0, 0, 0, 0, keep);
    }
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: O es nulo, al crearse la ventana, o el `Host` de este hilo, que
    // vive más que ella y del que no se guardan referencias mutables.
    unsafe {
        let host = GetWindowLongPtrW(window, GWLP_USERDATA) as *const Host;
        let Some(host) = host.as_ref() else {
            return DefWindowProcW(window, message, wparam, lparam);
        };
        match message {
            WM_COPYDATA => {
                let added = copied(host, &*(lparam.0 as *const COPYDATASTRUCT));
                let answer = forward(host.real, message, wparam, lparam);
                // Explorer rechaza añadir un icono que ya tenía, pero aquí era
                // nuevo.
                if added { LRESULT(1) } else { answer }
            }
            WM_USER..LAST_TASKBAR_MESSAGE => {
                if message == WM_OVERLAY {
                    host.overlay(wparam.0 as isize, HICON(lparam.0 as _));
                }
                let band = HWND(GetPropW(host.real, w!("TaskbandHWND")).0);
                forward(band, message, wparam, lparam)
            }
            WM_COMMAND => forward(host.real, message, wparam, lparam),
            WM_TIMER => {
                let _ = KillTimer(Some(window), wparam.0);
                announce();
                LRESULT(0)
            }
            WM_STOP => {
                let _ = DestroyWindow(window);
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}

unsafe fn forward(to: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let mut answer = 0;
    // SAFETY: Los punteros siguen siendo válidos: quien envió espera.
    unsafe {
        SendMessageTimeoutW(
            to,
            message,
            wparam,
            lparam,
            SMTO_ABORTIFHUNG,
            FORWARD_TIMEOUT_MS,
            Some(&mut answer),
        );
    }
    LRESULT(answer as isize)
}

/// Devuelve si era un icono que se añade.
unsafe fn copied(host: &Host, data: &COPYDATASTRUCT) -> bool {
    if data.dwData != COPY_NOTIFY_ICON || data.lpData.is_null() {
        return false;
    }
    // SAFETY: Windows copia `cbData` bytes a este proceso durante el mensaje.
    let bytes =
        unsafe { std::slice::from_raw_parts(data.lpData.cast::<u8>(), data.cbData as usize) };
    let Some(request) = Request::parse(bytes) else {
        return false;
    };
    // El icono se copia ahora: después, el programa puede destruirlo.
    let image = request.icon.and_then(|icon| {
        // SAFETY: Los iconos se pueden leer desde cualquier proceso.
        unsafe { Icon::from_handle(HICON(icon as usize as *mut c_void)) }
    });
    let added = request.action == NIM_ADD.0;
    if lock(&host.contents).apply(request, image.map(Arc::new)) {
        host.changed.send();
    }
    added
}

impl Host {
    unsafe fn overlay(&self, window: isize, icon: HICON) {
        // SAFETY: Igual que en `copied`.
        let image = unsafe { Icon::from_handle(icon) };
        let mut contents = lock(&self.contents);
        match image {
            Some(image) => contents.overlays.insert(window, Arc::new(image)),
            None => contents.overlays.remove(&window),
        };
        drop(contents);
        self.changed.send();
    }
}

/// Un mensaje de `Shell_NotifyIcon`. Los campos opcionales no han cambiado.
#[derive(Debug)]
struct Request {
    action: u32,
    key: Key,
    window: isize,
    id: u32,
    callback: Option<u32>,
    icon: Option<u32>,
    tip: Option<String>,
    hidden: Option<bool>,
    version: u32,
}

impl Request {
    /// Una firma, la acción y un `NOTIFYICONDATAW` de 32 bits.
    fn parse(bytes: &[u8]) -> Option<Self> {
        const HIDDEN: u32 = 1;
        if bytes.len() < 960 {
            return None;
        }
        let number = |at: usize| {
            let part: [u8; 4] = bytes[at..at + 4].try_into().unwrap_or_default();
            u32::from_le_bytes(part)
        };
        let (window, id, flags) = (number(12) as i32 as isize, number(16), number(20));
        let has = |flag: u32| flags & flag != 0;
        let key = if has(0x20) {
            Key::Guid(bytes[944..960].try_into().ok()?)
        } else {
            Key::Window(window, id)
        };
        Some(Self {
            action: number(4),
            key,
            window,
            id,
            callback: has(0x1).then(|| number(24)),
            icon: has(0x2).then(|| number(28)),
            tip: has(0x4).then(|| {
                let units: Vec<u16> = bytes[32..288]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|unit| u16::from_le_bytes(*unit))
                    .take_while(|&unit| unit != 0)
                    .collect();
                String::from_utf16_lossy(&units)
            }),
            hidden: (has(0x8) && number(292) & HIDDEN != 0).then(|| number(288) & HIDDEN != 0),
            version: number(808),
        })
    }
}

impl Contents {
    /// Devuelve si ha cambiado algo.
    fn apply(&mut self, request: Request, image: Option<Arc<Icon>>) -> bool {
        let position = self.icons.iter().position(|icon| icon.key == request.key);
        if request.action == NIM_DELETE.0 {
            return position.map(|index| self.icons.remove(index)).is_some();
        }
        if request.action == NIM_SETVERSION.0 {
            if let Some(index) = position {
                self.icons[index].version = request.version;
            }
            return false;
        }
        if ![NIM_ADD.0, NIM_MODIFY.0].contains(&request.action) {
            return false;
        }
        let index = position.unwrap_or_else(|| {
            self.icons.push(TrayIcon {
                key: request.key,
                window: request.window,
                id: request.id,
                callback: 0,
                version: 0,
                hidden: false,
                tip: String::new(),
                image: None,
                promoted: false,
            });
            self.icons.len() - 1
        });
        let icon = &mut self.icons[index];
        let before = icon.clone();
        icon.window = request.window;
        icon.id = request.id;
        icon.callback = request.callback.unwrap_or(icon.callback);
        icon.hidden = request.hidden.unwrap_or(icon.hidden);
        if let Some(tip) = request.tip {
            icon.tip = tip;
        }
        if request.icon.is_some() {
            icon.image = image;
        }
        *icon != before
    }
}

fn lock(contents: &Mutex<Contents>) -> MutexGuard<'_, Contents> {
    contents.lock().unwrap_or_else(PoisonError::into_inner)
}

fn exists(window: isize) -> bool {
    // SAFETY: Consulta de solo lectura.
    unsafe { IsWindow(Some(HWND(window as _))).as_bool() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(action: u32, id: u32, flags: u32, tip: &str) -> Vec<u8> {
        let mut bytes = vec![0u8; 1484];
        let mut put = |at: usize, value: u32| {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        };
        put(4, action);
        put(12, 77);
        put(16, id);
        put(20, flags);
        put(24, 0x8001);
        put(808, 4);
        for (index, unit) in tip.encode_utf16().enumerate() {
            bytes[32 + index * 2..34 + index * 2].copy_from_slice(&unit.to_le_bytes());
        }
        bytes
    }

    fn apply(contents: &mut Contents, action: u32, id: u32, flags: u32, tip: &str) -> bool {
        let request = Request::parse(&message(action, id, flags, tip)).unwrap();
        contents.apply(request, None)
    }

    #[test]
    fn icons_are_added_changed_and_removed() {
        let mut contents = Contents::default();
        assert!(apply(&mut contents, NIM_ADD.0, 1, 0x5, "Año 🙂"));
        assert!(apply(&mut contents, NIM_ADD.0, 2, 0x5, "otro"));
        assert_eq!(contents.icons[0].tip, "Año 🙂");
        assert_eq!(contents.icons[0].callback, 0x8001);
        // Sin la marca de texto, se conserva el anterior.
        assert!(!apply(&mut contents, NIM_MODIFY.0, 1, 0x1, "no"));
        assert_eq!(contents.icons[0].tip, "Año 🙂");
        assert!(!apply(&mut contents, NIM_SETVERSION.0, 1, 0, ""));
        assert_eq!(contents.icons[0].version, 4);
        assert!(apply(&mut contents, NIM_DELETE.0, 1, 0, ""));
        assert!(!apply(&mut contents, NIM_DELETE.0, 1, 0, ""));
        assert_eq!(contents.icons.len(), 1);
    }

    #[test]
    fn short_messages_are_ignored() {
        assert!(Request::parse(&[0; 100]).is_none());
    }

    #[test]
    fn coordinates_keep_their_sign() {
        assert_eq!(pack(-1, 2), 0x0002_FFFF);
    }
}
