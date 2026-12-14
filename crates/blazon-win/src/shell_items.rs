//! Lo que hay en el escritorio: archivos del usuario y los públicos, y los
//! elementos de Windows como la Papelera. Se lo pregunta a Explorer, que sabe
//! cuáles ha decidido enseñar el usuario.
//!
//! Abrir algo y los menús cargan extensiones de otros programas, que pueden
//! tardar: todo va en un hilo aparte, que duerme hasta que cambia algo.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    fs,
    path::Path,
    sync::mpsc::{Receiver, Sender, channel},
    thread,
};

use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        System::{
            Com::{CLSCTX_LOCAL_SERVER, CoCreateInstance, CoTaskMemFree, IServiceProvider},
            LibraryLoader::GetModuleHandleW,
            Ole::{OleInitialize, OleUninitialize},
            SystemServices::{SFGAO_FLAGS, SFGAO_FOLDER, SFGAO_STREAM},
            Variant::VARIANT,
        },
        UI::{
            Shell::{
                CMF_DEFAULTONLY, CMF_EXTENDEDVERBS, CMF_NORMAL, CMIC_MASK_PTINVOKE,
                CMINVOKECOMMANDINFO, CMINVOKECOMMANDINFOEX, Common::ITEMIDLIST, FOLDERID_Desktop,
                FOLDERID_PublicDesktop, FOLDERID_RecycleBinFolder, IContextMenu, IContextMenu2,
                IContextMenu3, IFolderView, IShellBrowser, IShellFolder, IShellWindows,
                KF_FLAG_DEFAULT, SHCNE_ATTRIBUTES, SHCNE_CREATE, SHCNE_DELETE, SHCNE_ID,
                SHCNE_MKDIR, SHCNE_RENAMEFOLDER, SHCNE_RENAMEITEM, SHCNE_RMDIR, SHCNE_UPDATEDIR,
                SHCNE_UPDATEITEM, SHCNRF_InterruptLevel, SHCNRF_ShellLevel,
                SHChangeNotifyDeregister, SHChangeNotifyEntry, SHChangeNotifyRegister,
                SHGDN_FORPARSING, SHGDN_NORMAL, SHGDNF, SHGetDesktopFolder, SHGetKnownFolderIDList,
                SHGetKnownFolderPath, SID_STopLevelBrowser, SVGIO_ALLVIEW, SWC_DESKTOP,
                SWFO_NEEDDISPATCH, ShellWindows, StrRetToStrW,
            },
            WindowsAndMessaging::{
                CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
                DispatchMessageW, GetMenuDefaultItem, GetMessageW, HMENU, KillTimer, MSG,
                PostMessageW, PostQuitMessage, RegisterClassW, SW_SHOWNORMAL, SetForegroundWindow,
                SetTimer, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenuEx, WM_APP, WM_DRAWITEM,
                WM_INITMENUPOPUP, WM_MEASUREITEM, WM_MENUCHAR, WM_NULL, WM_TIMER, WNDCLASSW,
                WS_EX_TOOLWINDOW, WS_POPUP,
            },
        },
    },
    core::{GUID, Interface, PCSTR, PWSTR, Result, w},
};

use crate::{apps, signal::Signal};

/// Avisos de Windows: algo ha cambiado en el escritorio o en la Papelera.
const WM_DESKTOP: u32 = WM_APP + 1;
const WM_BIN: u32 = WM_APP + 2;
const WM_STOP: u32 = WM_APP + 3;

/// Cómo empiezan las claves de los archivos del usuario.
const OWN: &str = "user:";

/// Los cambios llegan en ráfagas, y Explorer tarda un poco en enseñarlos.
const SETTLE_MS: u32 = 300;
/// Explorer aún está arrancando.
const RETRY_MS: u32 = 1000;
const RETRIES: u32 = 20;

/// Como `SEE_MASK_UNICODE`: valen los campos en Unicode.
const CMIC_MASK_UNICODE: u32 = 0x4000;

/// Los menús de Windows piden sus órdenes a partir de aquí.
const FIRST: u32 = 1;
const LAST: u32 = 0x7FFF;

/// Un icono del escritorio.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// Lo que entiende el shell para abrirlo: una ruta o `::{…}`.
    pub path: String,
    /// Para recordarlo: sigue valiendo si la carpeta cambia de sitio.
    pub key: String,
    /// Como lo enseña Windows.
    pub name: String,
    pub folder: bool,
    /// A dónde lleva, si es un acceso directo.
    pub target: Option<String>,
}

/// Lo que hay, y si puede haber cambiado el icono de la Papelera.
pub struct Contents {
    pub items: Vec<Item>,
    pub bin: bool,
}

enum Request {
    Refresh,
    Open(Vec<String>),
    Menu {
        paths: Vec<String>,
        at: (i32, i32),
        extended: bool,
    },
}

/// Sigue lo que hay en el escritorio hasta que se suelta.
pub struct Shelf {
    requests: Sender<Request>,
    contents: Receiver<Contents>,
    window: isize,
}

impl Shelf {
    /// `changed` avisa de que hay algo en [`Shelf::receive`].
    pub fn follow(changed: Signal) -> Option<Self> {
        let (requests, pending) = channel();
        let (found, contents) = channel();
        let (created, window) = channel();
        thread::spawn(move || {
            // SAFETY: COM se inicia y se cierra en este hilo.
            unsafe {
                let started = OleInitialize(None).is_ok();
                if let Ok(window) = create() {
                    let _ = created.send(window.0 as isize);
                    Host {
                        window,
                        pending,
                        found,
                        changed,
                        known: Vec::new(),
                        roots: roots(),
                        tries: 0,
                    }
                    .run();
                    let _ = DestroyWindow(window);
                }
                if started {
                    OleUninitialize();
                }
            }
        });
        let window = window.recv().ok()?;
        Some(Self {
            requests,
            contents,
            window,
        })
    }

    /// Lo último que se ha encontrado, si hay algo nuevo.
    pub fn receive(&self) -> Option<Contents> {
        self.contents.try_iter().reduce(|old, new| Contents {
            bin: old.bin || new.bin,
            ..new
        })
    }

    pub fn refresh(&self) {
        self.ask(Request::Refresh);
    }

    /// Como con doble clic.
    pub fn open(&self, paths: Vec<String>) {
        self.ask(Request::Open(paths));
    }

    /// El menú de Windows para esos elementos, en un punto de la pantalla.
    /// `extended` enseña también lo que sale con Mayús.
    pub fn menu(&self, paths: Vec<String>, at: (i32, i32), extended: bool) {
        self.ask(Request::Menu {
            paths,
            at,
            extended,
        });
    }

    fn ask(&self, request: Request) {
        if self.requests.send(request).is_ok() {
            self.post(WM_NULL);
        }
    }

    fn post(&self, message: u32) {
        // SAFETY: Solo encola un mensaje; si la ventana ya no existe, falla.
        unsafe {
            let window = HWND(self.window as _);
            let _ = PostMessageW(Some(window), message, WPARAM(0), LPARAM(0));
        }
    }
}

impl Drop for Shelf {
    fn drop(&mut self) {
        self.post(WM_STOP);
    }
}

thread_local! {
    /// El menú abierto, que dibuja parte de sus filas.
    static MENU: RefCell<Option<IContextMenu>> = const { RefCell::new(None) };
    /// Toca volver a mirar. Se apunta y lo hace el bucle del hilo, no el
    /// procedimiento de ventana, que también corre con un menú abierto.
    static DUE: Cell<bool> = const { Cell::new(true) };
    static BIN: Cell<bool> = const { Cell::new(false) };
}

/// Identificador de un elemento dentro de su carpeta.
struct Id(*mut ITEMIDLIST);

impl Drop for Id {
    fn drop(&mut self) {
        // SAFETY: Lo entregó el shell y nadie más lo libera.
        unsafe { CoTaskMemFree(Some(self.0.cast())) };
    }
}

struct Host {
    window: HWND,
    pending: Receiver<Request>,
    found: Sender<Contents>,
    changed: Signal,
    known: Vec<(Item, Id)>,
    /// Las dos carpetas que forman el escritorio, y cómo empiezan sus claves.
    roots: Vec<(String, &'static str)>,
    tries: u32,
}

impl Host {
    /// # Safety
    /// En el hilo de `window`, con COM iniciado.
    unsafe fn run(mut self) {
        // SAFETY: Lo garantiza quien llama; los registros se retiran al salir.
        unsafe {
            let desktop = watch(
                self.window,
                WM_DESKTOP,
                &[FOLDERID_Desktop, FOLDERID_PublicDesktop],
            );
            let bin = watch(self.window, WM_BIN, &[FOLDERID_RecycleBinFolder]);
            let mut message = MSG::default();
            loop {
                if DUE.take() {
                    self.look();
                }
                while let Ok(request) = self.pending.try_recv() {
                    self.serve(request);
                }
                if GetMessageW(&mut message, None, 0, 0).0 <= 0 {
                    break;
                }
                DispatchMessageW(&message);
            }
            for id in [desktop, bin] {
                let _ = SHChangeNotifyDeregister(id);
            }
        }
    }

    fn look(&mut self) {
        // Leer un acceso directo cuesta: los que ya se conocen no se repiten.
        let mut targets: HashMap<String, Option<String>> = self
            .known
            .drain(..)
            .map(|(item, _)| (item.path, item.target))
            .collect();
        let Ok(mut items) = shown() else {
            self.tries += 1;
            if self.tries <= RETRIES {
                wait(self.window, RETRY_MS);
            }
            return;
        };
        self.tries = 0;
        for (item, _) in &mut items {
            let old = targets.remove(&item.path);
            item.target = old.unwrap_or_else(|| target(&item.path));
            item.key = self.key(&item.path);
        }
        self.known = items;
        let contents = Contents {
            items: self.known.iter().map(|(item, _)| item.clone()).collect(),
            bin: BIN.take(),
        };
        if self.found.send(contents).is_ok() {
            self.changed.send();
        }
    }

    fn key(&self, path: &str) -> String {
        for (root, name) in &self.roots {
            if let Some(file) = path.strip_prefix(root.as_str()) {
                return format!("{name}{}", file.trim_start_matches('\\'));
            }
        }
        path.to_owned()
    }

    fn serve(&mut self, request: Request) {
        // Un fallo suele ser que ya no existe, y entonces llegará el aviso.
        let _ = match request {
            Request::Refresh => {
                self.tries = 0;
                self.look();
                Ok(())
            }
            // SAFETY: En el hilo de la ventana.
            Request::Open(paths) => unsafe { self.menu(&paths, None, false) },
            Request::Menu {
                paths,
                at,
                extended,
            } => {
                // SAFETY: En el hilo de la ventana.
                unsafe { self.menu(&paths, Some(at), extended) }
            }
        };
    }

    /// Enseña el menú en `at` y hace lo elegido. Sin sitio, hace lo que haría
    /// el doble clic.
    ///
    /// # Safety
    /// En el hilo de la ventana, con COM iniciado.
    unsafe fn menu(&self, paths: &[String], at: Option<(i32, i32)>, extended: bool) -> Result<()> {
        let ids: Vec<*const ITEMIDLIST> = self
            .known
            .iter()
            .filter(|(item, _)| paths.contains(&item.path))
            .map(|(_, id)| id.0.cast_const())
            .collect();
        if ids.is_empty() {
            return Ok(());
        }
        let flags = match at {
            None => CMF_DEFAULTONLY,
            Some(_) if extended => CMF_NORMAL | CMF_EXTENDEDVERBS,
            Some(_) => CMF_NORMAL,
        };
        // SAFETY: Los identificadores viven en `known`; el menú se destruye
        // aquí, y la orden apunta a variables locales.
        unsafe {
            let folder = SHGetDesktopFolder()?;
            let context: IContextMenu = folder.GetUIObjectOf(self.window, &ids, None)?;
            let popup = CreatePopupMenu()?;
            let filled = context.QueryContextMenu(popup, 0, FIRST, LAST, flags);
            let chosen = if filled.is_err() {
                0
            } else if let Some((x, y)) = at {
                self.track(&context, popup, x, y)
            } else {
                // Sin orden por defecto, `u32::MAX`.
                GetMenuDefaultItem(popup, 0, Default::default())
            };
            let result = if (FIRST..=LAST).contains(&chosen) {
                // Se puede pasar el número de orden en lugar de su nombre.
                let verb = (chosen - FIRST) as usize;
                let (x, y) = at.unwrap_or_default();
                let order = CMINVOKECOMMANDINFOEX {
                    cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32,
                    fMask: CMIC_MASK_UNICODE | if at.is_some() { CMIC_MASK_PTINVOKE } else { 0 },
                    hwnd: self.window,
                    lpVerb: PCSTR(verb as *const u8),
                    lpVerbW: windows::core::PCWSTR(verb as *const u16),
                    nShow: SW_SHOWNORMAL.0,
                    ptInvoke: POINT { x, y },
                    ..Default::default()
                };
                context.InvokeCommand((&raw const order).cast::<CMINVOKECOMMANDINFO>())
            } else {
                Ok(())
            };
            let _ = DestroyMenu(popup);
            result
        }
    }

    /// # Safety
    /// Igual que [`Host::menu`].
    unsafe fn track(&self, context: &IContextMenu, popup: HMENU, x: i32, y: i32) -> u32 {
        MENU.set(Some(context.clone()));
        // SAFETY: Lo garantiza quien llama.
        let chosen = unsafe {
            // Sin estar en primer plano, el menú no se cerraría al pulsar fuera.
            let _ = SetForegroundWindow(self.window);
            let flags = TPM_RETURNCMD | TPM_RIGHTBUTTON;
            TrackPopupMenuEx(popup, flags.0, x, y, self.window, None).0
        };
        MENU.set(None);
        chosen as u32
    }
}

/// Avisa a `window` de lo que cambie en esas carpetas.
///
/// # Safety
/// `window` debe ser de este hilo.
unsafe fn watch(window: HWND, message: u32, folders: &[GUID]) -> u32 {
    const EVENTS: [SHCNE_ID; 9] = [
        SHCNE_CREATE,
        SHCNE_DELETE,
        SHCNE_MKDIR,
        SHCNE_RMDIR,
        SHCNE_RENAMEITEM,
        SHCNE_RENAMEFOLDER,
        SHCNE_UPDATEITEM,
        SHCNE_UPDATEDIR,
        SHCNE_ATTRIBUTES,
    ];
    // SAFETY: Los identificadores solo se usan durante el registro.
    unsafe {
        let flag = KF_FLAG_DEFAULT.0 as u32;
        let ids: Vec<Id> = folders
            .iter()
            .filter_map(|folder| SHGetKnownFolderIDList(folder, flag, None).ok())
            .map(Id)
            .collect();
        let entries: Vec<SHChangeNotifyEntry> = ids
            .iter()
            .map(|id| SHChangeNotifyEntry {
                pidl: id.0,
                fRecursive: false.into(),
            })
            .collect();
        let events = EVENTS.iter().fold(0, |all, event| all | event.0);
        SHChangeNotifyRegister(
            window,
            SHCNRF_ShellLevel | SHCNRF_InterruptLevel,
            events as i32,
            message,
            entries.len() as i32,
            entries.as_ptr(),
        )
    }
}

fn roots() -> Vec<(String, &'static str)> {
    [(FOLDERID_Desktop, OWN), (FOLDERID_PublicDesktop, "public:")]
        .into_iter()
        .filter_map(|(folder, name)| {
            // SAFETY: La cadena se copia y se libera aquí.
            unsafe {
                let path = SHGetKnownFolderPath(&folder, KF_FLAG_DEFAULT, None).ok()?;
                let copy = path.to_string().ok();
                CoTaskMemFree(Some(path.0.cast()));
                Some((copy?, name))
            }
        })
        .collect()
}

/// La clave que tendrá un archivo al llegar al escritorio del usuario.
pub fn key_of(file: &str) -> String {
    format!("{OWN}{file}")
}

fn wait(window: HWND, milliseconds: u32) {
    // SAFETY: Ventana de este hilo. Repetirlo reinicia la espera.
    unsafe { SetTimer(Some(window), 1, milliseconds, None) };
}

/// # Safety
/// El hilo debe atender sus mensajes.
unsafe fn create() -> Result<HWND> {
    let class = w!("BlazonShelf");
    // SAFETY: Nombres estáticos. Si la clase ya existía, de otra vez, sirve.
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: class,
            ..Default::default()
        });
        // Nunca se enseña, pero es la dueña de los menús y de los avisos de
        // Windows, como el de eliminar.
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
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
        )
    }
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_DESKTOP => wait(window, SETTLE_MS),
        WM_BIN => {
            BIN.set(true);
            wait(window, SETTLE_MS);
        }
        WM_TIMER => {
            DUE.set(true);
            // SAFETY: Temporizador de esta ventana.
            unsafe {
                let _ = KillTimer(Some(window), wparam.0);
            }
        }
        // SAFETY: Termina el bucle de este hilo.
        WM_STOP => unsafe { PostQuitMessage(0) },
        WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR => {
            let menu = MENU.with_borrow(Clone::clone);
            // SAFETY: Se reenvía sin cambios al menú que lo ha pedido.
            return unsafe {
                menu.and_then(|menu| forward(&menu, message, wparam, lparam))
                    .unwrap_or_else(|| DefWindowProcW(window, message, wparam, lparam))
            };
        }
        // SAFETY: Se reenvía sin cambios.
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}

/// # Safety
/// El mensaje debe ser de los que reenvían los menús.
unsafe fn forward(
    menu: &IContextMenu,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    // SAFETY: Lo garantiza quien llama.
    unsafe {
        if let Ok(menu) = menu.cast::<IContextMenu3>() {
            let mut result = LRESULT(0);
            menu.HandleMenuMsg2(message, wparam, lparam, Some(&mut result))
                .ok()?;
            return Some(result);
        }
        let menu: IContextMenu2 = menu.cast().ok()?;
        menu.HandleMenuMsg(message, wparam, lparam).ok()?;
        Some(LRESULT(0))
    }
}

/// Lo que enseña Explorer en el escritorio.
fn shown() -> Result<Vec<(Item, Id)>> {
    // SAFETY: Objetos COM de Explorer; los identificadores pasan a ser nuestros.
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
        let mut hwnd = 0;
        let window = windows.FindWindowSW(
            &VARIANT::from(0),
            &VARIANT::default(),
            SWC_DESKTOP,
            &mut hwnd,
            SWFO_NEEDDISPATCH,
        )?;
        let browser: IShellBrowser = window
            .cast::<IServiceProvider>()?
            .QueryService(&SID_STopLevelBrowser)?;
        let view: IFolderView = browser.QueryActiveShellView()?.cast()?;
        let folder = SHGetDesktopFolder()?;
        let mut found = Vec::new();
        for index in 0..view.ItemCount(SVGIO_ALLVIEW)? {
            // Puede borrarse uno mientras se cuentan.
            let Ok(id) = view.Item(index).map(Id) else {
                continue;
            };
            if let Some(item) = read(&folder, id.0) {
                found.push((item, id));
            }
        }
        Ok(found)
    }
}

/// # Safety
/// `id` debe ser un elemento de `folder`.
unsafe fn read(folder: &IShellFolder, id: *const ITEMIDLIST) -> Option<Item> {
    // SAFETY: Lo garantiza quien llama.
    unsafe {
        let mut attributes = (SFGAO_FOLDER | SFGAO_STREAM).0;
        folder.GetAttributesOf(&[id], &mut attributes).ok()?;
        let has = |flag: SFGAO_FLAGS| attributes & flag.0 != 0;
        Some(Item {
            path: name(folder, id, SHGDN_FORPARSING)?,
            key: String::new(),
            name: name(folder, id, SHGDN_NORMAL)?,
            // Un `.zip` también dice ser carpeta, pero es un archivo.
            folder: has(SFGAO_FOLDER) && !has(SFGAO_STREAM),
            target: None,
        })
    }
}

/// # Safety
/// Igual que [`read`].
unsafe fn name(folder: &IShellFolder, id: *const ITEMIDLIST, kind: SHGDNF) -> Option<String> {
    // SAFETY: Lo garantiza quien llama; la cadena se copia y se libera.
    unsafe {
        let mut value = std::mem::zeroed();
        folder.GetDisplayNameOf(id, kind, &mut value).ok()?;
        let mut text = PWSTR::null();
        StrRetToStrW(&mut value, Some(id), &mut text).ok()?;
        let copy = text.to_string().ok();
        CoTaskMemFree(Some(text.0.cast()));
        copy
    }
}

/// A dónde lleva un acceso directo.
fn target(path: &str) -> Option<String> {
    let lower = path.to_lowercase();
    if lower.ends_with(".lnk") {
        return apps::link_target(Path::new(path));
    }
    if !lower.ends_with(".url") {
        return None;
    }
    // Es un `.ini`: puede estar en cualquier codificación, pero la dirección no
    // lleva nada raro.
    let text = fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&text);
    let address = text.lines().find_map(|line| line.strip_prefix("URL="))?;
    Some(address.trim().to_owned())
}
