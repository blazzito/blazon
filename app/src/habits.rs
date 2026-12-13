//! Qué aplicaciones se usan a diario, cuáles hace poco y cuáles son nuevas.

use std::{collections::HashMap, fs, path::PathBuf};

use blazon_win::usage::Usage;

const DAY: u64 = 24 * 60 * 60;
/// Una aplicación sin abrir deja de ser nueva al cabo de esto.
const NEW_FOR: u64 = 14 * DAY;
const RECENT_FOR: u64 = 7 * DAY;
const USUAL: usize = 5;
const RECENT: usize = 4;
const NEW: usize = 3;
const FILE: &str = "known";
const PREFIX: &str = r"shell:AppsFolder\";

/// Por qué se sugiere una aplicación.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    New,
    Usual,
    Recent,
}

/// Aplicaciones ya vistas y desde cuándo, en segundos desde 1970. Las que
/// estaban la primera vez no tienen fecha: no son nuevas.
#[derive(Default)]
pub struct Known {
    since: HashMap<String, u64>,
    /// Sin archivo no se guarda nada.
    file: Option<PathBuf>,
}

impl Known {
    pub fn load() -> Self {
        let file = blazon_win::data_folder().join(FILE);
        Self {
            file: Some(file.clone()),
            ..Self::parse(&fs::read_to_string(file).unwrap_or_default())
        }
    }

    fn parse(text: &str) -> Self {
        let lines = text.lines().filter_map(|line| {
            let (since, app) = line.split_once('\t')?;
            Some((app.to_owned(), since.parse().ok()?))
        });
        Self {
            since: lines.collect(),
            file: None,
        }
    }

    /// Apunta las que faltan y olvida las desinstaladas. Devuelve si cambia.
    pub fn update(&mut self, apps: &[(String, String)], now: u64) -> bool {
        // Una lista a medias haría nuevas a todas las demás.
        if apps.len() < self.since.len() / 2 || apps.is_empty() {
            return false;
        }
        let first = self.since.is_empty();
        let mut next = HashMap::new();
        for (name, app) in apps {
            let since = self.since.get(app).copied();
            let since = since.unwrap_or(if first || is_extra(name) { 0 } else { now });
            next.insert(app.clone(), since);
        }
        let changed = next != self.since;
        self.since = next;
        changed
    }

    /// Si falla, solo se pierden las marcas.
    pub fn save(&self) {
        let Some(file) = &self.file else { return };
        let lines = self
            .since
            .iter()
            .map(|(app, since)| format!("{since}\t{app}\n"));
        let text: String = lines.collect();
        let _ = fs::create_dir_all(blazon_win::data_folder());
        let _ = fs::write(file, text);
    }

    /// Instalada hace poco y aún sin abrir.
    pub fn is_new(&self, app: &str, last_used: Option<u64>, now: u64) -> bool {
        self.since.get(app).is_some_and(|&since| {
            since > 0
                && now.saturating_sub(since) < NEW_FOR
                && last_used.is_none_or(|last| last < since)
        })
    }
}

/// Lo que se instala junto a un programa y no es el programa.
fn is_extra(name: &str) -> bool {
    const EXTRAS: [&str; 9] = [
        "uninstall",
        "desinstalar",
        "help",
        "ayuda",
        "readme",
        "manual",
        "website",
        "license",
        "documentation",
    ];
    let name = name.to_lowercase();
    EXTRAS.iter().any(|extra| name.contains(extra))
}

/// Tiempo de uso de cada aplicación, por su identidad.
#[derive(Default)]
pub struct Habits(HashMap<String, Usage>);

impl Habits {
    pub fn new(usage: Vec<Usage>) -> Self {
        let by_app = usage
            .into_iter()
            // Sugerirse a sí mismo no ayuda a nadie.
            .filter(|usage| !usage.aumid.to_lowercase().ends_with(r"\blazon.exe"))
            .map(|usage| (usage.aumid.to_lowercase(), usage));
        Self(by_app.collect())
    }

    fn of(&self, app: &str) -> Option<&Usage> {
        let aumid = app.strip_prefix(PREFIX).unwrap_or(app);
        self.0.get(&aumid.to_lowercase())
    }

    pub fn last(&self, app: &str) -> Option<u64> {
        self.of(app).map(|usage| usage.last)
    }

    /// Mucho tiempo y hace poco. Cada dos semanas sin usarse vale la mitad.
    pub fn weight(&self, app: &str, now: u64) -> f32 {
        self.of(app).map_or(0.0, |usage| {
            let days = now.saturating_sub(usage.last) as f32 / DAY as f32;
            usage.minutes.ln_1p() * 0.5f32.powf(days / 14.0)
        })
    }
}

/// Lo que se enseña antes de escribir nada, en orden: posiciones de `apps`.
/// `own` es el peso de lo abierto desde el propio buscador.
pub fn suggest(
    apps: &[&str],
    habits: &Habits,
    known: &Known,
    own: impl Fn(&str) -> f32,
    now: u64,
) -> Vec<(usize, Reason)> {
    let mut chosen: Vec<(usize, Reason)> = Vec::new();
    let mut usual: Vec<(f32, usize)> = (0..apps.len())
        .filter(|&at| !known.is_new(apps[at], habits.last(apps[at]), now))
        .map(|at| (habits.weight(apps[at], now) + own(apps[at]), at))
        .filter(|&(weight, _)| weight > 0.5)
        .collect();
    usual.sort_by(|a, b| b.0.total_cmp(&a.0));
    chosen.extend(usual.iter().take(USUAL).map(|&(_, at)| (at, Reason::Usual)));

    let new = (0..apps.len()).filter(|&at| known.is_new(apps[at], habits.last(apps[at]), now));
    chosen.extend(new.take(NEW).map(|at| (at, Reason::New)));

    let mut recent: Vec<(u64, usize)> = (0..apps.len())
        .filter(|at| !chosen.iter().any(|(other, _)| other == at))
        .filter_map(|at| Some((habits.last(apps[at])?, at)))
        .filter(|&(last, _)| now.saturating_sub(last) < RECENT_FOR)
        .collect();
    recent.sort_by(|a, b| b.cmp(a));
    chosen.extend(
        recent
            .iter()
            .take(RECENT)
            .map(|&(_, at)| (at, Reason::Recent)),
    );
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1000 * DAY;

    fn used(app: &str, minutes: f32, days_ago: u64) -> Usage {
        Usage {
            aumid: app.into(),
            minutes,
            last: NOW - days_ago * DAY,
        }
    }

    fn listed(names: &[&str]) -> Vec<(String, String)> {
        let pair = |name: &&str| ((*name).to_owned(), (*name).to_owned());
        names.iter().map(pair).collect()
    }

    #[test]
    fn what_is_used_daily_comes_before_the_recent() {
        let habits = Habits::new(vec![
            used("daily", 600.0, 0),
            used("OLD", 5000.0, 200),
            used("once", 0.2, 1),
        ]);
        let apps = [
            r"shell:AppsFolder\Old",
            r"shell:AppsFolder\once",
            r"shell:AppsFolder\Daily",
            "never",
        ];
        let found = suggest(&apps, &habits, &Known::default(), |_| 0.0, NOW);
        assert_eq!(found, [(2, Reason::Usual), (1, Reason::Recent)]);
    }

    #[test]
    fn an_app_is_new_until_it_is_opened() {
        let mut known = Known::default();
        assert!(known.update(&listed(&["a", "b"]), NOW - DAY));
        assert!(!known.is_new("a", None, NOW));
        assert!(!known.update(&listed(&["a", "b"]), NOW));
        assert!(known.update(&listed(&["a", "c", "Uninstall c"]), NOW));
        assert!(known.is_new("c", None, NOW));
        assert!(!known.is_new("Uninstall c", None, NOW));
        assert!(!known.is_new("c", Some(NOW), NOW + 5));
        assert!(!known.is_new("c", None, NOW + NEW_FOR));
        // Al volver a instalarla, es nueva otra vez.
        assert!(known.update(&listed(&["a", "b", "c"]), NOW));
        assert!(known.is_new("b", None, NOW));
        assert!(!known.update(&[], NOW));
    }

    #[test]
    fn marks_survive_a_round_trip() {
        let known = Known::parse("5\tuna\nroto\n0\tdos");
        assert_eq!(known.since.len(), 2);
        assert_eq!(known.since["una"], 5);
    }
}
