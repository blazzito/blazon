//! El notch: `notch.toml`, que escribe Blazon al usarlo.

use std::{collections::BTreeMap, fs, io, path::Path};

use serde::{Deserialize, Serialize};

use crate::write_whole;

const FILE: &str = "notch.toml";

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Notch {
    pub enabled: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// Rutas de la repisa, de la más antigua a la más nueva. Los archivos
    /// siguen en su sitio.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// Modelo para las preguntas rápidas: "haiku", "sonnet", "opus" o su nombre
    /// completo.
    pub claude_model: String,
    /// Avisos ya vistos, por identidad de aplicación.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub seen: BTreeMap<String, Seen>,
}

/// Hasta dónde se han visto los avisos de una aplicación.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Seen {
    /// Cuándo llegó la última notificación vista, con el reloj de Windows.
    pub until: i64,
    /// El número que tenía su icono.
    pub badge: u32,
}

impl Default for Notch {
    fn default() -> Self {
        Self {
            enabled: true,
            note: String::new(),
            files: Vec::new(),
            claude_model: "haiku".into(),
            seen: BTreeMap::new(),
        }
    }
}

pub fn load_notch(folder: &Path) -> Result<Notch, String> {
    match fs::read_to_string(folder.join(FILE)) {
        Ok(text) => toml::from_str(&text).map_err(|error| format!("{FILE}: {}", error.message())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Notch::default()),
        Err(error) => Err(format!("{FILE}: {error}")),
    }
}

pub fn save_notch(folder: &Path, notch: &Notch) -> io::Result<()> {
    let text = toml::to_string_pretty(notch).map_err(io::Error::other)?;
    fs::create_dir_all(folder)?;
    write_whole(&folder.join(FILE), &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_note_and_the_files() {
        let notch = Notch {
            enabled: false,
            note: "leche\npan".into(),
            files: vec![r"D:\Cosas\informe final.pdf".into()],
            claude_model: "sonnet".into(),
            seen: [("chat!App".to_owned(), Seen { until: 5, badge: 2 })].into(),
        };
        let text = toml::to_string_pretty(&notch).unwrap();
        assert_eq!(toml::from_str::<Notch>(&text).unwrap(), notch);
        assert!(toml::from_str::<Notch>("").unwrap().enabled);
    }
}
