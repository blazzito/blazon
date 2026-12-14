//! El notch: una pieza en el centro del borde superior. Recogido enseña la
//! hora, lo que suena y los avisos pendientes; con el puntero encima se abre y
//! da acceso a la reproducción, a una repisa de archivos y a una nota.
//!
//! Solo lo despiertan el ratón y los avisos de Windows.

mod face;
mod talk;

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
};

use anyhow::Result;
use blazon_config::{Notch as Saved, Seen, load_notch, save_notch};
use blazon_core::Rect;
use blazon_win::{
    apps,
    badges::Badge,
    clipboard,
    drag::{self, Stowed},
    media::Media,
    monitors::Monitor,
};
use windows::Win32::{
    Foundation::{HINSTANCE, HWND},
    UI::Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_ESCAPE},
};

use crate::{
    claude::{self, Claude},
    events::{Button, Key, Source},
    log,
    render::Gpu,
    state::State,
    worker::{Reply, Request, Worker},
};
use face::{Face, Spot, Tab};

/// Los que caben en la repisa; al pasarse salen los más antiguos.
const MAX_FILES: usize = 15;

/// Lo que tiene que hacer el shell tras un clic.
pub enum Outcome {
    Done,
    /// Abrir un archivo.
    Open(String),
    /// Traer al frente una aplicación, o abrirla.
    App(String),
    Calendar,
    /// Enseñar el menú, quizá sobre ese archivo.
    Menu(Option<usize>),
}

/// Avisos pendientes de una aplicación.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unread {
    /// Como la llama Windows en sus notificaciones.
    pub id: String,
    pub app: String,
    pub name: String,
    pub count: u32,
}

/// Lo que se enseña.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Content {
    pub media: Option<Media>,
    pub unread: Vec<Unread>,
    pub files: Vec<String>,
    pub note: String,
    pub claude: claude::View,
    /// Pregunta a medio escribir.
    pub draft: String,
}

/// AUMID → identidad abrible y nombre, si la aplicación está instalada.
type Known = HashMap<String, Option<(String, String)>>;

pub struct Notch {
    face: Option<Face>,
    claude: Claude,
    /// Modelo de las preguntas rápidas.
    model: String,
    content: Content,
    enabled: bool,
    /// El archivo no se entiende: no se escribe encima.
    broken: bool,
    folder: PathBuf,
    worker: Option<Worker>,
    known: Known,
    /// Lo que ya se ha limpiado. Windows lo conserva en su centro.
    seen: BTreeMap<String, Seen>,
}

impl Notch {
    /// Falta [`Notch::build`] para que se vea.
    pub fn new(folder: &Path) -> Self {
        let mut notch = Self {
            face: None,
            claude: Claude::new(),
            model: String::new(),
            content: Content::default(),
            enabled: false,
            broken: false,
            folder: folder.to_owned(),
            worker: None,
            known: HashMap::new(),
            seen: BTreeMap::new(),
        };
        notch.reload();
        notch
    }

    /// Lee el archivo. Devuelve si hay que volver a crearlo.
    pub fn reload(&mut self) -> bool {
        match load_notch(&self.folder) {
            Ok(saved) => {
                self.broken = false;
                self.content.files = saved.files;
                self.seen = saved.seen;
                self.model = saved.claude_model;
                // Lo que se está escribiendo aún no está en el archivo.
                if !self.is_writing() {
                    self.content.note = saved.note;
                }
                std::mem::replace(&mut self.enabled, saved.enabled) != saved.enabled
            }
            Err(error) => {
                if !self.broken {
                    log(&error);
                }
                self.broken = true;
                false
            }
        }
    }

    pub const fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Falta volver a crearlo.
    pub fn enable(&mut self, enabled: bool) {
        self.enabled = enabled;
        self.save();
    }

    /// En ese monitor, con el alto de la barra que tenga arriba. `lined`: esa
    /// barra acaba en una línea.
    pub fn build(
        &mut self,
        gpu: &Gpu,
        instance: HINSTANCE,
        place: Option<(Monitor, Option<i32>)>,
        lined: bool,
    ) -> Result<()> {
        self.clear();
        let Some((monitor, strip)) = place.filter(|_| self.enabled) else {
            self.worker = None;
            return Ok(());
        };
        self.face = Some(Face::new(gpu, instance, monitor, strip, lined)?);
        if self.worker.is_none() {
            let mut worker = Worker::new(Source::Notch);
            worker.refresh(Request::Media);
            self.worker = Some(worker);
        }
        Ok(())
    }

    /// Quita la ventana y guarda lo que se estuviera escribiendo.
    pub fn clear(&mut self) {
        self.stop_writing();
        self.face = None;
    }

    pub fn has(&self, hwnd: HWND) -> bool {
        self.face.as_ref().is_some_and(|face| face.hwnd() == hwnd)
    }

    pub fn monitor(&self) -> Option<Monitor> {
        self.face.as_ref().map(Face::monitor)
    }

    pub fn area(&self) -> Option<Rect> {
        self.face.as_ref().map(Face::area)
    }

    /// Hay algo a pantalla completa en su monitor, o ya no. También lo devuelve
    /// a su sitio, por encima de las barras.
    pub fn set_covered(&mut self, covered: bool) -> Result<()> {
        self.face
            .as_mut()
            .map_or(Ok(()), |face| face.set_covered(covered))
    }

    /// Hay que dibujarlo otra vez, por ejemplo porque ha llegado un icono.
    pub fn touch(&mut self) {
        if let Some(face) = &mut self.face {
            face.touch();
        }
    }

    /// Lo dibuja si ha cambiado algo.
    pub fn refresh(&mut self, gpu: &Gpu, state: &State) -> Result<()> {
        let Some(face) = &mut self.face else {
            return Ok(());
        };
        if face.shows(Tab::Claude) {
            self.claude.view.news = false;
        }
        self.content.claude = self.claude.view.clone();
        face.refresh(gpu, state, &self.content)
    }

    /// Claude ha dicho algo. Si Claude Code pide permiso, se abre.
    pub fn hear(&mut self, gpu: &Gpu, state: &State) -> Result<()> {
        let asked = self.claude.receive(self.face.is_some());
        self.content.claude = self.claude.view.clone();
        match &mut self.face {
            Some(face) if asked => face.summon(gpu, state, &self.content),
            _ => Ok(()),
        }
    }

    /// Windows ha cambiado los avisos pendientes.
    pub fn count(&mut self, state: &State) {
        if settle(&mut self.seen, state) {
            self.save();
        }
        self.recount(state);
    }

    pub fn recount(&mut self, state: &State) {
        self.content.unread = unread(&mut self.known, &self.seen, state);
    }

    pub const fn has_alerts(&self) -> bool {
        !self.content.unread.is_empty()
    }

    /// Da por vistos los avisos de una aplicación, o todos.
    pub fn clear_alerts(&mut self, state: &State, index: Option<usize>) {
        for (at, unread) in self.content.unread.iter().enumerate() {
            if index.is_some_and(|index| index != at) {
                continue;
            }
            let last = times(state, &unread.id).first();
            let seen = Seen {
                until: last.copied().unwrap_or_default(),
                badge: badge(state, &unread.id).unwrap_or_default(),
            };
            self.seen.insert(unread.id.clone(), seen);
        }
        self.save();
        self.recount(state);
    }

    /// Recoge lo que suena.
    pub fn receive(&mut self) {
        let replies = self.worker.as_mut().map(Worker::receive);
        for reply in replies.into_iter().flatten() {
            if let Reply::Media(media) = reply {
                self.content.media = media;
            }
        }
    }

    /// Atiende a lo que se arrastra por encima.
    pub fn stow(&mut self, gpu: &Gpu, state: &State) -> Result<()> {
        for stowed in drag::take_stowed() {
            let Some(face) = &mut self.face else {
                continue;
            };
            match stowed {
                Stowed::Over => face.receive_drag(gpu, state, &self.content)?,
                Stowed::Left => face.end_drag(),
                Stowed::Files(files) => {
                    face.end_drag();
                    let shelf = &mut self.content.files;
                    shelf.retain(|old| !files.contains(old));
                    shelf.extend(files);
                    let extra = shelf.len().saturating_sub(MAX_FILES);
                    shelf.drain(..extra);
                    self.save();
                }
            }
        }
        Ok(())
    }

    pub fn tick(&mut self, gpu: &Gpu, state: &State) -> Result<()> {
        let Some(face) = &mut self.face else {
            return Ok(());
        };
        face.tick(gpu, state, &self.content)
    }

    pub fn pointer(&mut self, gpu: &Gpu, state: &State, at: Option<(i32, i32)>) -> Result<()> {
        let Some(face) = &mut self.face else {
            return Ok(());
        };
        let Some(index) = face.pointer(gpu, state, &self.content, at)? else {
            return Ok(());
        };
        let Some(path) = self.content.files.get(index).cloned() else {
            return Ok(());
        };
        // No vuelve hasta que se suelta, dentro o fuera de Blazon.
        match drag::offer(face.hwnd(), std::slice::from_ref(&path)) {
            // Ya está en otro sitio. Si ha vuelto a la repisa, espera en
            // `take_stowed`.
            Ok(true) => {
                self.content.files.retain(|old| *old != path);
                self.save();
            }
            Ok(false) => {}
            Err(error) => log(&format!("no se pudo arrastrar: {error}")),
        }
        if let Some(face) = &mut self.face {
            face.end_drag();
        }
        Ok(())
    }

    pub fn press(&mut self, x: i32, y: i32) {
        if let Some(face) = &mut self.face {
            face.press(x, y);
        }
    }

    /// Con la rueda se limpian todos los avisos.
    pub fn click(
        &mut self,
        gpu: &Gpu,
        state: &State,
        button: Button,
        (x, y): (i32, i32),
    ) -> Outcome {
        let Some(face) = &mut self.face else {
            return Outcome::Done;
        };
        let spot = face.release(x, y);
        match (button, spot) {
            (Button::Right, Some(Spot::File(index))) => return Outcome::Menu(Some(index)),
            (Button::Middle, _) => self.clear_alerts(state, None),
            (Button::Right, _) => return Outcome::Menu(None),
            (Button::Left, Some(spot)) => match spot {
                Spot::Tab(tab) => {
                    face.show(tab);
                    self.stop_writing();
                }
                Spot::Clock => return Outcome::Calendar,
                Spot::App(index) => {
                    if let Some(unread) = self.content.unread.get(index) {
                        let app = unread.app.clone();
                        self.clear_alerts(state, Some(index));
                        return Outcome::App(app);
                    }
                }
                Spot::File(index) => {
                    if let Some(path) = self.content.files.get(index) {
                        return Outcome::Open(path.clone());
                    }
                }
                Spot::Media(command) => self.media(Request::MediaCommand(command)),
                Spot::Note => face.write(gpu, &self.content.note, (x, y)),
                Spot::Question => face.write(gpu, &self.content.draft, (x, y)),
                Spot::Choice(choice) if face.is_settled() => self.claude.answer(choice),
                // Acaba de aparecer bajo el puntero: ese clic era para otra cosa.
                Spot::Choice(_) => {}
                Spot::Copy => {
                    if let Err(error) = clipboard::set(face.hwnd(), &self.claude.view.talk.answer) {
                        log(&format!("no se pudo copiar: {error}"));
                    }
                }
                Spot::Restart => self.claude.restart(),
            },
            _ => {}
        }
        Outcome::Done
    }

    fn media(&mut self, order: Request) {
        if let Some(worker) = &mut self.worker {
            worker.media(order);
        }
    }

    /// Sobre lo que suena, pasa a otra aplicación; en lo que no cabe lo mueve, y
    /// en lo demás cambia de pestaña.
    pub fn wheel(&mut self, notches: i32) {
        let Some(face) = &mut self.face else { return };
        if face.is_over_media() && self.content.media.is_some() {
            self.media(Request::MediaTurn(-notches));
        } else if !face.scroll(notches) && face.turn(-notches) {
            self.stop_writing();
        }
    }

    pub fn is_writing(&self) -> bool {
        self.face.as_ref().is_some_and(Face::is_writing)
    }

    pub fn text(&mut self, letter: char) {
        if let Some(face) = &mut self.face {
            face.text(letter);
        }
    }

    pub fn key(&mut self, gpu: &Gpu, key: Key) {
        if VIRTUAL_KEY(key.code) == VK_ESCAPE {
            self.stop_writing();
        } else if let Some(face) = &mut self.face {
            let question = face.key(gpu, key);
            if let Some(question) = question {
                self.claude.ask(question, &self.model);
            }
        }
    }

    /// Ha perdido el foco.
    pub fn dismiss(&mut self) {
        self.stop_writing();
        if let Some(face) = &mut self.face {
            face.leave();
        }
    }

    fn stop_writing(&mut self) {
        let written = self.face.as_mut().and_then(Face::stop_writing);
        match written {
            Some((Tab::Claude, draft)) => self.content.draft = draft,
            Some((_, note)) if note != self.content.note => {
                self.content.note = note;
                self.save();
            }
            _ => {}
        }
    }

    /// Saca un archivo de la repisa, o todos. No los borra.
    pub fn forget(&mut self, index: Option<usize>) {
        match index {
            Some(index) if index < self.content.files.len() => {
                self.content.files.remove(index);
            }
            Some(_) => {}
            None => self.content.files.clear(),
        }
        self.save();
    }

    pub fn files(&self) -> &[String] {
        &self.content.files
    }

    fn save(&self) {
        if self.broken {
            log("notch.toml tiene un error: no se guardan los cambios");
            return;
        }
        let saved = Saved {
            enabled: self.enabled,
            note: self.content.note.clone(),
            files: self.content.files.clone(),
            claude_model: self.model.clone(),
            seen: self.seen.clone(),
        };
        if let Err(error) = save_notch(&self.folder, &saved) {
            log(&format!("no se pudo guardar el notch: {error}"));
        }
    }
}

/// El número que pone la propia aplicación en su icono.
fn badge(state: &State, id: &str) -> Option<u32> {
    match state.badges.get(id) {
        Some(Badge::Count(count)) => Some(*count),
        _ => None,
    }
}

/// Cuándo llegaron sus notificaciones, de la más nueva a la más antigua.
fn times<'a>(state: &'a State, id: &str) -> &'a [i64] {
    let mut apps = state.unread.iter();
    apps.find(|(other, _)| other == id)
        .map_or(&[], |(_, times)| times)
}

/// Si una aplicación baja su número es que se han leído: lo que suba después es
/// nuevo. Devuelve si ha cambiado algo.
fn settle(seen: &mut BTreeMap<String, Seen>, state: &State) -> bool {
    let before = seen.clone();
    seen.retain(|id, seen| {
        seen.badge = seen.badge.min(badge(state, id).unwrap_or_default());
        seen.badge > 0 || !times(state, id).is_empty()
    });
    *seen != before
}

/// Las aplicaciones con avisos sin limpiar, la última que avisó primero. Si la
/// propia aplicación dice cuántos tiene, vale su número.
fn unread(known: &mut Known, seen: &BTreeMap<String, Seen>, state: &State) -> Vec<Unread> {
    // Al final, las que solo ponen el número en su icono.
    let mut quiet: Vec<&String> = state
        .badges
        .keys()
        .filter(|id| times(state, id).is_empty())
        .collect();
    quiet.sort_unstable();
    let noisy = state.unread.iter().map(|(id, _)| id);
    noisy
        .chain(quiet)
        .filter_map(|id| {
            let seen = seen.get(id).copied().unwrap_or_default();
            let count = match badge(state, id) {
                Some(count) => count.saturating_sub(seen.badge),
                None => {
                    let times = times(state, id).iter();
                    times.filter(|time| **time > seen.until).count() as u32
                }
            };
            if count == 0 {
                return None;
            }
            let found = known.entry(id.clone()).or_insert_with_key(|id| {
                let app = apps::installed(id)?;
                let name = apps::name(&app);
                Some((app, name))
            });
            let (app, name) = found.clone()?;
            Some(Unread {
                id: id.clone(),
                app,
                name,
                count,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::tests::state;

    fn counts(seen: &BTreeMap<String, Seen>, state: &State) -> Vec<(String, u32)> {
        let mut known: Known = ["chat", "mail", "shop"]
            .map(|name| (name.to_owned(), Some((name.to_owned(), name.to_owned()))))
            .into();
        known.insert("gone".into(), None);
        let found = unread(&mut known, seen, state).into_iter();
        found.map(|unread| (unread.app, unread.count)).collect()
    }

    fn named<const N: usize>(wanted: [(&str, u32); N]) -> Vec<(String, u32)> {
        wanted.map(|(app, count)| (app.to_owned(), count)).into()
    }

    #[test]
    fn the_number_of_the_app_wins() {
        let mut state = state(&[]);
        state.unread = vec![
            ("mail".into(), vec![9, 8]),
            ("gone".into(), vec![7]),
            ("chat".into(), vec![6]),
        ];
        state.badges = [
            ("chat".to_owned(), Badge::Count(3)),
            ("shop".to_owned(), Badge::Count(1)),
        ]
        .into();
        let wanted = named([("mail", 2), ("chat", 3), ("shop", 1)]);
        assert_eq!(counts(&BTreeMap::new(), &state), wanted);
    }

    #[test]
    fn only_counts_what_came_after_clearing() {
        let mut state = state(&[]);
        let mut seen: BTreeMap<String, Seen> = [
            ("mail".to_owned(), Seen { until: 8, badge: 0 }),
            ("chat".to_owned(), Seen { until: 0, badge: 3 }),
        ]
        .into();
        state.unread = vec![("mail".into(), vec![8, 5])];
        state.badges = [("chat".to_owned(), Badge::Count(3))].into();
        assert!(!settle(&mut seen, &state));
        assert_eq!(counts(&seen, &state), []);

        // Windows tira la más antigua al llegar otra: son las mismas, pero hay
        // una nueva. Y en el chat se ha leído todo menos uno.
        state.unread = vec![("mail".into(), vec![9, 8])];
        state.badges = [("chat".to_owned(), Badge::Count(1))].into();
        assert!(settle(&mut seen, &state));
        assert_eq!(counts(&seen, &state), named([("mail", 1)]));

        state.badges = [("chat".to_owned(), Badge::Count(2))].into();
        assert!(!settle(&mut seen, &state));
        assert_eq!(counts(&seen, &state), named([("mail", 1), ("chat", 1)]));
    }
}
