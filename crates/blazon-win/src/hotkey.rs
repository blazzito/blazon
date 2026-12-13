//! Atajos globales de teclado.

use std::{
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
    sync::mpsc::channel,
    thread::{self, JoinHandle},
};

use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::Threading::GetCurrentThreadId,
        UI::{
            Input::KeyboardAndMouse::{
                HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN,
                RegisterHotKey, UnregisterHotKey, VIRTUAL_KEY, VK_LWIN, VK_RWIN,
            },
            WindowsAndMessaging::{
                CallNextHookEx, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, MSG, PostThreadMessageW,
                SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_KEYDOWN, WM_QUIT,
                WM_SYSKEYDOWN,
            },
        },
    },
    core::Result,
};

use crate::keys;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
}

/// Se libera al soltarlo. Llega como `WM_HOTKEY` a la ventana dada.
pub struct Hotkey {
    window: HWND,
    id: i32,
}

impl Hotkey {
    /// Falla si otro programa ya usa el atajo. `key` es un código `VK_*`.
    pub fn new(window: HWND, id: i32, modifiers: Modifiers, key: u16) -> Result<Self> {
        Self::register(window, id, modifiers, key, MOD_NOREPEAT)
    }

    /// Como [`Hotkey::new`], pero se repite mientras se mantiene pulsada.
    pub fn repeating(window: HWND, id: i32, key: u16) -> Result<Self> {
        let none = Modifiers::default();
        Self::register(window, id, none, key, HOT_KEY_MODIFIERS(0))
    }

    fn register(
        window: HWND,
        id: i32,
        modifiers: Modifiers,
        key: u16,
        base: HOT_KEY_MODIFIERS,
    ) -> Result<Self> {
        let flags = [
            (modifiers.ctrl, MOD_CONTROL),
            (modifiers.alt, MOD_ALT),
            (modifiers.shift, MOD_SHIFT),
            (modifiers.win, MOD_WIN),
        ]
        .into_iter()
        .filter(|(used, _)| *used)
        .fold(base, |all, (_, flag)| HOT_KEY_MODIFIERS(all.0 | flag.0));
        // SAFETY: Ventana de este hilo.
        unsafe { RegisterHotKey(Some(window), id, flags, u32::from(key))? };
        Ok(Self { window, id })
    }
}

impl Drop for Hotkey {
    fn drop(&mut self) {
        // SAFETY: Lo registró `new`.
        unsafe {
            let _ = UnregisterHotKey(Some(self.window), self.id);
        }
    }
}

/// Tecla sin asignar, para mandarse un aviso a sí mismo.
const VK_UNASSIGNED: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);

static WIN_DOWN: AtomicU32 = AtomicU32::new(0);
static ALONE: AtomicBool = AtomicBool::new(false);

/// Convierte la tecla Windows pulsada sola en un atajo propio.
///
/// Windows no tiene otra forma de hacerlo que mirar todas las teclas. Aquí solo
/// se mira si es la de Windows; no se guarda ni se bloquea ninguna otra.
pub struct WindowsKey {
    thread: Option<JoinHandle<()>>,
    id: u32,
    _hotkey: Hotkey,
}

impl WindowsKey {
    pub fn new(window: HWND, id: i32) -> Result<Self> {
        // Al soltar Windows se pulsa esta combinación: el atajo da permiso para
        // pasar a primer plano, y la tecla extra evita que se abra Inicio.
        let win = Modifiers {
            win: true,
            ..Modifiers::default()
        };
        let hotkey = Hotkey::new(window, id, win, VK_UNASSIGNED.0)?;
        let (started, ready) = channel();
        // En su propio hilo: Windows espera a este código con cada tecla.
        let thread = thread::spawn(move || {
            // SAFETY: El gancho vive lo que el bucle de mensajes de este hilo.
            unsafe {
                let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_pressed), None, 0);
                let ok = hook.as_ref().map(|_| GetCurrentThreadId());
                let _ = started.send(ok.map_err(Clone::clone));
                let Ok(hook) = hook else { return };
                let mut message = MSG::default();
                while GetMessageW(&mut message, None, 0, 0).0 > 0 {}
                let _ = UnhookWindowsHookEx(hook);
            }
        });
        let id = ready.recv().unwrap_or_else(|_| Ok(0))?;
        Ok(Self {
            thread: Some(thread),
            id,
            _hotkey: hotkey,
        })
    }
}

impl Drop for WindowsKey {
    fn drop(&mut self) {
        // SAFETY: Termina el bucle del hilo propio, que quita el gancho.
        let sent = unsafe { PostThreadMessageW(self.id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let (Ok(()), Some(thread)) = (sent, self.thread.take()) {
            let _ = thread.join();
        }
    }
}

unsafe extern "system" fn key_pressed(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: Con HC_ACTION, Windows entrega esta estructura.
        let key = unsafe { *(lparam.0 as *const KBDLLHOOKSTRUCT) };
        if key.dwExtraInfo != keys::OWN_INPUT {
            let down = matches!(wparam.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            let is_win = [VK_LWIN, VK_RWIN].contains(&VIRTUAL_KEY(key.vkCode as u16));
            if down {
                let repeats = is_win && WIN_DOWN.swap(key.vkCode, Ordering::Relaxed) == key.vkCode;
                if !repeats {
                    ALONE.store(is_win, Ordering::Relaxed);
                }
            } else if is_win {
                WIN_DOWN.store(0, Ordering::Relaxed);
                if ALONE.swap(false, Ordering::Relaxed) {
                    // La tecla real se sustituye por: extra, y soltar Windows.
                    keys::finish_windows_key(VIRTUAL_KEY(key.vkCode as u16), VK_UNASSIGNED);
                    return LRESULT(1);
                }
            }
        }
    }
    // SAFETY: Se reenvía sin cambios.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}
