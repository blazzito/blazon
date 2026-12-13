//! Consultas lentas de paneles y widgets, en un hilo que vive lo que ellos.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
    thread,
    time::Duration,
};

use blazon_win::{
    media::{Media, MediaCommand, Player},
    wireless::{self, Wireless},
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};

use crate::events::{self, Source};

/// Algunos reproductores avisan varias veces por segundo sin que cambie nada.
const MEDIA_SETTLE: Duration = Duration::from_millis(400);

pub enum Request {
    /// Después de la primera, llegan solas cuando algo cambia.
    Media,
    /// Aviso del reproductor. Solo se responde si de verdad hay algo nuevo.
    MediaChanged,
    /// Una orden para lo que se está enseñando.
    MediaCommand(MediaCommand),
    /// Enseñar otra de las aplicaciones que reproducen algo.
    MediaTurn(i32),
    Wireless,
    Do(Box<dyn FnOnce() + Send>),
    Stop,
}

pub enum Reply {
    Media(Option<Media>),
    Wireless(Wireless),
}

pub struct Worker {
    requests: Sender<Request>,
    replies: Receiver<Reply>,
    /// Consultas sin respuesta: no se pide otra mientras tanto.
    waiting: usize,
}

impl Worker {
    /// `source` avisa de que hay respuestas.
    pub fn new(source: Source) -> Self {
        let (requests, pending) = channel();
        let (answers, replies) = channel();
        let again = requests.clone();
        let signal = events::signal(source);
        thread::spawn(move || {
            // SAFETY: COM se inicia y se cierra en este hilo.
            let started = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
            let mut player: Option<Player> = None;
            let mut last: Option<Media> = None;
            // Los avisos llegan en ráfagas: basta con una lectura pendiente.
            let queued = Arc::new(AtomicBool::new(false));
            for request in pending {
                let reply = match request {
                    Request::Stop => break,
                    Request::Do(work) => {
                        work();
                        continue;
                    }
                    Request::MediaChanged => {
                        thread::sleep(MEDIA_SETTLE);
                        queued.store(false, Ordering::Release);
                        let now = player.as_mut().and_then(Player::read);
                        if now == last {
                            continue;
                        }
                        last.clone_from(&now);
                        Reply::Media(now)
                    }
                    Request::MediaCommand(command) => {
                        if let Some(player) = &player {
                            player.send(command);
                        }
                        continue;
                    }
                    Request::MediaTurn(steps) => {
                        if let Some(player) = &mut player {
                            player.turn(steps);
                        }
                        continue;
                    }
                    Request::Media => {
                        queued.store(false, Ordering::Release);
                        if player.is_none() {
                            let (again, queued) = (again.clone(), Arc::clone(&queued));
                            player = Player::follow(move || {
                                if !queued.swap(true, Ordering::AcqRel) {
                                    let _ = again.send(Request::MediaChanged);
                                }
                            })
                            .ok();
                        }
                        last = player.as_mut().and_then(Player::read);
                        Reply::Media(last.clone())
                    }
                    Request::Wireless => Reply::Wireless(wireless::read()),
                };
                if answers.send(reply).is_err() {
                    break;
                }
                signal.send();
            }
            drop(player);
            if started {
                // SAFETY: Cierra lo iniciado arriba.
                unsafe { CoUninitialize() };
            }
        });
        Self {
            requests,
            replies,
            waiting: 0,
        }
    }

    /// Pide los datos otra vez, si no se están esperando ya.
    pub fn refresh(&mut self, request: Request) {
        if self.waiting == 0 && self.requests.send(request).is_ok() {
            self.waiting += 1;
        }
    }

    /// Da una orden y después lee lo que suena, para ver el resultado.
    pub fn media(&mut self, order: Request) {
        let _ = self.requests.send(order);
        if self.requests.send(Request::Media).is_ok() {
            self.waiting += 1;
        }
    }

    /// Hace `work` y después pide los datos, para ver el resultado.
    pub fn run(&mut self, work: impl FnOnce() + Send + 'static, then: Request) {
        let _ = self.requests.send(Request::Do(Box::new(work)));
        if self.requests.send(then).is_ok() {
            self.waiting += 1;
        }
    }

    pub fn receive(&mut self) -> Vec<Reply> {
        let replies: Vec<Reply> = self.replies.try_iter().collect();
        self.waiting = self.waiting.saturating_sub(replies.len());
        replies
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.requests.send(Request::Stop);
    }
}
