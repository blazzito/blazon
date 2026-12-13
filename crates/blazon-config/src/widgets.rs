//! Widgets del escritorio: `widgets.toml`, que escribe Blazon al colocarlos.

use std::{fs, io, path::Path};

use serde::{Deserialize, Serialize};

use crate::write_whole;

const FILE: &str = "widgets.toml";

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum WidgetKind {
    Clock,
    Media,
    Note,
    Calendar,
    System,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Widget {
    pub kind: WidgetKind,
    /// Desde 1, como en las barras.
    pub monitor: usize,
    /// Desde la esquina del monitor, en píxeles lógicos.
    pub x: i32,
    pub y: i32,
    #[serde(default = "one")]
    pub zoom: f32,
    /// Solo en las notas.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
}

const fn one() -> f32 {
    1.0
}

#[derive(Default, Deserialize, Serialize)]
struct Widgets {
    #[serde(default, rename = "widget")]
    widgets: Vec<Widget>,
}

/// Sin archivo no hay ninguno. Con un error no se debe guardar encima: se
/// perderían las notas.
pub fn load_widgets(folder: &Path) -> Result<Vec<Widget>, String> {
    match fs::read_to_string(folder.join(FILE)) {
        Ok(text) => toml::from_str::<Widgets>(&text)
            .map(|mut file| {
                for widget in &mut file.widgets {
                    widget.zoom = clamp_zoom(widget.zoom);
                }
                file.widgets
            })
            .map_err(|error| format!("{FILE}: {}", error.message())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(format!("{FILE}: {error}")),
    }
}

pub fn save_widgets(folder: &Path, widgets: &[Widget]) -> io::Result<()> {
    let text = toml::to_string_pretty(&Widgets {
        widgets: widgets.to_vec(),
    })
    .map_err(io::Error::other)?;
    fs::create_dir_all(folder)?;
    write_whole(&folder.join(FILE), &text)
}

pub fn clamp_zoom(zoom: f32) -> f32 {
    if zoom.is_finite() {
        zoom.clamp(0.7, 2.5)
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_survive_a_round_trip() {
        let folder = std::env::temp_dir().join(format!("blazon-widgets-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        assert_eq!(load_widgets(&folder), Ok(Vec::new()));
        let widgets = vec![Widget {
            kind: WidgetKind::Note,
            monitor: 2,
            x: 40,
            y: -8,
            zoom: 1.5,
            text: "uno \"dos\"\n\n\\tres ñ 🙂\n".into(),
        }];
        save_widgets(&folder, &widgets).unwrap();
        assert_eq!(load_widgets(&folder), Ok(widgets));
        fs::write(folder.join(FILE), "[[widget]]\nkind = \"otro\"").unwrap();
        assert!(load_widgets(&folder).is_err());
        fs::remove_dir_all(&folder).unwrap();
    }
}
