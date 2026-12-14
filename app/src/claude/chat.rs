//! Preguntas rápidas a Claude, con la sesión de Claude Code del usuario. Solo
//! puede buscar en internet: no ve archivos ni ejecuta nada, y no guarda la
//! conversación.

use std::{
    env, fs,
    io::{BufRead, BufReader, Write},
    os::windows::process::CommandExt,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc::{Receiver, Sender, channel},
    thread,
};

use anyhow::{Context, Result};
use serde_json::Value;

use crate::{
    events::{self, Source},
    log,
};

/// Preguntas anteriores que se le recuerdan.
const MEMORY: usize = 4;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const MANNER: &str = "Respondes preguntas rápidas en una ventana pequeña. Contesta en el idioma de \
    la pregunta, directo y breve: de una a cuatro frases, salvo que pidan más. Escribe texto \
    normal, sin Markdown ni enlaces; si citas una fuente, di solo su nombre. Busca en internet solo si hace falta un dato actual.";

/// Lo que se enseña.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Talk {
    pub question: String,
    pub answer: String,
    pub thinking: bool,
}

pub struct Chat {
    pub talk: Talk,
    before: Vec<(String, String)>,
    child: Option<Child>,
    /// Para distinguir lo que llega tarde de una pregunta ya abandonada.
    turn: u32,
    sender: Sender<(u32, Said)>,
    said: Receiver<(u32, Said)>,
}

enum Said {
    /// Empieza otro mensaje: el anterior era lo que decía antes de buscar.
    Again,
    More(String),
    /// El texto definitivo, o lo que ha fallado.
    Done(String),
}

impl Chat {
    pub fn new() -> Self {
        let (sender, said) = channel();
        Self {
            talk: Talk::default(),
            before: Vec::new(),
            child: None,
            turn: 0,
            sender,
            said,
        }
    }

    pub fn ask(&mut self, question: String, model: &str) {
        self.stop();
        let last = std::mem::take(&mut self.talk);
        if !last.answer.is_empty() && !last.thinking {
            self.before.push((last.question, last.answer));
            let extra = self.before.len().saturating_sub(MEMORY);
            self.before.drain(..extra);
        }
        let prompt = prompt(&self.before, &question);
        self.talk.question = question;
        match start(model, &prompt, self.turn, self.sender.clone()) {
            Ok(child) => {
                self.child = Some(child);
                self.talk.thinking = true;
            }
            Err(error) => {
                log(&format!("claude: {error:#}"));
                self.talk.answer = "No puedo abrir Claude Code. ¿Está instalado?".into();
            }
        }
    }

    /// Olvida la conversación.
    pub fn restart(&mut self) {
        self.stop();
        self.before.clear();
        self.talk = Talk::default();
    }

    /// Recoge lo que ha llegado. Devuelve si ha terminado.
    pub fn receive(&mut self) -> bool {
        let mut done = false;
        for (turn, said) in self.said.try_iter().collect::<Vec<_>>() {
            if turn != self.turn || !self.talk.thinking {
                continue;
            }
            match said {
                Said::Again => self.talk.answer.clear(),
                Said::More(text) => self.talk.answer.push_str(&text),
                Said::Done(text) => {
                    self.talk.answer = text;
                    self.talk.thinking = false;
                    self.child = None;
                    done = true;
                }
            }
        }
        done
    }

    fn stop(&mut self) {
        self.turn += 1;
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
        }
    }
}

impl Drop for Chat {
    fn drop(&mut self) {
        self.stop();
    }
}

fn prompt(before: &[(String, String)], question: &str) -> String {
    if before.is_empty() {
        return question.to_owned();
    }
    let mut prompt = String::from("Antes hemos hablado de esto:\n\n");
    for (question, answer) in before {
        prompt += &format!("Yo: {question}\nTú: {answer}\n\n");
    }
    prompt + "Ahora te pregunto:\n\n" + question
}

fn start(model: &str, prompt: &str, turn: u32, said: Sender<(u32, Said)>) -> Result<Child> {
    // Una carpeta vacía, para que no tenga nada que mirar.
    let folder = PathBuf::from(env::var_os("LOCALAPPDATA").unwrap_or_default());
    let folder = folder.join(r"Blazon\claude");
    fs::create_dir_all(&folder)?;
    let mut child = Command::new(program())
        .args(["-p", "--verbose", "--include-partial-messages"])
        .args(["--output-format", "stream-json"])
        .args(["--model", model, "--system-prompt", MANNER])
        .args(["--tools", "WebSearch", "--allowedTools", "WebSearch"])
        .args(["--setting-sources", "", "--strict-mcp-config"])
        .args(["--disable-slash-commands", "--no-session-persistence"])
        .current_dir(folder)
        .env_remove("CLAUDECODE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    let mut input = child.stdin.take().context("sin entrada")?;
    let output = child.stdout.take().context("sin salida")?;
    let prompt = prompt.to_owned();
    let signal = events::signal(Source::Claude);
    thread::spawn(move || {
        let _ = input.write_all(prompt.as_bytes());
        // Al cerrarla empieza.
        drop(input);
        let mut finished = false;
        for line in BufReader::new(output).lines().map_while(Result::ok) {
            let Some(news) = understand(&line) else {
                continue;
            };
            finished |= matches!(news, Said::Done(_));
            if said.send((turn, news)).is_err() {
                return;
            }
            signal.send();
        }
        if !finished {
            let text = "Claude ha cerrado sin responder.".to_owned();
            let _ = said.send((turn, Said::Done(text)));
            signal.send();
        }
    });
    Ok(child)
}

/// Donde lo deja su instalador o, si no, donde lo encuentre Windows.
fn program() -> PathBuf {
    let home = PathBuf::from(env::var_os("USERPROFILE").unwrap_or_default());
    let usual = home.join(r".local\bin\claude.exe");
    if usual.exists() {
        usual
    } else {
        "claude".into()
    }
}

fn understand(line: &str) -> Option<Said> {
    let line: Value = serde_json::from_str(line).ok()?;
    match line["type"].as_str()? {
        "stream_event" => {
            let event = &line["event"];
            match event["type"].as_str()? {
                "message_start" => Some(Said::Again),
                "content_block_delta" => {
                    let text = event["delta"]["text"].as_str()?;
                    Some(Said::More(text.to_owned()))
                }
                _ => None,
            }
        }
        "result" => {
            let text = line["result"]
                .as_str()
                .unwrap_or("Claude no ha respondido.");
            Some(Said::Done(text.trim().to_owned()))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_arrives() {
        let delta = r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":" hola"}}}"#;
        assert!(matches!(understand(delta), Some(Said::More(text)) if text == " hola"));
        let end = r#"{"type":"result","is_error":false,"result":"Canberra.\n"}"#;
        assert!(matches!(understand(end), Some(Said::Done(text)) if text == "Canberra."));
        assert!(understand(r#"{"type":"system"}"#).is_none());
        assert!(understand("ruido").is_none());
    }

    #[test]
    fn remembers_what_was_said() {
        assert_eq!(prompt(&[], "¿Y ahora?"), "¿Y ahora?");
        let before = [("¿Hora?".to_owned(), "Las dos.".to_owned())];
        let text = prompt(&before, "¿Y ahora?");
        assert!(text.contains("Yo: ¿Hora?\nTú: Las dos."));
        assert!(text.ends_with("¿Y ahora?"));
    }
}
