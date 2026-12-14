//! Grupos de iconos del escritorio: `groups.toml`, que escribe Blazon al
//! moverlos.

use std::{fs, io, path::Path};

use blazon_core::groups::Class;
use serde::{Deserialize, Serialize};

use crate::write_whole;

const FILE: &str = "groups.toml";

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Groups {
    /// Sustituyen a los iconos de Windows.
    pub enabled: bool,
    /// Los automáticos que ha quitado el usuario: no vuelven solos.
    #[serde(with = "names", skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<Class>,
    #[serde(rename = "group", skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<Group>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Group {
    /// Lo que reúne por sí solo. Sin ella, lo que se ponga a mano.
    #[serde(with = "name", default, skip_serializing_if = "Option::is_none")]
    pub class: Option<Class>,
    pub name: String,
    /// Desde 1, como en las barras.
    pub monitor: usize,
    /// Desde la esquina del monitor, en píxeles lógicos.
    pub x: i32,
    pub y: i32,
    pub width: i32,
    /// Desplegado.
    pub height: i32,
    #[serde(default)]
    pub collapsed: bool,
    /// Lo que se ha puesto a mano.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(remote = "Class", rename_all = "lowercase")]
enum ClassName {
    Apps,
    Games,
    Folders,
    Documents,
    Other,
}

#[derive(Deserialize, Serialize)]
struct Named(#[serde(with = "ClassName")] Class);

mod name {
    use super::{Class, Deserialize, Named, Serialize};

    #[expect(clippy::ref_option, reason = "lo pide serde")]
    pub fn serialize<S: serde::Serializer>(
        class: &Option<Class>,
        to: S,
    ) -> Result<S::Ok, S::Error> {
        class.map(Named).serialize(to)
    }

    pub fn deserialize<'a, D: serde::Deserializer<'a>>(from: D) -> Result<Option<Class>, D::Error> {
        Ok(Option::<Named>::deserialize(from)?.map(|named| named.0))
    }
}

mod names {
    use super::{Class, Deserialize, Named, Serialize};

    pub fn serialize<S: serde::Serializer>(classes: &[Class], to: S) -> Result<S::Ok, S::Error> {
        let named: Vec<Named> = classes.iter().copied().map(Named).collect();
        named.serialize(to)
    }

    pub fn deserialize<'a, D: serde::Deserializer<'a>>(from: D) -> Result<Vec<Class>, D::Error> {
        let named = Vec::<Named>::deserialize(from)?;
        Ok(named.into_iter().map(|named| named.0).collect())
    }
}

/// Sin archivo, están desactivados.
pub fn load_groups(folder: &Path) -> Result<Groups, String> {
    match fs::read_to_string(folder.join(FILE)) {
        Ok(text) => toml::from_str(&text).map_err(|error| format!("{FILE}: {}", error.message())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Groups::default()),
        Err(error) => Err(format!("{FILE}: {error}")),
    }
}

pub fn save_groups(folder: &Path, groups: &Groups) -> io::Result<()> {
    let text = toml::to_string_pretty(groups).map_err(io::Error::other)?;
    fs::create_dir_all(folder)?;
    write_whole(&folder.join(FILE), &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_survive_a_round_trip() {
        let folder = std::env::temp_dir().join(format!("blazon-groups-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        assert_eq!(load_groups(&folder), Ok(Groups::default()));
        let groups = Groups {
            enabled: true,
            removed: vec![Class::Documents],
            groups: vec![Group {
                class: Some(Class::Games),
                name: "Juegos \"de\" 🙂".into(),
                monitor: 2,
                x: 40,
                y: 8,
                width: 320,
                height: 200,
                collapsed: true,
                items: vec!["user:a.lnk".into()],
            }],
        };
        save_groups(&folder, &groups).unwrap();
        assert_eq!(load_groups(&folder), Ok(groups.clone()));
        let mut by_hand = groups;
        by_hand.groups[0].class = None;
        save_groups(&folder, &by_hand).unwrap();
        assert_eq!(load_groups(&folder), Ok(by_hand));
        fs::write(folder.join(FILE), "enabled = 3").unwrap();
        assert!(load_groups(&folder).is_err());
        fs::remove_dir_all(&folder).unwrap();
    }
}
