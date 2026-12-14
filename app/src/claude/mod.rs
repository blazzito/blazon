//! Claude en el notch: preguntas rápidas y lo que pide Claude Code.

pub mod chat;
pub mod connect;
pub mod hook;

use std::sync::mpsc::{Receiver, channel};

use blazon_win::pipe::{self, Caller, Heard};

use crate::events::{self, Source};
use chat::{Chat, Talk};
use hook::{Ask, Choice, Finished, Told};

/// Las sesiones terminadas que se recuerdan.
const MAX_FINISHED: usize = 3;

/// Lo que se enseña.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    /// La primera es la que se puede contestar.
    pub asks: Vec<Ask>,
    pub finished: Vec<Finished>,
    pub talk: Talk,
    /// Hay algo que no se ha visto: una respuesta o una sesión terminada.
    pub news: bool,
}

pub struct Claude {
    pub view: View,
    chat: Chat,
    callers: Vec<Caller>,
    heard: Receiver<Heard>,
}

impl Claude {
    /// Empieza a escuchar a Claude Code.
    pub fn new() -> Self {
        let (sender, heard) = channel();
        let signal = events::signal(Source::Claude);
        pipe::serve(hook::PIPE, move |news| {
            if sender.send(news).is_ok() {
                signal.send();
            }
        });
        Self {
            view: View::default(),
            chat: Chat::new(),
            callers: Vec::new(),
            heard,
        }
    }

    /// Recoge lo que ha llegado. Devuelve si hay una petición nueva. Sin
    /// `listening` nadie la vería: se deja para Claude Code.
    pub fn receive(&mut self, listening: bool) -> bool {
        let mut asked = false;
        for heard in self.heard.try_iter().collect::<Vec<_>>() {
            match heard {
                Heard::Gone(id) => self.drop_ask(id),
                Heard::Asked(_) if !listening => {}
                Heard::Asked(caller) => match hook::parse(caller.id, &caller.text) {
                    Some(Told::Ask(ask)) => {
                        self.view.asks.push(ask);
                        self.callers.push(caller);
                        asked = true;
                    }
                    Some(Told::Finished(finished)) => {
                        let known = &mut self.view.finished;
                        known.retain(|old| old.session != finished.session);
                        known.insert(0, finished);
                        known.truncate(MAX_FINISHED);
                        self.view.news = true;
                    }
                    None => {}
                },
            }
        }
        if self.chat.receive() {
            self.view.news = true;
        }
        self.view.talk = self.chat.talk.clone();
        asked
    }

    /// Contesta a la primera petición.
    pub fn answer(&mut self, choice: Choice) {
        let Some(ask) = self.view.asks.first() else {
            return;
        };
        let (id, text) = (ask.id, hook::answer(ask, choice));
        if let Some(index) = self.callers.iter().position(|caller| caller.id == id) {
            self.callers.remove(index).answer(text);
        }
        self.drop_ask(id);
    }

    fn drop_ask(&mut self, id: u64) {
        self.view.asks.retain(|ask| ask.id != id);
        self.callers.retain(|caller| caller.id != id);
    }

    pub fn ask(&mut self, question: String, model: &str) {
        self.chat.ask(question, model);
        self.view.talk = self.chat.talk.clone();
    }

    pub fn restart(&mut self) {
        self.chat.restart();
        self.view.talk = Talk::default();
    }
}
