//! Borde, barra de título y esquinas de las ventanas de otros programas.
//!
//! Se le piden al compositor de Windows, sin entrar en el programa. Quien
//! dibuja su propia barra de título solo nota el borde y las esquinas.

use std::{collections::HashMap, fs, mem::size_of, path::PathBuf};

use blazon_core::color::Rgb;
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM},
        Graphics::Dwm::{
            DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR,
            DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DEFAULT, DWMWCP_DONOTROUND, DWMWINDOWATTRIBUTE,
            DwmSetWindowAttribute,
        },
        UI::WindowsAndMessaging::{EnumWindows, IsWindow},
    },
    core::BOOL,
};

use crate::tasks::Window;

/// El color que habría puesto Windows.
const DEFAULT_COLOR: u32 = 0xFFFF_FFFF;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// De la ventana activa y de las demás.
    pub border: (Rgb, Rgb),
    /// Fondo y texto de la barra de título, si también se cambia.
    pub title: Option<(Rgb, Rgb)>,
    /// Sin redondear.
    pub square: bool,
}

/// Lo que se le ha pedido a cada ventana.
#[derive(Clone, Copy, PartialEq)]
struct Request {
    border: u32,
    title: u32,
    text: u32,
    corners: i32,
}

const ORIGINAL: Request = Request {
    border: DEFAULT_COLOR,
    title: DEFAULT_COLOR,
    text: DEFAULT_COLOR,
    corners: DWMWCP_DEFAULT.0,
};

/// Al soltarlo, todas vuelven a como estaban.
#[derive(Default)]
pub struct Frames(HashMap<isize, Request>);

impl Frames {
    /// Repinta solo lo que cambia. Con `None` se devuelve lo original.
    pub fn update(&mut self, windows: &[Window], look: Option<Look>) {
        let Some(look) = look else {
            self.restore();
            return;
        };
        // SAFETY: Consulta de solo lectura.
        self.0
            .retain(|&hwnd, _| unsafe { IsWindow(Some(HWND(hwnd as _))) }.as_bool());
        for window in windows.iter().filter(|window| !window.fullscreen) {
            let (active, resting) = look.border;
            let request = Request {
                border: color(if window.active { active } else { resting }),
                title: look.title.map_or(DEFAULT_COLOR, |(back, _)| color(back)),
                text: look.title.map_or(DEFAULT_COLOR, |(_, text)| color(text)),
                corners: if look.square {
                    DWMWCP_DONOTROUND.0
                } else {
                    DWMWCP_DEFAULT.0
                },
            };
            let key = window.hwnd.0 as isize;
            let before = self.0.insert(key, request).unwrap_or(ORIGINAL);
            if before != request {
                mark();
                apply(window.hwnd, before, request);
            }
        }
    }

    fn restore(&mut self) {
        if self.0.is_empty() {
            return;
        }
        for (hwnd, request) in self.0.drain() {
            apply(HWND(hwnd as _), request, ORIGINAL);
        }
        let _ = fs::remove_file(marker());
    }
}

impl Drop for Frames {
    fn drop(&mut self) {
        self.restore();
    }
}

/// Tras una muerte repentina no se sabe cuáles eran: se devuelven todas.
pub fn restore_all() {
    unsafe extern "system" fn reset(hwnd: HWND, _: LPARAM) -> BOOL {
        for attribute in [DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR] {
            set(hwnd, attribute, DEFAULT_COLOR);
        }
        set(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            DWMWCP_DEFAULT.0 as u32,
        );
        true.into()
    }
    if marker().exists() {
        // SAFETY: La función solo usa la ventana que recibe.
        unsafe {
            let _ = EnumWindows(Some(reset), LPARAM(0));
        }
        let _ = fs::remove_file(marker());
    }
}

/// Deja constancia de que hay ventanas cambiadas.
fn mark() {
    let file = marker();
    if !file.exists() {
        let _ = fs::create_dir_all(crate::data_folder());
        let _ = fs::write(file, "");
    }
}

fn marker() -> PathBuf {
    crate::data_folder().join("frames-changed")
}

fn apply(hwnd: HWND, before: Request, after: Request) {
    for (attribute, old, new) in [
        (DWMWA_BORDER_COLOR, before.border, after.border),
        (DWMWA_CAPTION_COLOR, before.title, after.title),
        (DWMWA_TEXT_COLOR, before.text, after.text),
        (
            DWMWA_WINDOW_CORNER_PREFERENCE,
            before.corners as u32,
            after.corners as u32,
        ),
    ] {
        if old != new {
            set(hwnd, attribute, new);
        }
    }
}

/// Si la ventana no lo permite o ya no existe, no pasa nada.
fn set(hwnd: HWND, attribute: DWMWINDOWATTRIBUTE, value: u32) {
    // SAFETY: El valor es local y tiene el tamaño que se dice.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            attribute,
            (&raw const value).cast(),
            size_of::<u32>() as u32,
        );
    }
}

/// Windows ordena los canales al revés.
fn color(Rgb { r, g, b }: Rgb) -> u32 {
    let byte = |channel: f32| (channel.clamp(0.0, 1.0) * 255.0).round() as u32;
    byte(b) << 16 | byte(g) << 8 | byte(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_are_written_blue_first() {
        assert_eq!(color(Rgb::from_bytes(0x12, 0x34, 0x56)), 0x56_34_12);
    }
}
