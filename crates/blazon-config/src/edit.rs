//! Cambios que hace la propia aplicación en los archivos de configuración,
//! sin tocar lo demás que haya escrito el usuario.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use blazon_core::color::Rgb;
use serde::Deserialize;
use toml::{Table, Value};

use crate::{CONFIG_FILE, Config, LAYOUTS, THEMES, merge, parse, write_whole};

/// Dónde se guarda un cambio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// En el tema que esté puesto: cada uno recuerda los suyos.
    Theme,
    /// En `config.toml`, para todos los temas.
    Own,
}

/// Un valor nuevo para una clave.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub scope: Scope,
    /// Vacía si la clave va antes de las secciones.
    pub section: &'static str,
    pub key: &'static str,
    /// `None` la quita: vuelve a valer lo que diga el archivo de debajo.
    pub value: Option<Value>,
}

impl Change {
    pub fn theme(section: &'static str, key: &'static str, value: impl Into<Value>) -> Self {
        Self {
            scope: Scope::Theme,
            section,
            key,
            value: Some(value.into()),
        }
    }

    pub fn own(section: &'static str, key: &'static str, value: impl Into<Value>) -> Self {
        Self {
            scope: Scope::Own,
            ..Self::theme(section, key, value)
        }
    }

    /// Deja el valor automático.
    pub const fn unset(section: &'static str, key: &'static str) -> Self {
        Self {
            scope: Scope::Theme,
            section,
            key,
            value: None,
        }
    }

    fn apply(&self, table: &mut Table) {
        let section = if self.section.is_empty() {
            table
        } else {
            let part = table
                .entry(self.section)
                .or_insert_with(|| Table::new().into());
            match part {
                Value::Table(part) => part,
                _ => return,
            }
        };
        match &self.value {
            Some(value) => section.insert(self.key.into(), value.clone()),
            None => section.remove(self.key),
        };
    }
}

/// Número con los decimales justos para un archivo que se lee.
pub fn rounded(value: f32) -> Value {
    Value::Float((f64::from(value) * 100.0).round() / 100.0)
}

/// De dónde viene un tema.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Origin {
    #[default]
    Included,
    /// Incluido, con cambios del usuario.
    Changed,
    Own,
}

pub fn theme_origin(folder: &Path, name: &str) -> Origin {
    match (
        THEMES.included_text(name).is_some(),
        theme_file(folder, name).exists(),
    ) {
        (true, false) => Origin::Included,
        (true, true) => Origin::Changed,
        (false, _) => Origin::Own,
    }
}

fn theme_file(folder: &Path, name: &str) -> PathBuf {
    folder.join(THEMES.folder).join(format!("{name}.toml"))
}

impl Config {
    /// Como quedaría [`Config::load`] con un cambio, sin escribir nada.
    pub fn preview(folder: &Path, change: &Change) -> Result<Self, String> {
        let text = fs::read_to_string(folder.join(CONFIG_FILE)).map_err(|e| e.to_string())?;
        let (_, mut own) = parse(&text)?;
        if change.scope == Scope::Own {
            change.apply(&mut own);
        }
        let read = |table: Table| {
            Self::deserialize(Value::Table(table)).map_err(|error| error.message().to_owned())
        };
        let names = read(own.clone())?;
        let mut table = LAYOUTS.table(folder, &names.layout)?;
        merge(&mut table, THEMES.table(folder, &names.theme)?);
        merge(&mut table, own);
        if change.scope == Scope::Theme {
            change.apply(&mut table);
        }
        read(table)
    }
}

/// Guarda un cambio. Si es del tema, `theme` pasa a ser un archivo del usuario.
pub fn change(folder: &Path, theme: &str, change: &Change) -> Result<(), String> {
    let own_file = folder.join(CONFIG_FILE);
    let own = fs::read_to_string(&own_file).map_err(|error| error.to_string())?;
    let value = change.value.as_ref();
    if change.scope == Scope::Own {
        let text = with_key(&own, change.section, change.key, value);
        parse(&text)?;
        return write_whole(&own_file, &text).map_err(|error| error.to_string());
    }
    let text = THEMES
        .text(folder, theme)
        .ok_or_else(|| format!("no existe el tema {theme:?}"))?;
    let text = with_key(&text, change.section, change.key, value);
    parse(&text)?;
    write_theme(folder, theme, &text)?;
    // Lo que hubiera en el archivo general taparía el cambio.
    let without = with_key(&own, change.section, change.key, None);
    if without != own && parse(&without).is_ok() {
        write_whole(&own_file, &without).map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn write_theme(folder: &Path, name: &str, text: &str) -> Result<(), String> {
    let file = theme_file(folder, name);
    fs::create_dir_all(folder.join(THEMES.folder))
        .and_then(|()| write_whole(&file, text))
        .map_err(|error| error.to_string())
}

/// Lo que un tema puede decidir. Pueden ser de otra persona: nada que abra
/// programas, escuche el teclado o lea otros archivos.
const LOOK: [(&str, &[&str]); 5] = [
    ("about", &["author", "description"]),
    (
        "colors",
        &[
            "source",
            "mode",
            "tint",
            "variety",
            "background",
            "text",
            "accent",
            "second",
        ],
    ),
    (
        "style",
        &[
            "font",
            "display",
            "display_weight",
            "display_italic",
            "bar_opacity",
            "border",
            "glow",
            "shadow",
            "scanlines",
            "brackets",
            "segments",
            "tinted",
        ],
    ),
    ("launcher", &["radius", "opacity", "blur"]),
    (
        "widgets",
        &[
            "frame", "radius", "opacity", "blur", "tilt", "clock", "media", "system",
        ],
    ),
];

/// Deja solo lo que un tema puede decidir. Devuelve si ya era así.
pub(crate) fn keep_look(table: &mut Table) -> bool {
    let mut clean = true;
    table.retain(|name, part| {
        let known = LOOK.iter().find(|(section, _)| *section == name);
        let (Some((_, keys)), Value::Table(part)) = (known, part) else {
            clean = false;
            return false;
        };
        part.retain(|key, value| {
            // Abrir una imagen de red daría a su dueño datos de la sesión.
            let path = key == "source"
                && value.as_str().is_none_or(|source| {
                    !matches!(source, "wallpaper" | "windows") && Rgb::from_hex(source).is_none()
                });
            let keep = keys.contains(&key) && !path;
            clean &= keep;
            keep
        });
        true
    });
    clean
}

/// Un tema son unas pocas líneas.
const MAX_THEME: u64 = 64 * 1024;

/// Por qué no se puede usar un archivo como tema.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportError {
    NotATheme,
    Failed,
}

/// Copia el archivo de otra persona entre los temas del usuario, solo con su
/// aspecto. Devuelve el nombre que ha quedado.
pub fn import_theme(folder: &Path, file: &Path) -> Result<String, ImportError> {
    let size = fs::metadata(file).map_err(|_| ImportError::Failed)?.len();
    if size > MAX_THEME {
        return Err(ImportError::NotATheme);
    }
    let text = fs::read_to_string(file).map_err(|_| ImportError::NotATheme)?;
    let (_, mut table) = parse(&text).map_err(|_| ImportError::NotATheme)?;
    let clean = keep_look(&mut table);
    let looks = |section: &str| table.get(section).and_then(Value::as_table);
    if !["colors", "style", "widgets"]
        .iter()
        .any(|section| looks(section).is_some_and(|part| !part.is_empty()))
    {
        return Err(ImportError::NotATheme);
    }
    let text = if clean { text } else { table.to_string() };
    let stem = file.file_stem().and_then(|stem| stem.to_str());
    let base: String = stem
        .unwrap_or_default()
        .to_lowercase()
        .chars()
        .map(|letter| if is_plain(letter) { letter } else { ' ' })
        .take(30)
        .collect();
    let base = match base.trim() {
        "" => "tema",
        base => base,
    };
    let name = (1..100)
        .map(|number| match number {
            1 => base.to_owned(),
            _ => format!("{base} {number}"),
        })
        .find(|name| THEMES.text(folder, name).is_none())
        .ok_or(ImportError::Failed)?;
    write_theme(folder, &name, &text).map_err(|_| ImportError::Failed)?;
    Ok(name)
}

/// Escribe un tema, con sus cambios, donde diga el usuario. Solo su aspecto: es
/// para compartirlo, y lo demás podría llevar rutas o comandos propios.
pub fn export_theme(folder: &Path, name: &str, file: &Path) -> io::Result<()> {
    let text = THEMES
        .text(folder, name)
        .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
    let (_, mut table) = parse(&text)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))?;
    let clean = keep_look(&mut table);
    fs::write(file, if clean { text } else { table.to_string() })
}

fn is_plain(letter: char) -> bool {
    letter.is_alphanumeric() || matches!(letter, ' ' | '-' | '_')
}

/// Por qué no vale un nombre para un tema nuevo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameError {
    Invalid,
    Taken,
    Failed,
}

/// Copia `from`, con sus cambios, a un tema nuevo. Devuelve su nombre.
pub fn save_theme_as(folder: &Path, from: &str, name: &str) -> Result<String, NameError> {
    let name = name.trim().to_lowercase();
    if name.is_empty() || name.chars().count() > 40 || !name.chars().all(is_plain) {
        return Err(NameError::Invalid);
    }
    if THEMES.text(folder, &name).is_some() {
        return Err(NameError::Taken);
    }
    let text = THEMES.text(folder, from).ok_or(NameError::Failed)?;
    write_theme(folder, &name, &text).map_err(|_| NameError::Failed)?;
    Ok(name)
}

/// Borra los cambios de un tema incluido, o un tema propio.
pub fn remove_theme(folder: &Path, name: &str) -> io::Result<()> {
    fs::remove_file(theme_file(folder, name))
}

/// Cambia, añade o quita una clave de una sección, o de antes de ellas.
pub(crate) fn with_key(text: &str, section: &str, key: &str, value: Option<&Value>) -> String {
    let line = value.map(|value| format!("{key} = {value}"));
    let header = |line: &str| {
        let line = line.split('#').next().unwrap_or_default().trim();
        line.starts_with('[').then(|| {
            line.strip_prefix('[')
                .and_then(|line| line.strip_suffix(']'))
                .unwrap_or_default()
                .trim()
                .to_owned()
        })
    };
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    // La sección va desde su cabecera hasta la siguiente.
    let start = if section.is_empty() {
        Some(0)
    } else {
        let found = lines
            .iter()
            .position(|line| header(line).as_deref() == Some(section));
        found.map(|index| index + 1)
    };
    let Some(start) = start else {
        if let Some(line) = line {
            if lines.last().is_some_and(|last| !last.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.push(format!("[{section}]"));
            lines.push(line);
        }
        return lines.join("\n") + "\n";
    };
    let end = lines[start..]
        .iter()
        .position(|line| header(line).is_some())
        .map_or(lines.len(), |length| start + length);
    let found = lines[start..end].iter().position(|line| {
        line.split_once('=')
            .is_some_and(|(known, _)| known.trim() == key)
    });
    match (found, line) {
        (Some(at), Some(line)) => lines[start + at] = line,
        (Some(at), None) => {
            lines.remove(start + at);
        }
        (None, Some(line)) => lines.insert(start, line),
        (None, None) => {}
    }
    lines.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Folder;

    #[test]
    fn only_the_wanted_key_changes() {
        let text = "a = 1\n# [uno]\n[uno] # nota\na = 2\n\n[dos]\na = 3\n";
        let set = |section, value: Option<i64>| {
            with_key(text, section, "a", value.map(Value::from).as_ref())
        };
        assert_eq!(set("uno", Some(9)), text.replace("a = 2", "a = 9"));
        assert_eq!(set("", Some(9)), text.replace("a = 1", "a = 9"));
        assert_eq!(set("dos", None), text.replace("a = 3\n", ""));
        assert_eq!(set("tres", Some(9)), format!("{text}\n[tres]\na = 9\n"));
        assert_eq!(set("tres", None), text);
    }

    #[test]
    fn a_theme_remembers_its_changes() {
        let folder = Folder::new(
            "edit",
            "theme = \"vice\"\n[colors]\ntint = 0.1\naccent = \"#111111\"",
        );
        let accent = || {
            let colors = Config::load(&folder.0).unwrap().colors;
            (colors.accent.unwrap().0.to_hex(), colors.tint)
        };
        let set = Change::theme("colors", "accent", "#00ff00");
        let preview = Config::preview(&folder.0, &set).unwrap();
        assert_eq!(preview.colors.accent.unwrap().0.to_hex(), "#00ff00");
        assert_eq!(accent().0, "#111111");

        change(&folder.0, "vice", &set).unwrap();
        // Gana el cambio, y lo demás del archivo general sigue.
        assert_eq!(accent(), ("#00ff00".into(), 0.1));
        assert_eq!(theme_origin(&folder.0, "vice"), Origin::Changed);

        let name = save_theme_as(&folder.0, "vice", " Mi Vice ").unwrap();
        assert_eq!(theme_origin(&folder.0, &name), Origin::Own);
        assert_eq!(
            save_theme_as(&folder.0, "vice", "mi vice"),
            Err(NameError::Taken)
        );
        assert_eq!(
            save_theme_as(&folder.0, "vice", r"..\x"),
            Err(NameError::Invalid)
        );
        remove_theme(&folder.0, "vice").unwrap();
        assert_eq!(accent().0, "#ff5fa8");
    }

    #[test]
    fn shared_themes_bring_only_their_look() {
        let folder = Folder::new("import", "");
        let file = folder.0.join("Vice.toml");
        fs::write(
            &file,
            "windows = \"none\"\n[about]\nauthor = \"Ana\"\n[colors]\naccent = \"#00ff00\"\n\
             source = '\\\\servidor\\a.jpg'\n[launcher]\nradius = 3\nwindows_key = true\n\
             [launcher.commands]\nCalculadora = \"mal.exe\"",
        )
        .unwrap();
        // El nombre ya lo usa uno incluido.
        let name = import_theme(&folder.0, &file).unwrap();
        assert_eq!(name, "vice 2");
        let shared = Config::preview(&folder.0, &Change::own("", "theme", name.as_str())).unwrap();
        assert_eq!(shared.about.author, "Ana");
        assert_eq!(shared.launcher.radius, 3);
        assert!(shared.colors.accent.is_some());
        assert!(shared.launcher.commands.is_empty() && !shared.launcher.windows_key);
        let text = fs::read_to_string(theme_file(&folder.0, &name)).unwrap();
        assert!(
            !text.contains("mal.exe") && !text.contains("servidor"),
            "{text}"
        );

        // Ida y vuelta, con los comentarios.
        let out = folder.0.join("fuera.toml");
        export_theme(&folder.0, "elegante", &out).unwrap();
        let name = import_theme(&folder.0, &out).unwrap();
        assert_eq!(
            THEMES.text(&folder.0, &name),
            THEMES.text(&folder.0, "elegante")
        );
        for wrong in ["hola", "", "[clock]\ntime = \"HH\""] {
            fs::write(&file, wrong).unwrap();
            assert_eq!(import_theme(&folder.0, &file), Err(ImportError::NotATheme));
        }
    }

    #[test]
    fn a_wrong_value_is_not_written() {
        let folder = Folder::new("wrong", "");
        let wrong = Change::theme("style", "glow", 7.0);
        assert!(change(&folder.0, "vice", &wrong).is_err());
        assert_eq!(theme_origin(&folder.0, "vice"), Origin::Included);
    }
}
