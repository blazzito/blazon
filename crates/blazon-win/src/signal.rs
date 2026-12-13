//! Avisos desde otros hilos hacia la ventana de control, y los vigilantes que
//! los envían. Cada vigilante duerme hasta que Windows lo despierta.

use std::{path::Path, thread};

use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WAIT_OBJECT_0, WPARAM},
        Storage::FileSystem::{
            FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
            FindFirstChangeNotificationW, FindNextChangeNotification,
        },
        System::{
            Registry::{
                HKEY, HKEY_CURRENT_USER, KEY_NOTIFY, REG_NOTIFY_CHANGE_LAST_SET,
                REG_NOTIFY_CHANGE_NAME, RegNotifyChangeKeyValue, RegOpenKeyExW,
            },
            Threading::{INFINITE, WaitForSingleObject},
        },
        UI::WindowsAndMessaging::PostMessageW,
    },
    core::{HSTRING, PCWSTR},
};

/// Envía `message` a una ventana; se puede usar desde cualquier hilo.
#[derive(Clone, Copy)]
pub struct Signal {
    window: isize,
    message: u32,
    code: usize,
}

impl Signal {
    /// `code` llega como `wParam` y distingue unos avisos de otros.
    pub fn new(window: HWND, message: u32, code: usize) -> Self {
        Self {
            window: window.0 as isize,
            message,
            code,
        }
    }

    pub fn send(self) {
        // SAFETY: Solo encola valores; si la ventana ya no existe, falla.
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.window as _)),
                self.message,
                WPARAM(self.code),
                LPARAM(0),
            );
        }
    }
}

/// Avisa cuando se escribe o renombra un archivo de `folder` o sus subcarpetas.
pub fn watch_folder(folder: &Path, signal: Signal) {
    on_folder_change(folder, move || {
        signal.send();
        true
    });
}

/// Llama a `changed` desde otro hilo con cada cambio, hasta que devuelva `false`.
pub(crate) fn on_folder_change(folder: &Path, changed: impl Fn() -> bool + Send + 'static) {
    let folder = HSTRING::from(folder.as_os_str());
    thread::spawn(move || {
        // SAFETY: El identificador vive lo que el hilo, es decir, el proceso.
        unsafe {
            let Ok(changes) = FindFirstChangeNotificationW(
                &folder,
                true,
                FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE,
            ) else {
                return;
            };
            while WaitForSingleObject(changes, INFINITE) == WAIT_OBJECT_0 {
                if !changed() || FindNextChangeNotification(changes).is_err() {
                    return;
                }
            }
        }
    });
}

/// Avisa cuando cambia una clave de `HKEY_CURRENT_USER` o sus valores.
pub(crate) fn watch_registry(path: PCWSTR, signal: Signal) {
    let mut key = HKEY::default();
    // SAFETY: `key` es local y, si se abre, pasa a ser del hilo vigilante.
    if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, path, None, KEY_NOTIFY, &mut key) }.is_err() {
        return;
    }
    let key = key.0 as isize;
    thread::spawn(move || {
        let filter = REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_CHANGE_NAME;
        // SAFETY: La clave sigue abierta lo que dure el proceso.
        while unsafe { RegNotifyChangeKeyValue(HKEY(key as _), true, filter, None, false) }.is_ok()
        {
            signal.send();
        }
    });
}
