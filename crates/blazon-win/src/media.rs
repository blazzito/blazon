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
    core::Result,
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
    manager_token: i64,
    /// Sesión seguida y sus avisos de contenido y de reproducción.
    session: Option<(Session, i64, i64)>,
    /// La aplicación actual es otra y aún no se la sigue.
    switched: Arc<AtomicBool>,
    changed: Changed,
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
        Ok(Self {
            manager_token: manager.CurrentSessionChanged(&switch)?,
            manager,
            session: None,
            switched,
            changed,
            last: None,
        })
    }

    pub fn read(&mut self) -> Option<Media> {
        if self.switched.swap(false, Ordering::AcqRel) {
            self.leave();
            self.session = self.enter().ok();
        }
        let session = self.session.as_ref().map(|(session, ..)| session);
        self.last = session.and_then(|session| read(session, self.last.as_ref()));
        self.last.clone()
    }

    fn enter(&self) -> Result<(Session, i64, i64)> {
        let session = self.manager.GetCurrentSession()?;
        let (content, playback) = (Arc::clone(&self.changed), Arc::clone(&self.changed));
        let content = session.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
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
        let _ = self.manager.RemoveCurrentSessionChanged(self.manager_token);
    }
}

/// `previous` evita decodificar otra vez la misma carátula.
fn read(session: &Session, previous: Option<&Media>) -> Option<Media> {
    let properties = session.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
    let title = properties.Title().ok()?.to_string_lossy();
    let artist = properties.Artist().ok()?.to_string_lossy();
    let playing = session
        .GetPlaybackInfo()
        .and_then(|info| info.PlaybackStatus())
        .is_ok_and(|status| status == Status::Playing);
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
    })
}

pub fn send(command: MediaCommand) {
    let session = Manager::RequestAsync()
        .and_then(|request| request.join())
        .and_then(|manager| manager.GetCurrentSession());
    let Ok(session) = session else { return };
    let request = match command {
        MediaCommand::Previous => session.TrySkipPreviousAsync(),
        MediaCommand::Toggle => session.TryTogglePlayPauseAsync(),
        MediaCommand::Next => session.TrySkipNextAsync(),
    };
    let _ = request.and_then(|request| request.join());
}
