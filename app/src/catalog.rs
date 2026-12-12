//! Lo que el launcher puede encontrar: aplicaciones, órdenes y operaciones.

use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashMap},
    fs,
    path::PathBuf,
    sync::mpsc::{Receiver, Sender, channel},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use blazon_core::{
    calc,
    search::{Target, sort_key},
};
use blazon_win::{apps, session::SessionAction};
use windows::{
    Win32::{
        Globalization::{GetLocaleInfoEx, LOCALE_SDECIMAL},
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
    },
    core::PCWSTR,
};

use crate::events::{self, Source};

const HISTORY_FILE: &str = "history";
/// Windows no avisa de las instalaciones: al abrir el launcher se mira otra
/// vez, pero no más a menudo que esto.
const REFRESH: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq)]
pub enum Choice {
    App(String),
    /// Una línea como las de Win+R.
    Run(String),
    Copy(String),
    Session(SessionAction),
    Theme(String),
    ToggleMute,
    StartMenu,
    EditConfig,
    Quit,
}

#[derive(Clone, Debug)]
pub struct Found {
    pub name: String,
    pub hint: &'static str,
    /// Sin símbolo, se usa el icono de la aplicación.
    pub symbol: Option<char>,
    pub choice: Choice,
}

impl Choice {
    /// Lo que cerraría el trabajo abierto se pregunta dos veces.
    pub const fn needs_confirmation(&self) -> bool {
        matches!(
            self,
            Self::Session(
                SessionAction::SignOut | SessionAction::Restart | SessionAction::ShutDown
            )
        )
    }
}

struct Entry {
    found: Found,
    name: Target,
    /// Otras palabras con las que se puede buscar.
    aliases: Option<Target>,
}

impl Entry {
    fn new(name: String, hint: &'static str, symbol: Option<char>, choice: Choice) -> Self {
        Self {
            name: Target::new(&name),
            aliases: None,
            found: Found {
                name,
                hint,
                symbol,
                choice,
            },
        }
    }

    fn command(name: &str, aliases: &str, symbol: char, choice: Choice) -> Self {
        Self {
            aliases: Some(Target::new(aliases)),
            ..Self::new(name.into(), "Comando", Some(symbol), choice)
        }
    }

    fn score(&self, query: &str) -> Option<i32> {
        let aliases = self.aliases.as_ref().and_then(|text| text.score(query));
        // Ante la duda, mejor una aplicación que un comando.
        let penalty = if self.aliases.is_some() { 8 } else { 0 };
        Some(self.name.score(query).max(aliases)? - penalty)
    }
}

/// Nombre e identidad de cada aplicación.
type Apps = Vec<(String, String)>;

pub struct Catalog {
    apps: Vec<Entry>,
    commands: Vec<Entry>,
    history: History,
    sender: Sender<Apps>,
    results: Receiver<Apps>,
    requested: Instant,
}

impl Catalog {
    pub fn new() -> Self {
        let (sender, results) = channel();
        let catalog = Self {
            apps: Vec::new(),
            commands: Vec::new(),
            history: History::load(),
            sender,
            results,
            requested: Instant::now(),
        };
        catalog.request();
        catalog
    }

    /// Se llama al abrir el launcher.
    pub fn update(&mut self, themes: Vec<String>, own: &BTreeMap<String, String>) {
        if self.requested.elapsed() > REFRESH {
            self.requested = Instant::now();
            self.request();
        }
        self.commands = commands(themes, own);
    }

    /// Recoge la lista de aplicaciones, pedida a otro hilo.
    pub fn receive(&mut self) -> bool {
        let Some(mut apps) = self.results.try_iter().last() else {
            return false;
        };
        apps.sort_by_cached_key(|(name, _)| sort_key(name));
        self.apps = apps
            .into_iter()
            .map(|(name, app)| Entry::new(name, "", None, Choice::App(app)))
            .collect();
        true
    }

    /// De mejor a peor. Sin nada escrito, todas las aplicaciones.
    pub fn search(&self, query: &str) -> Vec<Found> {
        let query = query.trim();
        let now = now();
        let commands = self.commands.iter().filter(|_| !query.is_empty());
        let mut scored: Vec<(i32, &Entry)> = self
            .apps
            .iter()
            .chain(commands)
            .filter_map(|entry| {
                let habit = self.history.weight(&entry.found, now);
                let score = if query.is_empty() {
                    0
                } else {
                    entry.score(query)?
                };
                Some((score + habit, entry))
            })
            .collect();
        scored.sort_by_key(|(score, _)| Reverse(*score));
        let result = calc::evaluate(query).map(|value| {
            let text = calc::format(value, decimal_mark());
            Found {
                name: format!("= {text}"),
                hint: "Intro para copiar",
                symbol: Some('\u{E8EF}'),
                choice: Choice::Copy(text),
            }
        });
        let rest = scored.into_iter().map(|(_, entry)| entry.found.clone());
        result.into_iter().chain(rest).collect()
    }

    /// Lo que más se usa sube en la lista.
    pub fn used(&mut self, found: &Found) {
        if !matches!(found.choice, Choice::Copy(_)) {
            self.history.add(found, now());
        }
    }

    fn request(&self) {
        let sender = self.sender.clone();
        let signal = events::signal(Source::Apps);
        thread::spawn(move || {
            // SAFETY: COM se inicia y se cierra en este hilo, sin objetos vivos.
            unsafe {
                let started = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
                let apps = apps::all();
                if started {
                    CoUninitialize();
                }
                if sender.send(apps).is_ok() {
                    signal.send();
                }
            }
        });
    }
}

fn commands(themes: Vec<String>, own: &BTreeMap<String, String>) -> Vec<Entry> {
    use SessionAction::{Lock, Restart, ShutDown, SignOut, Sleep};
    let session = |name, aliases, symbol, action| {
        Entry::command(name, aliases, symbol, Choice::Session(action))
    };
    let mut all = vec![
        session("Bloquear", "lock pantalla", '\u{E72E}', Lock),
        session("Suspender", "sleep dormir", '\u{E708}', Sleep),
        session("Cerrar sesión", "sign out logout", '\u{F3B1}', SignOut),
        session("Reiniciar", "restart reboot", '\u{E777}', Restart),
        session("Apagar", "shutdown power off", '\u{E7E8}', ShutDown),
        Entry::command(
            "Silenciar o activar el sonido",
            "mute volumen",
            '\u{E74F}',
            Choice::ToggleMute,
        ),
        Entry::command(
            "Menú Inicio de Windows",
            "start menu",
            '\u{E782}',
            Choice::StartMenu,
        ),
        Entry::command(
            "Editar la configuración de Blazon",
            "config ajustes",
            '\u{E713}',
            Choice::EditConfig,
        ),
        Entry::command(
            "Salir de Blazon",
            "quit exit cerrar",
            '\u{E711}',
            Choice::Quit,
        ),
    ];
    all.extend(themes.into_iter().map(|theme| {
        let name = format!("Tema {theme}");
        Entry::command(&name, "theme", '\u{E790}', Choice::Theme(theme))
    }));
    all.extend(own.iter().map(|(name, line)| {
        let choice = Choice::Run(line.clone());
        Entry::new(name.clone(), "Comando", Some('\u{E756}'), choice)
    }));
    all
}

#[derive(Default)]
struct History {
    /// Nombre → veces y último uso, en segundos desde 1970.
    uses: HashMap<String, (u32, u64)>,
}

impl History {
    fn load() -> Self {
        Self::parse(&fs::read_to_string(Self::file()).unwrap_or_default())
    }

    fn parse(text: &str) -> Self {
        let uses = text.lines().filter_map(|line| {
            let mut parts = line.splitn(3, '\t');
            let times = parts.next()?.parse().ok()?;
            let last = parts.next()?.parse().ok()?;
            Some((parts.next()?.to_owned(), (times, last)))
        });
        Self {
            uses: uses.collect(),
        }
    }

    fn weight(&self, found: &Found, now: u64) -> i32 {
        const DAY: u64 = 24 * 60 * 60;
        let Some(&(times, last)) = self.uses.get(key(found)) else {
            return 0;
        };
        let recent = match now.saturating_sub(last) {
            0..DAY => 10,
            age if age < 7 * DAY => 5,
            _ => 0,
        };
        times.min(10) as i32 * 2 + recent
    }

    fn add(&mut self, found: &Found, now: u64) {
        let (times, last) = self.uses.entry(key(found).to_owned()).or_default();
        *times = times.saturating_add(1);
        *last = now;
        let text: String = self
            .uses
            .iter()
            .map(|(key, (times, last))| format!("{times}\t{last}\t{key}\n"))
            .collect();
        // Si falla, solo se pierde el orden aprendido.
        let _ = fs::create_dir_all(blazon_win::data_folder());
        let _ = fs::write(Self::file(), text);
    }

    fn file() -> PathBuf {
        blazon_win::data_folder().join(HISTORY_FILE)
    }
}

fn key(found: &Found) -> &str {
    match &found.choice {
        Choice::App(app) => app,
        _ => &found.name,
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs())
}

fn decimal_mark() -> char {
    let mut buffer = [0u16; 8];
    // SAFETY: Búfer local; el nulo pide el idioma del usuario.
    unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_SDECIMAL, Some(&mut buffer)) };
    char::from_u32(u32::from(buffer[0]))
        .filter(|&mark| mark != '\0')
        .unwrap_or('.')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog(apps: &[&str]) -> Catalog {
        let (sender, results) = channel();
        let apps = apps.iter().map(|&name| (name.into(), name.into()));
        sender.send(apps.collect()).unwrap();
        let mut catalog = Catalog {
            apps: Vec::new(),
            commands: commands(vec!["dock".into()], &BTreeMap::new()),
            history: History::default(),
            sender,
            results,
            requested: Instant::now(),
        };
        assert!(catalog.receive());
        catalog
    }

    fn names(catalog: &Catalog, query: &str) -> Vec<String> {
        let found = catalog.search(query).into_iter();
        found.map(|found| found.name).collect()
    }

    #[test]
    fn without_a_query_lists_every_app_and_no_commands() {
        let catalog = catalog(&["paint", "Última", "Código", "Bloc", "Zip"]);
        assert_eq!(
            names(&catalog, " "),
            ["Bloc", "Código", "paint", "Última", "Zip"]
        );
    }

    #[test]
    fn habits_change_the_order() {
        let mut catalog = catalog(&["Configurar", "Visual Code"]);
        assert_eq!(names(&catalog, "co")[0], "Configurar");
        let uses = format!("10\t{}\tVisual Code\nroto\n", now());
        catalog.history = History::parse(&uses);
        assert_eq!(catalog.history.uses.len(), 1);
        assert_eq!(names(&catalog, "co")[0], "Visual Code");
        assert_eq!(names(&catalog, "")[0], "Visual Code");
    }

    #[test]
    fn commands_are_found_by_alias_below_apps() {
        let catalog = catalog(&["Bloqueador"]);
        assert_eq!(names(&catalog, "shutdown"), ["Apagar"]);
        assert_eq!(names(&catalog, "bloque")[0], "Bloqueador");
        assert_eq!(names(&catalog, "tema dock"), ["Tema dock"]);
    }

    #[test]
    fn operations_come_first() {
        let catalog = catalog(&["7-Zip"]);
        assert_eq!(catalog.search("7*6")[0].choice, Choice::Copy("42".into()));
        assert_eq!(names(&catalog, "7"), ["7-Zip"]);
    }

    #[test]
    fn only_losing_work_asks_twice() {
        let asks: Vec<String> = commands(Vec::new(), &BTreeMap::new())
            .into_iter()
            .filter(|entry| entry.found.choice.needs_confirmation())
            .map(|entry| entry.found.name)
            .collect();
        assert_eq!(asks, ["Cerrar sesión", "Reiniciar", "Apagar"]);
    }
}
