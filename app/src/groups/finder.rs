//! El buscador de un grupo: lo que se escribe en su cabecera.

use anyhow::Result;
use blazon_core::{Rect, input::TextInput, search::Target};
use blazon_win::{clipboard, shell_items::Item};
use windows::Win32::{
    Foundation::HWND,
    UI::{
        Input::KeyboardAndMouse::{
            VIRTUAL_KEY, VK_A, VK_BACK, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT,
            VK_RETURN, VK_RIGHT, VK_UP, VK_V,
        },
        WindowsAndMessaging::{GetForegroundWindow, SetForegroundWindow},
    },
};

use crate::{
    events::Key,
    render::{Font, Gpu, Painter},
    surface::Skin,
};

/// Un texto pegado más largo se corta.
const MAX_PASTE: usize = 100;

pub struct Finder {
    /// Se escribe el nombre del grupo, no lo que se busca.
    naming: bool,
    input: TextInput,
    /// La ventana que tenía el foco.
    previous: HWND,
}

/// Lo que pide una tecla.
pub enum Wish {
    Nothing,
    /// Ha cambiado lo escrito.
    Search,
    /// Elegir otro de los encontrados.
    Step(isize),
    Open,
    Close,
}

impl Finder {
    /// Hay que crearlo antes de darle el foco a la ventana del grupo.
    pub fn new() -> Self {
        Self {
            naming: false,
            input: TextInput::default(),
            // SAFETY: Consulta de solo lectura.
            previous: unsafe { GetForegroundWindow() },
        }
    }

    /// Igual que [`Finder::new`], para cambiar el nombre `name`.
    pub fn rename(name: &str) -> Self {
        let mut finder = Self::new();
        finder.naming = true;
        finder.input.insert(name);
        finder.input.select_all();
        finder
    }

    pub const fn is_naming(&self) -> bool {
        self.naming
    }

    /// El nombre escrito, si vale como tal.
    pub fn name(&self) -> Option<String> {
        let name = self.input.text().trim();
        (self.naming && !name.is_empty()).then(|| name.to_owned())
    }

    /// Los que se parecen a lo escrito, los mejores primero. Sin nada escrito,
    /// todos.
    pub fn filter(&self, items: &[Item]) -> Vec<Item> {
        let query = self.input.text().trim();
        if self.naming || query.is_empty() {
            return items.to_vec();
        }
        let mut found: Vec<(i32, &Item)> = items
            .iter()
            .filter_map(|item| Some((Target::new(&item.name).score(query)?, item)))
            .collect();
        // Conserva el orden alfabético entre los que se parecen lo mismo.
        found.sort_by_key(|(score, _)| -score);
        found.into_iter().map(|(_, item)| item.clone()).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.naming || self.input.text().trim().is_empty()
    }

    pub fn text(&mut self, letter: char) -> Wish {
        if letter.is_control() {
            return Wish::Nothing;
        }
        self.input.insert(letter.encode_utf8(&mut [0; 4]));
        Wish::Search
    }

    pub fn key(&mut self, hwnd: HWND, key: Key) -> Wish {
        let before = self.input.text().len();
        match VIRTUAL_KEY(key.code) {
            VK_ESCAPE => return Wish::Close,
            VK_RETURN => return Wish::Open,
            VK_DOWN => return Wish::Step(1),
            VK_UP => return Wish::Step(-1),
            VK_LEFT => self.input.left(),
            VK_RIGHT => self.input.right(),
            VK_HOME => self.input.home(),
            VK_END => self.input.end(),
            VK_DELETE => self.input.delete(),
            VK_BACK if key.ctrl => self.input.backspace_word(),
            VK_BACK => self.input.backspace(),
            VK_A if key.ctrl => self.input.select_all(),
            VK_V if key.ctrl => {
                if let Some(text) = clipboard::get(hwnd) {
                    let start: String = text.trim().chars().take(MAX_PASTE).collect();
                    self.input.insert(&start);
                    return Wish::Search;
                }
            }
            _ => {}
        }
        if self.input.text().len() == before {
            Wish::Nothing
        } else {
            Wish::Search
        }
    }

    /// Devuelve el foco, si aún lo tiene `hwnd`.
    pub fn leave(self, hwnd: HWND) {
        // SAFETY: Si la ventana anterior ya no existe, no hace nada.
        unsafe {
            if GetForegroundWindow() == hwnd {
                let _ = SetForegroundWindow(self.previous);
            }
        }
    }

    pub fn draw(
        &self,
        gpu: &Gpu,
        painter: &Painter,
        Skin { palette, .. }: Skin,
        scale: f32,
        area: Rect,
    ) -> Result<()> {
        let width = |text: &str| gpu.measure(text, Font::Row, scale).0.ceil() as i32;
        let caret = width(self.input.before_caret());
        let thick = painter.px(2);
        // Un texto más largo que el campo se desplaza hasta que se ve el cursor.
        let left = area.left - (caret + thick - area.width()).max(0);
        painter.clipped(area, || {
            if self.input.text().is_empty() {
                let hint = Rect {
                    left: area.left + painter.px(5),
                    ..area
                };
                let what = if self.naming {
                    "Nombre"
                } else {
                    "Buscar aquí"
                };
                painter.label(what, Font::Row, hint, palette.text, 0.5)?;
            }
            let line = area.inset_vertical(painter.px(9));
            if self.input.is_selected() {
                let mark = Rect {
                    left,
                    right: left + caret,
                    ..line
                };
                painter.fill(mark, painter.px(3) as f32, palette.accent, 0.4)?;
            }
            let text = Rect {
                left,
                right: left + width(self.input.text()) + painter.px(40),
                ..area
            };
            painter.label(self.input.text(), Font::Row, text, palette.text, 1.0)?;
            let line = Rect {
                left: left + caret,
                right: left + caret + thick,
                ..line
            };
            painter.fill(line, 0.0, palette.accent, 1.0)
        })
    }
}
