//! Campo de texto, de una línea o de varias.

#[derive(Clone, Debug, Default)]
pub struct TextInput {
    text: String,
    /// Posición del cursor en bytes, siempre entre dos caracteres.
    caret: usize,
    selected: bool,
    multiline: bool,
}

impl TextInput {
    /// De varias líneas, con el cursor al final.
    pub fn lines(text: &str) -> Self {
        let mut input = Self {
            multiline: true,
            ..Self::default()
        };
        input.insert(text);
        input
    }

    /// `byte` debe estar entre dos caracteres.
    pub fn place_caret(&mut self, byte: usize) {
        self.selected = false;
        self.caret = byte.min(self.text.len());
    }

    pub fn line_start(&mut self) {
        self.selected = false;
        self.caret = self.before_caret().rfind('\n').map_or(0, |end| end + 1);
    }

    pub fn line_end(&mut self) {
        self.selected = false;
        let rest = &self.text[self.caret..];
        self.caret += rest.find('\n').unwrap_or(rest.len());
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn before_caret(&self) -> &str {
        &self.text[..self.caret]
    }

    /// Si está seleccionado entero; no hay selecciones parciales.
    pub const fn is_selected(&self) -> bool {
        self.selected
    }

    /// Los controles se quedan fuera, y los saltos si es de una línea.
    pub fn insert(&mut self, text: &str) {
        self.drop_selected();
        let clean: String = text
            .chars()
            .filter(|&c| !c.is_control() || (c == '\n' && self.multiline))
            .collect();
        self.text.insert_str(self.caret, &clean);
        self.caret += clean.len();
    }

    pub fn select_all(&mut self) {
        self.selected = !self.text.is_empty();
        self.caret = self.text.len();
    }

    pub fn backspace(&mut self) {
        if !self.drop_selected()
            && let Some(last) = self.before_caret().chars().next_back()
        {
            self.caret -= last.len_utf8();
            self.text.remove(self.caret);
        }
    }

    pub fn backspace_word(&mut self) {
        if !self.drop_selected() {
            let words = self.before_caret().trim_end();
            let start = words.rfind(char::is_whitespace).map_or(0, |space| {
                space + words[space..].chars().next().map_or(0, char::len_utf8)
            });
            self.text.replace_range(start..self.caret, "");
            self.caret = start;
        }
    }

    pub fn delete(&mut self) {
        if !self.drop_selected() && self.caret < self.text.len() {
            self.text.remove(self.caret);
        }
    }

    pub fn left(&mut self) {
        if self.selected {
            self.home();
        } else if let Some(letter) = self.before_caret().chars().next_back() {
            self.caret -= letter.len_utf8();
        }
    }

    pub fn right(&mut self) {
        self.selected = false;
        if let Some(letter) = self.text[self.caret..].chars().next() {
            self.caret += letter.len_utf8();
        }
    }

    pub const fn home(&mut self) {
        self.selected = false;
        self.caret = 0;
    }

    pub const fn end(&mut self) {
        self.selected = false;
        self.caret = self.text.len();
    }

    /// Borra lo seleccionado. Devuelve si lo había.
    fn drop_selected(&mut self) -> bool {
        let selected = self.selected;
        if selected {
            *self = Self {
                multiline: self.multiline,
                ..Self::default()
            };
        }
        selected
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(text: &str) -> TextInput {
        let mut input = TextInput::default();
        input.insert(text);
        input
    }

    #[test]
    fn edits_around_the_caret() {
        let mut input = typed("añ🙂o");
        input.left();
        input.backspace();
        assert_eq!((input.text(), input.before_caret()), ("año", "añ"));
        input.backspace();
        input.delete();
        input.delete();
        input.insert("b\r\n");
        assert_eq!(input.text(), "ab");
        input.home();
        input.backspace();
        input.left();
        input.insert("_");
        assert_eq!(input.text(), "_ab");
    }

    #[test]
    fn several_lines_keep_their_breaks() {
        let mut input = TextInput::lines("uno\r\ndos\ntres");
        assert_eq!(input.text(), "uno\ndos\ntres");
        input.line_start();
        assert_eq!(input.before_caret(), "uno\ndos\n");
        input.left();
        input.line_start();
        input.line_end();
        assert_eq!(input.before_caret(), "uno\ndos");
        input.select_all();
        input.insert("a\nb");
        assert_eq!(input.text(), "a\nb");
    }

    #[test]
    fn deletes_whole_words() {
        let mut input = typed("uno dos  ");
        input.backspace_word();
        assert_eq!(input.text(), "uno ");
        input.backspace_word();
        input.backspace_word();
        assert_eq!(input.text(), "");
    }

    #[test]
    fn typing_replaces_the_selection() {
        let mut input = typed("viejo");
        input.select_all();
        input.insert("x");
        assert_eq!((input.text(), input.is_selected()), ("x", false));
        input.select_all();
        input.backspace();
        assert_eq!(input.text(), "");
        input.select_all();
        assert!(!input.is_selected());
    }
}
