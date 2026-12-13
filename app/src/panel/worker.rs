//! Consultas lentas de un panel, en un hilo que vive lo que el panel.

use std::{
    sync::mpsc::{Receiver, Sender, channel},
    thread,
};

use blazon_win::{
    media::{self, Media},
    wireless::{self, Wireless},
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};

use crate::events::{self, Source};

pub enum Request {
    Media,
    Wireless,
    Do(Box<dyn FnOnce() + Send>),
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
    pub fn new() -> Self {
        let (requests, pending) = channel();
        let (answers, replies) = channel();
        let signal = events::signal(Source::Panel);
        // Termina cuando se suelta `requests`.
        thread::spawn(move || {
            // SAFETY: COM se inicia y se cierra en este hilo.
            let started = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
            let mut last: Option<Media> = None;
            for request in pending {
                let reply = match request {
                    Request::Do(work) => {
                        work();
                        continue;
                    }
                    Request::Media => {
                        last = media::read(last.as_ref());
                        Reply::Media(last.clone())
                    }
                    Request::Wireless => Reply::Wireless(wireless::read()),
                };
                if answers.send(reply).is_err() {
                    break;
                }
                signal.send();
            }
            drop(last);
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
