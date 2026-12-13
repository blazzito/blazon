//! Lo que se está reproduciendo, en cualquier aplicación.
//!
//! Son llamadas que esperan a otros procesos: se usan desde un hilo aparte.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use windows::{
    Foundation::TypedEventHandler,
    Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    },
    Win32::System::{Com::IStream, WinRT::CreateStreamOverRandomAccessStream},
    core::{HSTRING, Result},
};

use crate::{appearance, apps::Icon};

/// Lado de la carátula, en píxeles.
const COVER: u32 = 256;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Media {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub cover: Option<Icon>,
    /// Cuál es de todas las aplicaciones que reproducen algo, y cuántas hay.
    pub place: (usize, usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaCommand {
    Previous,
    Toggle,
    Next,
}

type Changed = Arc<dyn Fn() + Send + Sync>;

/// Sigue a la aplicación que esté reproduciendo.
pub struct Player {
    manager: Manager,
    manager_tokens: (i64, i64),
    /// Sesión seguida y sus avisos de contenido y de reproducción.
    session: Option<(Session, i64, i64)>,
    /// La aplicación actual es otra y aún no se la sigue.
    switched: Arc<AtomicBool>,
    /// Ha cambiado lo que suena, no solo si está en pausa.
    content: Arc<AtomicBool>,
    changed: Changed,
    /// La que se ha elegido a mano. Sin ella, la que diga Windows.
    chosen: Option<HSTRING>,
    last: Option<Media>,
}

impl Player {
    /// Llama a `changed` desde otro hilo cuando hay que volver a leer.
    pub fn follow(changed: impl Fn() + Send + Sync + 'static) -> Result<Self> {
        let changed: Changed = Arc::new(changed);
        let switched = Arc::new(AtomicBool::new(true));
        let manager = Manager::RequestAsync()?.join()?;
        let (flag, notify) = (Arc::clone(&switched), Arc::clone(&changed));
        let switch = TypedEventHandler::new(move |_, _| {
            flag.store(true, Ordering::Release);
            notify();
            Ok(())
        });
        let (flag, notify) = (Arc::clone(&switched), Arc::clone(&changed));
        let list = TypedEventHandler::new(move |_, _| {
            flag.store(true, Ordering::Release);
            notify();
            Ok(())
        });
        Ok(Self {
            manager_tokens: (
                manager.CurrentSessionChanged(&switch)?,
                manager.SessionsChanged(&list)?,
            ),
            manager,
            session: None,
            switched,
            content: Arc::default(),
            changed,
            chosen: None,
            last: None,
        })
    }

    pub fn read(&mut self) -> Option<Media> {
        if self.switched.swap(false, Ordering::AcqRel) {
            self.leave();
            self.session = self.enter().ok();
            self.content.store(true, Ordering::Release);
        }
        let session = self.session.as_ref().map(|(session, ..)| session);
        // Con un vídeo, el navegador avisa varias veces por segundo: leerlo todo
        // cada vez cuesta mucho más que mirar si sigue en marcha.
        if !self.content.swap(false, Ordering::AcqRel)
            && let (Some(session), Some(last)) = (session, &mut self.last)
        {
            last.playing = is_playing(session);
            return self.last.clone();
        }
        self.last = session.and_then(|session| {
            let place = self.place(session);
            read(session, self.last.as_ref(), place)
        });
        self.last.clone()
    }

    /// Pasa a otra de las aplicaciones que reproducen algo, en círculo.
    pub fn turn(&mut self, steps: i32) {
        let sessions = self.sessions();
        let Some((current, ..)) = &self.session else {
            return;
        };
        let (place, count) = self.place(current);
        if count < 2 {
            return;
        }
        let next = (place as i32 + steps).rem_euclid(count as i32) as usize;
        self.chosen = sessions[next].SourceAppUserModelId().ok();
        self.switched.store(true, Ordering::Release);
    }

    /// La orden va a la que se está enseñando.
    pub fn send(&self, command: MediaCommand) {
        let Some((session, ..)) = &self.session else {
            return;
        };
        let request = match command {
            MediaCommand::Previous => session.TrySkipPreviousAsync(),
            MediaCommand::Toggle => session.TryTogglePlayPauseAsync(),
            MediaCommand::Next => session.TrySkipNextAsync(),
        };
        let _ = request.and_then(|request| request.join());
    }

    fn sessions(&self) -> Vec<Session> {
        let sessions = self.manager.GetSessions();
        sessions.map_or_else(|_| Vec::new(), |list| list.into_iter().collect())
    }

    fn place(&self, session: &Session) -> (usize, usize) {
        let sessions = self.sessions();
        let id = session.SourceAppUserModelId().ok();
        let at = sessions
            .iter()
            .position(|other| other.SourceAppUserModelId().ok() == id);
        (at.unwrap_or(0), sessions.len())
    }

    fn enter(&self) -> Result<(Session, i64, i64)> {
        let chosen = self.chosen.as_ref().and_then(|id| {
            let mut sessions = self.sessions().into_iter();
            sessions.find(|session| session.SourceAppUserModelId().as_ref() == Ok(id))
        });
        // Si la elegida se ha cerrado, vuelve a mandar Windows.
        let session = chosen.map_or_else(|| self.manager.GetCurrentSession(), Ok)?;
        let (content, playback) = (Arc::clone(&self.changed), Arc::clone(&self.changed));
        let flag = Arc::clone(&self.content);
        let content = session.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
            flag.store(true, Ordering::Release);
            content();
            Ok(())
        }))?;
        let playback = session.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
            playback();
            Ok(())
        }))?;
        Ok((session, content, playback))
    }

    fn leave(&mut self) {
        if let Some((session, content, playback)) = self.session.take() {
            let _ = session.RemoveMediaPropertiesChanged(content);
            let _ = session.RemovePlaybackInfoChanged(playback);
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.leave();
        let (current, list) = self.manager_tokens;
        let _ = self.manager.RemoveCurrentSessionChanged(current);
        let _ = self.manager.RemoveSessionsChanged(list);
    }
}

fn is_playing(session: &Session) -> bool {
    session
        .GetPlaybackInfo()
        .and_then(|info| info.PlaybackStatus())
        .is_ok_and(|status| status == Status::Playing)
}

/// `previous` evita decodificar otra vez la misma carátula.
fn read(session: &Session, previous: Option<&Media>, place: (usize, usize)) -> Option<Media> {
    let properties = session.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
    let title = properties.Title().ok()?.to_string_lossy();
    let artist = properties.Artist().ok()?.to_string_lossy();
    let playing = is_playing(session);
    let same = previous.filter(|old| old.title == title && old.artist == artist);
    let cover = same.and_then(|old| old.cover.clone()).or_else(|| {
        let stream = properties.Thumbnail().ok()?.OpenReadAsync().ok()?.join();
        // SAFETY: El flujo vive durante la llamada.
        let stream: IStream = unsafe { CreateStreamOverRandomAccessStream(&stream.ok()?) }.ok()?;
        appearance::thumbnail(&stream, COVER).ok()
    });
    (!title.is_empty()).then_some(Media {
        title,
        artist,
        playing,
        cover,
        place,
    })
}
