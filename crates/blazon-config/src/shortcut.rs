//! Atajos escritos como `ctrl+alt+k`.

use serde::{Deserialize, Deserializer, de::Error};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    /// Código de tecla de Windows (`VK_*`).
    pub key: u16,
}

impl Shortcut {
    fn parse(text: &str) -> Result<Self, String> {
        let mut shortcut = Self {
            ctrl: false,
            alt: false,
            shift: false,
            win: false,
            key: 0,
        };
        for part in text.split('+') {
            let part = part.trim().to_lowercase();
            match part.as_str() {
                "ctrl" => shortcut.ctrl = true,
                "alt" => shortcut.alt = true,
                "shift" => shortcut.shift = true,
                "win" => shortcut.win = true,
                _ if shortcut.key != 0 => {
                    return Err(format!("{text:?} tiene más de una tecla"));
                }
                _ => {
                    shortcut.key = key_code(&part)
                        .ok_or_else(|| format!("{text:?}: no conozco la tecla {part:?}"))?;
                }
            }
        }
        let function = (0x70..=0x87).contains(&shortcut.key);
        if shortcut.key == 0 {
            return Err(format!("a {text:?} le falta una tecla"));
        }
        // Shift con una letra es escribir.
        if !(function || shortcut.ctrl || shortcut.alt || shortcut.win) {
            return Err(format!("a {text:?} le falta ctrl, alt o win"));
        }
        Ok(shortcut)
    }
}

fn key_code(name: &str) -> Option<u16> {
    let mut letters = name.chars();
    if let (Some(letter), None) = (letters.next(), letters.next())
        && letter.is_ascii_alphanumeric()
    {
        return Some(letter.to_ascii_uppercase() as u16);
    }
    if let Some(number) = name.strip_prefix('f').and_then(|n| n.parse::<u16>().ok()) {
        return (1..=24).contains(&number).then_some(0x6F + number);
    }
    Some(match name {
        "tab" => 0x09,
        "enter" => 0x0D,
        "space" => 0x20,
        "home" => 0x24,
        "insert" => 0x2D,
        _ => return None,
    })
}

/// El texto vacío lo desactiva.
pub fn optional<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Shortcut>, D::Error> {
    let text = String::deserialize(from)?;
    if text.trim().is_empty() {
        return Ok(None);
    }
    Shortcut::parse(&text).map(Some).map_err(D::Error::custom)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_shortcuts() {
        let shortcut = Shortcut::parse("Ctrl + Shift+k").unwrap();
        assert!(shortcut.ctrl && shortcut.shift && !shortcut.alt && !shortcut.win);
        assert_eq!(shortcut.key, 0x4B);
        assert_eq!(Shortcut::parse("f12").unwrap().key, 0x7B);
    }

    #[test]
    fn rejects_what_could_not_work() {
        for text in [
            "ctrl", "k", "shift+k", "ctrl+k+j", "ctrl+ñ", "ctrl+f30", "+",
        ] {
            assert!(Shortcut::parse(text).is_err(), "{text}");
        }
    }
}
