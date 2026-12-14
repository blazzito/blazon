//! Iconos de aplicaciones, cargados en otro hilo: el shell de Windows puede
//! tardar decenas de milisegundos con cada uno, o más si está en la red.

use std::{
    cell::RefCell,
    collections::HashMap,
    sync::mpsc::{Receiver, Sender, channel},
    thread,
};

use anyhow::Result;
use blazon_win::apps::{self, Icon};
use windows::Win32::{
    Graphics::Direct2D::ID2D1Bitmap1,
    System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
};

use crate::events::{self, Source};

/// Aplicación y lado en píxeles.
type Key = (String, i32);

enum Slot {
    Loading,
    Loaded(Icon),
    Ready(ID2D1Bitmap1),
    Missing,
}

pub enum Lookup {
    Ready(ID2D1Bitmap1),
    /// Cuando llegue habrá un aviso [`Source::Icons`].
    Loading,
    Missing,
}

pub struct Icons {
    slots: RefCell<HashMap<Key, Slot>>,
    requests: Sender<Key>,
    results: Receiver<(Key, Option<Icon>)>,
}

impl Icons {
    pub fn new() -> Self {
        let (requests, pending) = channel::<Key>();
        let (finished, results) = channel();
        let signal = events::signal(Source::Icons);
        // El hilo termina cuando se suelta `requests`.
        thread::spawn(move || {
            // SAFETY: COM se inicia y se cierra en este hilo.
            let started = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
            let mut waiting: Vec<Key> = Vec::new();
            // Primero los últimos pedidos, que son los que se están viendo.
            while let Some(key) = {
                waiting.extend(pending.try_iter());
                waiting.pop().or_else(|| pending.recv().ok())
            } {
                let icon = apps::icon(&key.0, key.1.max(1) as u32);
                if finished.send((key, icon)).is_err() {
                    break;
                }
                signal.send();
            }
            if started {
                // SAFETY: Cierra lo iniciado arriba.
                unsafe { CoUninitialize() };
            }
        });
        Self {
            slots: RefCell::default(),
            requests,
            results,
        }
    }

    /// Recoge los iconos terminados. Devuelve si hay alguno nuevo.
    pub fn receive(&self) -> bool {
        let mut slots = self.slots.borrow_mut();
        let mut any = false;
        for (key, icon) in self.results.try_iter() {
            slots.insert(key, icon.map_or(Slot::Missing, Slot::Loaded));
            any = true;
        }
        any
    }

    /// Su icono ha cambiado: se pedirá otra vez.
    pub fn forget(&self, app: &str) {
        self.slots.borrow_mut().retain(|(known, _), _| known != app);
    }

    /// `upload` lleva los píxeles a la superficie la primera vez que se usan.
    pub fn get(
        &self,
        app: &str,
        size: i32,
        upload: impl FnOnce(&Icon) -> Result<ID2D1Bitmap1>,
    ) -> Result<Lookup> {
        let mut slots = self.slots.borrow_mut();
        let slot = slots.entry((app.to_owned(), size)).or_insert_with(|| {
            // Si el hilo hubiera muerto, se queda sin icono.
            match self.requests.send((app.to_owned(), size)) {
                Ok(()) => Slot::Loading,
                Err(_) => Slot::Missing,
            }
        });
        if let Slot::Loaded(icon) = slot {
            *slot = Slot::Ready(upload(icon)?);
        }
        Ok(match slot {
            Slot::Ready(bitmap) => Lookup::Ready(bitmap.clone()),
            Slot::Loading | Slot::Loaded(_) => Lookup::Loading,
            Slot::Missing => Lookup::Missing,
        })
    }
}
