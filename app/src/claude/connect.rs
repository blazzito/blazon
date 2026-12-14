//! Apunta a Blazon en `~/.claude/settings.json`, o lo borra de ahí. Solo se
//! hace cuando el usuario lo pide, y lo demás del archivo no se toca.

use std::{env, fs, path::PathBuf};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use super::hook::FLAG;

/// Lo que se espera la respuesta a un permiso, en segundos.
const PATIENCE: u32 = 600;

fn file() -> Result<PathBuf> {
    let home = env::var_os("USERPROFILE").context("sin carpeta de usuario")?;
    Ok(PathBuf::from(home).join(r".claude\settings.json"))
}

pub fn is_connected() -> bool {
    let text = file().ok().and_then(|file| fs::read_to_string(file).ok());
    let settings = text.and_then(|text| serde_json::from_str(&text).ok());
    settings.is_some_and(|settings: Value| {
        let groups = settings["hooks"]["PermissionRequest"].as_array();
        groups.into_iter().flatten().any(is_ours)
    })
}

/// Antes de cambiarlo, deja una copia al lado.
pub fn set(connected: bool) -> Result<()> {
    let file = file()?;
    let text = match fs::read_to_string(&file) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if !file.parent().is_some_and(|folder| folder.exists()) {
                bail!("Claude Code no está instalado");
            }
            "{}".to_owned()
        }
        Err(error) => return Err(error).context("no se pudo leer la configuración de Claude Code"),
    };
    let mut settings: Value =
        serde_json::from_str(&text).context("la configuración de Claude Code tiene un error")?;
    let program = env::current_exe()?.display().to_string();
    change(&mut settings, connected.then_some(program.as_str()))?;
    let new = serde_json::to_string_pretty(&settings)?;
    fs::write(file.with_file_name("settings.antes-de-blazon.json"), text)?;
    // De una vez: Claude Code puede leerlo en cualquier momento.
    let half = file.with_file_name("settings.json.blazon");
    fs::write(&half, new)?;
    fs::rename(half, file)?;
    Ok(())
}

/// Quita lo que hubiera de Blazon y, si se da un programa, lo apunta.
fn change(settings: &mut Value, program: Option<&str>) -> Result<()> {
    let settings = settings.as_object_mut().context("no es un objeto")?;
    let hooks = settings.entry("hooks").or_insert_with(|| json!({}));
    let hooks = hooks.as_object_mut().context("hooks no es un objeto")?;
    for event in ["PermissionRequest", "Stop"] {
        let groups = hooks.entry(event).or_insert_with(|| json!([]));
        let groups = groups.as_array_mut().context("hooks no es una lista")?;
        groups.retain(|group| !is_ours(group));
        if let Some(program) = program {
            let mut hook = json!({ "type": "command", "command": program, "args": [FLAG] });
            if event == "Stop" {
                // Solo se cuenta: no hace falta que Claude espere.
                hook["async"] = json!(true);
                hook["timeout"] = json!(10);
            } else {
                hook["timeout"] = json!(PATIENCE);
            }
            groups.push(json!({ "hooks": [hook] }));
        }
        if groups.is_empty() {
            hooks.shift_remove(event);
        }
    }
    if hooks.is_empty() {
        settings.shift_remove("hooks");
    }
    Ok(())
}

fn is_ours(group: &Value) -> bool {
    let hooks = group["hooks"].as_array().into_iter().flatten();
    hooks.into_iter().any(|hook| hook["args"] == json!([FLAG]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rest_stays_as_it_was() {
        let before = json!({
            "theme": "dark",
            "hooks": {
                "PermissionRequest": [{ "matcher": "*", "hooks": [{ "type": "command", "command": "otro" }] }],
                "PostToolUse": [],
            },
            "permissions": { "allow": ["Read"] },
        });
        let mut settings = before.clone();
        change(&mut settings, Some("blazon.exe")).unwrap();
        change(&mut settings, Some("nuevo.exe")).unwrap();
        let groups = settings["hooks"]["PermissionRequest"].as_array().unwrap();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[1]["hooks"][0]["command"], "nuevo.exe");
        assert_eq!(settings["hooks"]["Stop"][0]["hooks"][0]["async"], true);
        change(&mut settings, None).unwrap();
        assert_eq!(settings.to_string(), before.to_string());

        let mut empty = json!({});
        change(&mut empty, Some("blazon.exe")).unwrap();
        change(&mut empty, None).unwrap();
        assert_eq!(empty, json!({}));
    }
}
