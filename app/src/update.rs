//! Versiones nuevas: se buscan en GitHub y solo se instalan si llevan la firma
//! de Blazon.
//!
//! Al buscar no se envía nada: se lee un archivo público.

use std::{
    fs,
    process::Command,
    sync::mpsc::{Receiver, Sender, channel},
    thread,
};

use anyhow::{Context, Result, ensure};
use blazon_win::{data_folder, http};
use minisign_verify::{PublicKey, Signature};
use serde_json::Value;

use crate::{
    events::{self, Source},
    log,
};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const FEED: &str = "https://github.com/blazzito/blazon/releases/latest/download/latest.json";
/// De ningún otro sitio se descarga nada.
const DOWNLOADS: &str = "https://github.com/blazzito/blazon/releases/download/";
/// La clave privada la tiene solo quien publica.
const KEY: &str = "RWT2JU0Vo4K02FWCeGuzTLa4c2LKqWwsX8mcqQ4rjp1oWZGz/D4UheQv";

const MAX_FEED: usize = 256 * 1024;
const MAX_SETUP: usize = 64 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    /// Novedades, en español.
    pub notes: String,
    url: String,
    signature: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Unknown,
    Checking,
    /// Es la última.
    Current,
    Found(Release),
    /// Se descarga y se comprueba; al instalarse, Blazon se cierra.
    Installing(Release),
    Failed(&'static str),
}

pub struct Updates {
    pub status: Status,
    sender: Sender<Status>,
    heard: Receiver<Status>,
}

impl Updates {
    pub fn new() -> Self {
        let (sender, heard) = channel();
        Self {
            status: Status::default(),
            sender,
            heard,
        }
    }

    /// La versión que se puede instalar.
    pub const fn found(&self) -> Option<&Release> {
        match &self.status {
            Status::Found(release) | Status::Installing(release) => Some(release),
            _ => None,
        }
    }

    const fn is_busy(&self) -> bool {
        matches!(self.status, Status::Checking | Status::Installing(_))
    }

    pub fn check(&mut self) {
        if self.is_busy() {
            return;
        }
        self.status = Status::Checking;
        self.work(|| match newest() {
            Ok(Some(release)) => Status::Found(release),
            Ok(None) => Status::Current,
            Err(error) => {
                log(&format!("no se pudo buscar una versión nueva: {error:#}"));
                Status::Failed("No se pudo consultar si hay otra versión")
            }
        });
    }

    pub fn install(&mut self) {
        let Status::Found(release) = &self.status else {
            return;
        };
        let release = release.clone();
        self.status = Status::Installing(release.clone());
        self.work(move || match install(&release) {
            // El instalador cierra Blazon y lo vuelve a abrir.
            Ok(()) => Status::Installing(release),
            Err(error) => {
                log(&format!("no se pudo actualizar: {error:#}"));
                Status::Failed("No se pudo actualizar; sigues con la misma versión")
            }
        });
    }

    fn work(&self, task: impl FnOnce() -> Status + Send + 'static) {
        let (sender, signal) = (self.sender.clone(), events::signal(Source::Update));
        thread::spawn(move || {
            if sender.send(task()).is_ok() {
                signal.send();
            }
        });
    }

    pub fn receive(&mut self) {
        if let Some(status) = self.heard.try_iter().last() {
            self.status = status;
        }
    }
}

fn newest() -> Result<Option<Release>> {
    let feed = http::get(FEED, MAX_FEED)?;
    let release = read(&feed)?;
    let current = numbers(VERSION).context("versión propia")?;
    let new = numbers(&release.version).context("versión del aviso")?;
    Ok((new > current).then_some(release))
}

fn read(feed: &[u8]) -> Result<Release> {
    let feed: Value = serde_json::from_slice(feed)?;
    let word = |value: &Value, key: &str| {
        let word = value[key].as_str().map(str::to_owned);
        word.with_context(|| format!("falta {key}"))
    };
    let setup = &feed["platforms"]["windows-x86_64"];
    let release = Release {
        version: word(&feed, "version")?,
        notes: plain(&word(&feed, "notes")?),
        url: word(setup, "url")?,
        signature: word(setup, "signature")?,
    };
    ensure!(release.url.starts_with(DOWNLOADS), "dirección inesperada");
    Ok(release)
}

fn install(release: &Release) -> Result<()> {
    let setup = http::get(&release.url, MAX_SETUP)?;
    let name = setup_name(&release.version);
    verify(&setup, &release.signature, &name)?;
    let folder = data_folder().join("update");
    fs::create_dir_all(&folder)?;
    let file = folder.join(name);
    fs::write(&file, setup)?;
    // En silencio, y con Blazon abierto al terminar.
    Command::new(file).args(["/S", "/R"]).spawn()?;
    Ok(())
}

fn setup_name(version: &str) -> String {
    format!("Blazon_{version}_x64-setup.exe")
}

/// Tiene que estar firmado por Blazon y ser ese archivo: si no, se podría
/// hacer pasar una versión vieja, también firmada, por la nueva.
fn verify(setup: &[u8], signature: &str, name: &str) -> Result<()> {
    let key = PublicKey::from_base64(KEY)?;
    let signature = Signature::decode(signature.trim())?;
    key.verify(setup, &signature, false)?;
    let file = signature.trusted_comment().split('\t');
    let signed = file.filter_map(|part| part.strip_prefix("file:")).next();
    ensure!(signed == Some(name), "la firma es de otro archivo");
    Ok(())
}

/// `1.2.3` en números, para compararlas.
fn numbers(version: &str) -> Option<[u32; 3]> {
    let parts = version.split('.').map(|part| part.parse().ok());
    parts.collect::<Option<Vec<_>>>()?.try_into().ok()
}

/// Solo la parte en español, que va primero, sin las marcas de Markdown.
fn plain(notes: &str) -> String {
    let notes = notes.replace("\r\n", "\n");
    let spanish = notes.split("\n---\n").next().unwrap_or_default();
    let lines = spanish.lines().map(|line| {
        let line = line.trim_start_matches('#').replace("**", "");
        match line.trim().strip_prefix("- ") {
            Some(point) => format!("• {point}"),
            None => line.trim().to_owned(),
        }
    });
    lines.collect::<Vec<_>>().join("\n").trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Firmado con la clave de verdad, como lo hace `release.ps1`.
    const SIGNED: &[u8] = b"Esto no es un instalador.";
    const SIGNATURE: &str = include_str!("../assets/prueba.minisig");

    #[test]
    fn only_what_blazon_signed() {
        let name = "Blazon_0.0.0_x64-setup.exe";
        verify(SIGNED, SIGNATURE, name).unwrap();
        assert!(verify(b"Otra cosa", SIGNATURE, name).is_err());
        // Una versión vieja con el nombre de otra.
        assert!(verify(SIGNED, SIGNATURE, "Blazon_9.0.0_x64-setup.exe").is_err());
        assert!(verify(SIGNED, "nada", name).is_err());
    }

    #[test]
    fn versions_compare_as_numbers() {
        assert!(numbers("0.10.0") > numbers("0.9.9"));
        assert_eq!(numbers("1.2"), None);
        assert_eq!(numbers("1.2.x"), None);
        assert!(numbers(VERSION).is_some());
    }

    #[test]
    fn reads_the_feed() {
        let feed = |url: &str| {
            serde_json::json!({
                "version": "9.0.0",
                "notes": "### Nuevo\n- **Notch** con Claude\n\n---\n\nEnglish",
                "platforms": { "windows-x86_64": { "url": url, "signature": "x" } },
            })
            .to_string()
        };
        let good = read(feed(&format!("{DOWNLOADS}v9.0.0/a.exe")).as_bytes()).unwrap();
        assert_eq!(good.notes, "Nuevo\n• Notch con Claude");
        assert!(read(feed("https://otro.com/a.exe").as_bytes()).is_err());
    }
}
