//! Lo que Claude Code pide o cuenta mientras trabaja.
//!
//! Claude Code ejecuta `blazon --claude-hook` al ir a pedir permiso y al
//! terminar. Ese proceso le pasa la pregunta al Blazon que está abierto y
//! espera. Claude Code pregunta a la vez en su ventana y a otros programas:
//! vale la primera respuesta, y a los demás los cancela.

use std::io::{Read, Write};

use blazon_win::pipe;
use serde_json::{Value, json};

pub const FLAG: &str = "--claude-hook";
pub const PIPE: &str = "Blazon.Claude";

/// El papel de mensajero. Si Blazon no está o no contesta no escribe nada, que
/// para Claude Code es no opinar.
pub fn run() {
    let mut text = Vec::new();
    if std::io::stdin().read_to_end(&mut text).is_ok()
        && let Ok(answer) = pipe::call(PIPE, &text)
    {
        let _ = std::io::stdout().write_all(&answer);
    }
}

/// Lo que se enseña de una petición.
#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub id: u64,
    /// Carpeta en la que trabaja.
    pub project: String,
    pub title: String,
    /// El comando, el archivo o lo que sea, entero.
    pub detail: String,
    /// Regla que propone para no volver a preguntar, con su descripción.
    pub always: Option<(String, Value)>,
    /// Es una pregunta, que se contesta en Claude Code.
    pub there: bool,
}

/// Ha terminado de responder en una sesión.
#[derive(Clone, Debug, PartialEq)]
pub struct Finished {
    pub session: String,
    pub project: String,
    pub text: String,
}

pub enum Told {
    Ask(Ask),
    Finished(Finished),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Allow,
    Always,
    Deny,
    /// Contestar en Claude Code.
    There,
}

/// Entiende el mensaje de un aviso de Claude Code.
pub fn parse(id: u64, text: &str) -> Option<Told> {
    let told: Value = serde_json::from_str(text).ok()?;
    let word = |key: &str| told[key].as_str().unwrap_or_default();
    let folder = word("cwd").trim_end_matches(['\\', '/']);
    let project = folder.rsplit(['\\', '/']).next().unwrap_or(folder);
    let project = clean(project);
    match word("hook_event_name") {
        "PermissionRequest" => {
            let (title, detail) = describe(word("tool_name"), &told["tool_input"]);
            let there = matches!(word("tool_name"), "AskUserQuestion" | "ExitPlanMode");
            let suggestion = told["permission_suggestions"].get(0);
            Some(Told::Ask(Ask {
                id,
                project,
                title,
                detail: clean(&detail),
                always: suggestion
                    .filter(|_| !there)
                    .and_then(|rule| Some((clean(&rule_name(rule)?), rule.clone()))),
                there,
            }))
        }
        "Stop" => Some(Told::Finished(Finished {
            session: word("session_id").to_owned(),
            project,
            text: clean(word("last_assistant_message").lines().next().unwrap_or("")),
        })),
        _ => None,
    }
}

/// Qué quiere hacer, y con qué.
fn describe(tool: &str, input: &Value) -> (String, String) {
    let word = |key: &str| input[key].as_str().unwrap_or_default();
    let whole = || serde_json::to_string_pretty(input).unwrap_or_default();
    let (title, detail) = match tool {
        "Bash" | "PowerShell" => ("Ejecutar un comando", word("command").to_owned()),
        "Write" => (
            "Escribir un archivo",
            format!("{}\n\n{}", word("file_path"), word("content")),
        ),
        "Edit" => (
            "Editar un archivo",
            format!(
                "{}\n\nQuita:\n{}\n\nPone:\n{}",
                word("file_path"),
                word("old_string"),
                word("new_string")
            ),
        ),
        "Read" => ("Leer un archivo", word("file_path").to_owned()),
        "WebFetch" => ("Abrir una página", word("url").to_owned()),
        "WebSearch" => ("Buscar en internet", word("query").to_owned()),
        "ExitPlanMode" => ("Tiene un plan listo", word("plan").to_owned()),
        "AskUserQuestion" => ("Te hace una pregunta", questions(input)),
        _ => {
            let name = match tool
                .strip_prefix("mcp__")
                .and_then(|tool| tool.split_once("__"))
            {
                Some((server, action)) => format!("Usar {action} ({server})"),
                None => format!("Usar {tool}"),
            };
            return (clean(&name), whole());
        }
    };
    // Si un día cambia el nombre de un campo, se enseña todo.
    let empty = detail.trim().is_empty();
    (title.to_owned(), if empty { whole() } else { detail })
}

fn questions(input: &Value) -> String {
    let questions = input["questions"].as_array().into_iter().flatten();
    let lines = questions.flat_map(|question| {
        let options = question["options"].as_array().into_iter().flatten();
        let options = options.filter_map(|option| option["label"].as_str());
        question["question"]
            .as_str()
            .map(str::to_owned)
            .into_iter()
            .chain(options.map(|option| format!("• {option}")))
    });
    lines.collect::<Vec<_>>().join("\n")
}

/// Lo que se concedería, dicho para que se entienda. `None` si no se sabe
/// explicar: entonces no se ofrece.
fn rule_name(rule: &Value) -> Option<String> {
    let place = match rule["destination"].as_str()? {
        "session" => "en esta sesión",
        "localSettings" | "projectSettings" => "en este proyecto",
        "userSettings" => "en todos los proyectos",
        _ => return None,
    };
    match rule["type"].as_str()? {
        "setMode" if rule["mode"] == "acceptEdits" => {
            Some(format!("Permitir siempre las ediciones {place}"))
        }
        "addRules" if rule["behavior"] == "allow" => {
            let rules = rule["rules"].as_array()?;
            let names = rules.iter().map(|rule| {
                let tool = rule["toolName"].as_str()?;
                Some(match rule["ruleContent"].as_str() {
                    Some(content) => format!("{tool}({content})"),
                    None => tool.to_owned(),
                })
            });
            let names = names.collect::<Option<Vec<_>>>()?.join(", ");
            (!names.is_empty()).then(|| format!("Permitir siempre {names} {place}"))
        }
        _ => None,
    }
}

/// La respuesta para Claude Code. Vacía, no opina.
pub fn answer(ask: &Ask, choice: Choice) -> String {
    let decision = match (choice, &ask.always) {
        _ if ask.there => return String::new(),
        (Choice::There, _) | (Choice::Always, None) => return String::new(),
        (Choice::Allow, _) => json!({ "behavior": "allow" }),
        (Choice::Always, Some((_, rule))) => {
            json!({ "behavior": "allow", "updatedPermissions": [rule] })
        }
        (Choice::Deny, _) => {
            json!({ "behavior": "deny", "message": "El usuario lo ha denegado desde Blazon." })
        }
    };
    json!({
        "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": decision }
    })
    .to_string()
}

/// Un comando podría llevar caracteres que no se ven o que cambian el orden del
/// texto, y parecer otro.
fn clean(text: &str) -> String {
    text.replace("\r\n", "\n")
        .chars()
        .map(|letter| match letter {
            '\n' => '\n',
            '\t' => ' ',
            '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2069}'
            | '\u{FEFF}' => '\u{FFFD}',
            _ if letter.is_control() => '\u{FFFD}',
            _ => letter,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(tool: &str, input: &Value, suggestions: &Value) -> Ask {
        let text = json!({
            "hook_event_name": "PermissionRequest",
            "cwd": r"D:\Cosas\Tienda",
            "tool_name": tool,
            "tool_input": input,
            "permission_suggestions": suggestions,
        });
        match parse(7, &text.to_string()) {
            Some(Told::Ask(ask)) => ask,
            _ => panic!("no es una petición"),
        }
    }

    #[test]
    fn a_command_is_shown_whole() {
        let rule = json!({
            "type": "addRules", "behavior": "allow", "destination": "localSettings",
            "rules": [{ "toolName": "Bash", "ruleContent": "npm run *" }],
        });
        let ask = ask(
            "Bash",
            &json!({ "command": "npm run build\u{202E}x" }),
            &json!([rule]),
        );
        assert_eq!(ask.project, "Tienda");
        assert_eq!(ask.detail, "npm run build\u{FFFD}x");
        let (name, _) = ask.always.as_ref().unwrap();
        assert_eq!(name, "Permitir siempre Bash(npm run *) en este proyecto");
        let said: Value = serde_json::from_str(&answer(&ask, Choice::Always)).unwrap();
        let decision = &said["hookSpecificOutput"]["decision"];
        assert_eq!(decision["behavior"], "allow");
        assert_eq!(decision["updatedPermissions"][0], rule);
        let said: Value = serde_json::from_str(&answer(&ask, Choice::Allow)).unwrap();
        let decision = &said["hookSpecificOutput"]["decision"];
        assert!(decision.get("updatedPermissions").is_none());
    }

    #[test]
    fn questions_are_never_answered_here() {
        let input = json!({ "questions": [
            { "question": "¿Cuál?", "options": [{ "label": "A" }, { "label": "B" }] },
        ] });
        let ask = ask("AskUserQuestion", &input, &Value::Null);
        assert_eq!(ask.detail, "¿Cuál?\n• A\n• B");
        assert_eq!(answer(&ask, Choice::Allow), "");
    }

    #[test]
    fn what_cannot_be_explained_is_not_offered() {
        let rule =
            json!({ "type": "setMode", "mode": "bypassPermissions", "destination": "session" });
        let ask = ask("mcp__correo__enviar", &json!({ "a": 1 }), &json!([rule]));
        assert_eq!(ask.title, "Usar enviar (correo)");
        assert_eq!(ask.always, None);
        assert!(ask.detail.contains("\"a\": 1"));
    }
}
