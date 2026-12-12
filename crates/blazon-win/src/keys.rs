//! Combinaciones de teclas para funciones de Windows sin API pública.

use std::mem::size_of;

use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_A, VK_B, VK_LEFT, VK_LWIN, VK_N, VK_RETURN,
    VK_RIGHT, VK_RWIN,
};

/// Marca las pulsaciones de Blazon, para no confundirlas con las del usuario.
pub(crate) const OWN_INPUT: usize = 0x424C_5A4E;

/// Pulsa las teclas en orden y las suelta en orden inverso.
pub fn chord(keys: &[VIRTUAL_KEY]) {
    let down = keys.iter().map(|&key| input(key, KEYBD_EVENT_FLAGS(0)));
    let up = keys.iter().rev().map(|&key| input(key, KEYEVENTF_KEYUP));
    send(&down.chain(up).collect::<Vec<INPUT>>());
}

/// Pulsa `extra` con la tecla Windows aún apretada, y después la suelta.
pub(crate) fn finish_windows_key(win: VIRTUAL_KEY, extra: VIRTUAL_KEY) {
    send(&[
        input(extra, KEYBD_EVENT_FLAGS(0)),
        input(extra, KEYEVENTF_KEYUP),
        input(win, KEYEVENTF_KEYUP),
    ]);
}

fn send(inputs: &[INPUT]) {
    // SAFETY: El tamaño declarado es el de la estructura.
    unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
}

pub fn start_menu() {
    chord(&[VK_LWIN]);
}

pub fn quick_settings() {
    chord(&[VK_LWIN, VK_A]);
}

pub fn notifications() {
    chord(&[VK_LWIN, VK_N]);
}

/// Win+B lleva el foco a la bandeja, e Intro abre los iconos ocultos.
pub fn hidden_icons() {
    chord(&[VK_LWIN, VK_B]);
    chord(&[VK_RETURN]);
}

fn input(key: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    let extended = if [VK_LEFT, VK_RIGHT, VK_LWIN, VK_RWIN].contains(&key) {
        KEYEVENTF_EXTENDEDKEY
    } else {
        KEYBD_EVENT_FLAGS(0)
    };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                dwFlags: flags | extended,
                dwExtraInfo: OWN_INPUT,
                ..Default::default()
            },
        },
    }
}
