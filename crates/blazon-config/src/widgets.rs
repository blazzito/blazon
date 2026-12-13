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

/// Las formas de dibujar un widget, que se recorren de una en una.
pub trait Design: Copy + PartialEq + Sized + 'static {
    const ALL: &'static [Self];

    /// La que está `steps` más allá, dando la vuelta.
    fn after(self, steps: usize) -> Self {
        let at = Self::ALL.iter().position(|other| *other == self);
        Self::ALL[(at.unwrap_or(0) + steps) % Self::ALL.len()]
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ClockDesign {
    /// Números grandes.
    Digits,
    /// Un anillo que se llena con los minutos.
    Ring,
    /// Sobre un sol a rayas.
    Sun,
    /// De agujas.
    Hands,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MediaDesign {
    Row,
    /// La carátula grande, con los botones debajo.
    Cover,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SystemDesign {
    Bars,
    Arcs,
    /// Anillos uno dentro de otro.
    Rings,
}

impl Design for ClockDesign {
    const ALL: &'static [Self] = &[Self::Digits, Self::Ring, Self::Sun, Self::Hands];
}

impl Design for MediaDesign {
    const ALL: &'static [Self] = &[Self::Row, Self::Cover];
}

impl Design for SystemDesign {
    const ALL: &'static [Self] = &[Self::Bars, Self::Arcs, Self::Rings];
}

impl WidgetKind {
    /// Cuántas formas de dibujarse tiene.
    pub const fn designs(self) -> usize {
        match self {
            Self::Clock => ClockDesign::ALL.len(),
            Self::Media => MediaDesign::ALL.len(),
            Self::System => SystemDesign::ALL.len(),
            Self::Note | Self::Calendar => 1,
        }
    }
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
    /// Cuántos diseños se aleja del que elige el tema.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub design: usize,
    /// Solo en las notas.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
}

const fn one() -> f32 {
    1.0
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "lo pide serde")]
const fn is_zero(steps: &usize) -> bool {
    *steps == 0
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
            design: 0,
            text: "uno \"dos\"\n\n\\tres ñ 🙂\n".into(),
        }];
        save_widgets(&folder, &widgets).unwrap();
        assert_eq!(load_widgets(&folder), Ok(widgets));
        fs::write(folder.join(FILE), "[[widget]]\nkind = \"otro\"").unwrap();
        assert!(load_widgets(&folder).is_err());
        fs::remove_dir_all(&folder).unwrap();
    }
}
