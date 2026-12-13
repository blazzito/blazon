//! De dónde sale la paleta: fondo, acento de Windows, color fijo o imagen.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, Sender, channel},
    thread,
    time::UNIX_EPOCH,
};

use blazon_config::{ColorMode, ColorSource, Colors};
use blazon_core::color::{Palette, Rgb, dominant};
use blazon_win::appearance::{self, Wallpaper};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};

use crate::{
    events::{self, Source},
    log,
};

/// Color de la última imagen analizada, para no abrirla en cada arranque.
const CACHE_FILE: &str = "seed";

pub struct Theme {
    image: Analyzed,
    sender: Sender<Analyzed>,
    results: Receiver<Analyzed>,
}

#[derive(Clone, Default)]
struct Analyzed {
    /// Ruta y fecha: cambia si cambia la imagen.
    key: String,
    /// `None` si la imagen es prácticamente gris.
    color: Option<Rgb>,
}

impl Theme {
    pub fn new() -> Self {
        let (sender, results) = channel();
        Self {
            image: read_cache().unwrap_or_default(),
            sender,
            results,
        }
    }

    /// Paleta para la configuración dada. Si depende de una imagen aún sin
    /// analizar, usa el color anterior y avisa con [`Source::Seed`] al acabar.
    pub fn palette(&mut self, colors: &Colors) -> Palette {
        if let Some(finished) = self.results.try_iter().last()
            && finished.key == self.image.key
        {
            self.image = finished;
        }
        let color = match &colors.source {
            ColorSource::Color(color) => Some(*color),
            ColorSource::Windows => None,
            ColorSource::Image(path) => self.image_color(path),
            ColorSource::Wallpaper => match appearance::wallpaper() {
                Some(Wallpaper::Image(path)) => self.image_color(&path),
                Some(Wallpaper::Color(color)) => dominant([color]),
                None => None,
            },
        };
        let light = match colors.mode {
            ColorMode::Auto => appearance::is_light(),
            ColorMode::Dark => false,
            ColorMode::Light => true,
        };
        // Un fondo sin color no dice nada: se usa el acento de Windows.
        let seed = color.unwrap_or_else(appearance::accent);
        let palette = Palette::new(seed, light, colors.tint);
        Palette {
            background: colors.background.map_or(palette.background, |hex| hex.0),
            text: colors.text.map_or(palette.text, |hex| hex.0),
            accent: colors.accent.map_or(palette.accent, |hex| hex.0),
            second: colors.second.map(|hex| hex.0),
            variety: colors.variety,
            ..palette
        }
    }

    fn image_color(&mut self, path: &Path) -> Option<Rgb> {
        let key = image_key(path);
        if key != self.image.key {
            self.image.key.clone_from(&key);
            let (path, sender) = (path.to_owned(), self.sender.clone());
            let signal = events::signal(Source::Seed);
            thread::spawn(move || {
                let analyzed = Analyzed {
                    key,
                    color: analyze(&path),
                };
                write_cache(&analyzed);
                if sender.send(analyzed).is_ok() {
                    signal.send();
                }
            });
        }
        self.image.color
    }
}

fn analyze(path: &Path) -> Option<Rgb> {
    // SAFETY: COM se inicia y se cierra en este hilo, sin objetos vivos.
    unsafe {
        let started = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let pixels = appearance::sample(path)
            .inspect_err(|error| log(&format!("no se pudo leer {}: {error}", path.display())));
        if started {
            CoUninitialize();
        }
        dominant(pixels.ok()?)
    }
}

fn image_key(path: &Path) -> String {
    let modified = fs::metadata(path)
        .and_then(|data| data.modified())
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |time| time.as_secs());
    format!("{modified} {}", path.display())
}

fn cache_file() -> PathBuf {
    blazon_win::data_folder().join(CACHE_FILE)
}

fn read_cache() -> Option<Analyzed> {
    let text = fs::read_to_string(cache_file()).ok()?;
    let (color, key) = text.split_once('\n')?;
    Some(Analyzed {
        key: key.to_owned(),
        color: Rgb::from_hex(color),
    })
}

/// Si falla, solo se pierde tiempo en el siguiente arranque.
fn write_cache(analyzed: &Analyzed) {
    let color = analyzed.color.map_or_else(|| "-".into(), Rgb::to_hex);
    let _ = fs::create_dir_all(blazon_win::data_folder());
    let _ = fs::write(cache_file(), format!("{color}\n{}", analyzed.key));
}
