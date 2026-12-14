//! Los módulos de una barra. Cada uno convierte el estado en elementos, sin
//! saber en qué borde está la barra ni cómo se dibujan.

use blazon_config::Module;
use std::sync::Arc;

use blazon_win::{
    apps::Icon,
    network::Network,
    tray::{Key, TrayIcon},
    volume::Level,
};

use crate::state::{Mark, Scope, State};

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub content: Content,
    pub action: Action,
    /// Resaltado permanente, como el de la aplicación activa.
    pub active: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    /// Símbolo de la fuente de iconos de Windows.
    Glyph(char),
    Warning,
    Clock,
    App {
        app: String,
        windows: usize,
        flashing: bool,
        mark: Option<Mark>,
    },
    /// Un icono de la bandeja.
    Image(Option<Arc<Icon>>),
    /// Un escritorio virtual.
    Dot,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Launcher,
    Desktop(usize),
    /// La vista previa de todos.
    Desktops,
    App(String),
    Tray,
    /// Un icono de la bandeja que está siempre a la vista.
    Icon(Key),
    Network,
    Volume,
    Clock,
    Session,
    EditConfig,
    /// Hay una versión nueva.
    Update,
}

/// `scope` elige las aplicaciones que se muestran.
pub fn items(module: Module, state: &State, scope: Scope) -> Vec<Item> {
    match module {
        Module::Launcher => vec![glyph('\u{E71D}', Action::Launcher)],
        Module::Workspaces => workspaces(state),
        Module::Tasks => tasks(state, scope),
        Module::Tray => tray(state),
        Module::Network => vec![glyph(network_glyph(state.network), Action::Network)],
        Module::Volume => vec![glyph(volume_glyph(state.volume), Action::Volume)],
        Module::Clock => vec![Item {
            content: Content::Clock,
            action: Action::Clock,
            active: false,
        }],
        Module::Session => vec![glyph('\u{E7E8}', Action::Session)],
    }
}

/// Aviso de que algo falla en `config.toml`; pulsarlo abre el archivo.
pub fn warning() -> Item {
    Item {
        content: Content::Warning,
        action: Action::EditConfig,
        active: false,
    }
}

pub fn update() -> Item {
    Item {
        active: true,
        ..glyph('\u{E896}', Action::Update)
    }
}

fn workspaces(state: &State) -> Vec<Item> {
    // Con uno solo no hay nada que señalar.
    let count = Some(state.desktops.count).filter(|&count| count > 1);
    (0..count.unwrap_or(0))
        .map(|index| Item {
            content: Content::Dot,
            action: Action::Desktop(index),
            active: index == state.desktops.current,
        })
        .chain([glyph('\u{E7C4}', Action::Desktops)])
        .collect()
}

/// La flecha y, como en Windows, los que el usuario ha sacado de ella.
fn tray(state: &State) -> Vec<Item> {
    let image = |icon: &TrayIcon| Item {
        content: Content::Image(icon.image.clone()),
        action: Action::Icon(icon.key.clone()),
        active: false,
    };
    let promoted = state.tray.iter().filter(|icon| icon.promoted);
    [glyph('\u{E70E}', Action::Tray)]
        .into_iter()
        .chain(promoted.map(image))
        .collect()
}

fn tasks(state: &State, scope: Scope) -> Vec<Item> {
    state
        .tiles(scope)
        .into_iter()
        .map(|tile| Item {
            active: tile.windows.iter().any(|window| window.active),
            content: Content::App {
                app: tile.app.to_owned(),
                windows: tile.windows.len(),
                mark: state.mark(&tile),
                flashing: tile
                    .windows
                    .iter()
                    .any(|window| state.flashing.contains(&window.hwnd)),
            },
            action: Action::App(tile.app.to_owned()),
        })
        .collect()
}

const fn network_glyph(network: Network) -> char {
    match network {
        Network::Offline => '\u{F384}',
        Network::Wifi => '\u{E701}',
        Network::Wired => '\u{E839}',
    }
}

pub fn volume_glyph(level: Option<Level>) -> char {
    match level {
        None => '\u{E74F}',
        Some(level) if level.muted => '\u{E74F}',
        Some(level) => match level.percent {
            0 => '\u{E992}',
            1..=33 => '\u{E993}',
            34..=66 => '\u{E994}',
            _ => '\u{E995}',
        },
    }
}

const fn glyph(symbol: char, action: Action) -> Item {
    Item {
        content: Content::Glyph(symbol),
        action,
        active: false,
    }
}
