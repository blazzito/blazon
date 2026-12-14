//! Editor de notas, el mismo en los widgets y en el notch.

use blazon_core::input::TextInput;
use blazon_win::clipboard;
use windows::Win32::{
    Foundation::HWND,
    UI::{
        Input::KeyboardAndMouse::{
            VIRTUAL_KEY, VK_A, VK_BACK, VK_C, VK_DELETE, VK_DOWN, VK_END, VK_HOME, VK_LEFT,
            VK_RIGHT, VK_UP, VK_V, VK_X,
        },
        WindowsAndMessaging::{GetForegroundWindow, SetForegroundWindow},
    },
};

use crate::{
    events::Key,
    panel::content::Row,
    render::{Font, Gpu},
    window::Window,
};

/// Un texto pegado más largo se corta.
const MAX_NOTE: usize = 20_000;

/// Dónde se escribe, en píxeles físicos.
#[derive(Clone, Copy)]
pub struct Page {
    pub scale: f32,
    pub width: i32,
}

/// Una nota que se está escribiendo.
pub struct Memo {
    input: TextInput,
    window: HWND,
    /// La ventana que tenía el foco.
    previous: HWND,
}

impl Memo {
    /// Le da el teclado a `window`.
    pub fn open(text: &str, window: &Window) -> Self {
        // SAFETY: Consulta de solo lectura.
        let previous = unsafe { GetForegroundWindow() };
        window.focus();
        Self {
            input: TextInput::lines(text),
            window: window.hwnd(),
            previous,
        }
    }

    /// Lo deja en blanco, sin soltar el teclado.
    pub fn clear(&mut self) {
        self.input = TextInput::lines("");
    }

    pub fn now(&self) -> &str {
        self.input.text()
    }

    /// Lleva el cursor a ese punto del texto.
    pub fn place(&mut self, gpu: &Gpu, Page { scale, width }: Page, (x, y): (i32, i32)) {
        let at = (x as f32, y as f32);
        let index = gpu.index_at(self.now(), Font::Note, scale, width, at);
        self.input.place_caret(byte_at(self.input.text(), index));
    }

    /// Dónde empieza y acaba la línea del cursor.
    pub fn line(&self, gpu: &Gpu, Page { scale, width }: Page) -> (i32, i32) {
        let caret = utf16_length(self.input.before_caret());
        let (_, y, height) = gpu.caret_at(self.now(), Font::Note, scale, width, caret);
        (y as i32, (y + height).ceil() as i32)
    }

    /// Si aún tiene el foco, lo devuelve.
    pub fn close(self) {
        // SAFETY: Si la ventana anterior ya no existe, no hace nada.
        unsafe {
            if GetForegroundWindow() == self.window {
                let _ = SetForegroundWindow(self.previous);
            }
        }
    }

    pub fn text(&mut self, letter: char) {
        match letter {
            '\r' => self.input.insert("\n"),
            _ if letter.is_control() => {}
            _ => self.input.insert(letter.encode_utf8(&mut [0; 4])),
        }
    }

    pub fn key(&mut self, gpu: &Gpu, Page { scale, width }: Page, key: Key) {
        let (hwnd, input) = (self.window, &mut self.input);
        match VIRTUAL_KEY(key.code) {
            VK_LEFT => input.left(),
            VK_RIGHT => input.right(),
            VK_HOME if key.ctrl => input.home(),
            VK_END if key.ctrl => input.end(),
            VK_HOME => input.line_start(),
            VK_END => input.line_end(),
            VK_DELETE => input.delete(),
            VK_BACK if key.ctrl => input.backspace_word(),
            VK_BACK => input.backspace(),
            VK_A if key.ctrl => input.select_all(),
            code @ (VK_C | VK_X) if key.ctrl && input.is_selected() => {
                if clipboard::set(hwnd, input.text()).is_ok() && code == VK_X {
                    input.delete();
                }
            }
            VK_V if key.ctrl => {
                if let Some(text) = clipboard::get(hwnd) {
                    let start: String = text.chars().take(MAX_NOTE).collect();
                    input.insert(&start);
                }
            }
            code @ (VK_UP | VK_DOWN) => {
                let caret = utf16_length(input.before_caret());
                let (x, y, height) = gpu.caret_at(input.text(), Font::Note, scale, width, caret);
                let y = y + height * if code == VK_UP { -0.5 } else { 1.5 };
                let index = gpu.index_at(input.text(), Font::Note, scale, width, (x, y));
                input.place_caret(byte_at(input.text(), index));
            }
            _ => {}
        }
    }
}

/// Cómo se dibuja: lo que se escribe o, si no, `text`. Ocupa al menos `least`
/// píxeles lógicos de alto.
pub fn row(memo: Option<&Memo>, text: &str, gpu: &Gpu, page: Page, least: i32) -> Row {
    let text = memo.map_or(text, Memo::now);
    let height = gpu.paragraph_height(text, Font::Note, page.scale, page.width);
    Row::Memo {
        text: text.to_owned(),
        height: ((height / page.scale).ceil() as i32 + 8).max(least),
        caret: memo.map(|memo| utf16_length(memo.input.before_caret())),
        selected: memo.is_some_and(|memo| memo.input.is_selected()),
    }
}

/// DirectWrite cuenta en unidades UTF-16.
fn utf16_length(text: &str) -> u32 {
    text.encode_utf16().count() as u32
}

fn byte_at(text: &str, units: u32) -> usize {
    let mut seen = 0;
    for (byte, letter) in text.char_indices() {
        if seen >= units {
            return byte;
        }
        seen += letter.len_utf16() as u32;
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_match_between_encodings() {
        let text = "añ🙂o";
        for (byte, _) in text.char_indices().chain([(text.len(), ' ')]) {
            assert_eq!(byte_at(text, utf16_length(&text[..byte])), byte);
        }
        // En mitad de un emoji se va al siguiente carácter.
        assert_eq!(byte_at(text, 3), text.len() - 1);
        assert_eq!(byte_at(text, 99), text.len());
    }
}
