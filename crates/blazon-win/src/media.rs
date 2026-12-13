//! Lo que se está reproduciendo, en cualquier aplicación.
//!
//! Son llamadas que esperan a otros procesos: se usan desde un hilo aparte.

use windows::{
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
const COVER: u32 = 128;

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

/// `previous` evita decodificar otra vez la misma carátula.
pub fn read(previous: Option<&Media>) -> Option<Media> {
    let session = session().ok()?;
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
    let Ok(session) = session() else { return };
    let request = match command {
        MediaCommand::Previous => session.TrySkipPreviousAsync(),
        MediaCommand::Toggle => session.TryTogglePlayPauseAsync(),
        MediaCommand::Next => session.TrySkipNextAsync(),
    };
    let _ = request.and_then(|request| request.join());
}

fn session() -> Result<Session> {
    Manager::RequestAsync()?.join()?.GetCurrentSession()
}
