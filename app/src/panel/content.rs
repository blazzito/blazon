//! Qué contiene cada panel, sin saber dónde ni cómo se dibuja.

use std::array;

use blazon_config::WidgetKind;
use blazon_core::{Rect, calendar::Date};
use blazon_win::{
    desktops::Space,
    media::{Media, MediaCommand},
    mixer::{AppVolume, Output},
    system::Usage,
    tray::TrayIcon,
    volume::Level,
    wireless::{Bluetooth, Wifi, Wireless},
};

use super::controls::{Chip, Dial, Entry, Sample, Swatch};
use crate::{
    clock, modules,
    settings::{Act, Knob},
};

/// Redes y dispositivos a la vista; para lo demás están los ajustes de Windows.
const MAX_LISTED: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Sound,
    Connections,
    Calendar,
    Tray,
    /// Los escritorios virtuales.
    Desktops,
    /// Añadir y mover widgets; lo demás se hace sobre ellos.
    Widgets,
}

/// Datos de un panel abierto. Cada uno usa solo los suyos.
#[derive(Default)]
pub struct Data {
    pub level: Option<Level>,
    pub apps: Vec<AppVolume>,
    pub outputs: Vec<Output>,
    pub media: Option<Media>,
    /// `None` mientras se consulta.
    pub wireless: Option<Wireless>,
    pub usage: Usage,
    /// Meses que se ha alejado del actual.
    pub month: i32,
    pub tray: Vec<TrayIcon>,
    pub spaces: Vec<Space>,
    /// Lo que ocupan todos los monitores juntos.
    pub screen: Rect,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub title: &'static str,
    /// Tono respecto al acento, en vueltas a la rueda de color.
    pub turn: f32,
    pub switch: Option<(bool, Command)>,
    pub rows: Vec<Row>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    Media(Media),
    Slider {
        picture: Picture,
        name: String,
        percent: u32,
        muted: bool,
        target: Target,
    },
    Choice {
        symbol: char,
        name: String,
        detail: &'static str,
        active: bool,
        command: Option<Command>,
    },
    Meter {
        name: &'static str,
        detail: String,
        percent: u32,
    },
    Month(Box<Month>),
    Tray(Vec<TrayIcon>),
    Space {
        index: usize,
        name: String,
        detail: String,
        current: bool,
        /// Queda alguno si se quita.
        removable: bool,
        /// Para que la vista previa tenga su forma.
        screen: Rect,
    },
    Note(&'static str),
    Clock {
        time: String,
        date: String,
    },
    // Diseños para widgets.
    Digits {
        time: String,
        date: String,
    },
    Dial {
        time: String,
        date: String,
        minute: u32,
    },
    Sun {
        time: String,
        date: String,
    },
    Hands {
        hour: u32,
        minute: u32,
        date: String,
    },
    Arcs(Vec<Gauge>),
    Rings(Vec<Gauge>),
    Cover(Media),
    /// Texto de una nota.
    Memo {
        text: String,
        /// Píxeles lógicos.
        height: i32,
        /// En unidades UTF-16, mientras se escribe.
        caret: Option<u32>,
        selected: bool,
    },
    // Controles de los ajustes.
    Chips {
        name: &'static str,
        chips: Vec<Chip>,
        columns: i32,
    },
    Switch {
        name: &'static str,
        on: bool,
        act: Act,
    },
    Swatches(Vec<Swatch>),
    Gallery(Vec<Sample>),
    Knob(Dial),
    Field(Entry),
}

/// Los textos que se escriben en los ajustes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    ThemeName,
    Author,
    Hex,
}

/// Un tanto por ciento con su nombre.
#[derive(Clone, Debug, PartialEq)]
pub struct Gauge {
    pub name: &'static str,
    pub percent: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Month {
    pub title: String,
    pub weekdays: [String; 7],
    pub days: [Date; 42],
    /// Para apagar los días de los meses vecinos.
    pub month: u32,
    pub today: Date,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Picture {
    Symbol(char),
    App(String),
}

/// A qué se le cambia el volumen.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Master,
    App(String),
    /// No es un volumen: lo mueve la ventana de ajustes.
    Knob(Knob),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Level(Target, u32),
    Mute(Target),
    Output(String),
    Media(MediaCommand),
    Wifi(bool),
    Bluetooth(bool),
    /// Nombre del perfil.
    Connect(String),
    Disconnect,
    /// Meses que avanza; cero vuelve al actual.
    Month(i32),
    Open(&'static str),
    Notifications,
    AddWidget(WidgetKind),
    /// Pasar a ese escritorio virtual.
    Desktop(usize),
    NewDesktop,
    RemoveDesktop(usize),
    /// De la ventana de ajustes.
    Act(Act),
    /// Cierra el panel.
    Done,
}

pub fn cards(kind: Kind, data: &Data) -> Vec<Card> {
    match kind {
        Kind::Sound => sound(data),
        Kind::Connections => connections(data),
        Kind::Calendar => calendar(data),
        Kind::Tray => tray(data),
        Kind::Desktops => desktops(data),
        Kind::Widgets => widgets(),
    }
}

pub fn card(title: &'static str, turn: f32, rows: Vec<Row>) -> Card {
    Card {
        title,
        turn,
        switch: None,
        rows,
    }
}

pub fn media(playing: Option<&Media>) -> Card {
    let row = playing.map_or(Row::Note("No se está reproduciendo nada"), |media| {
        Row::Media(media.clone())
    });
    card("Reproduciendo", 0.85, vec![row])
}

fn desktops(data: &Data) -> Vec<Card> {
    let space = |(index, space): (usize, &Space)| Row::Space {
        index,
        name: space.name.clone(),
        detail: match space.windows.len() {
            0 => "Vacío".into(),
            1 => "1 ventana".into(),
            count => format!("{count} ventanas"),
        },
        current: space.current,
        removable: data.spaces.len() > 1,
        screen: data.screen,
    };
    let spaces = data.spaces.iter().enumerate().map(space);
    let new = Row::Choice {
        symbol: '\u{E710}',
        name: "Nuevo escritorio".into(),
        detail: "",
        active: false,
        command: Some(Command::NewDesktop),
    };
    vec![
        card("Escritorios", 0.0, spaces.collect()),
        card("", 0.0, vec![new]),
    ]
}

fn widgets() -> Vec<Card> {
    let kinds = [
        (WidgetKind::Clock, '\u{E823}', "Reloj"),
        (WidgetKind::Media, '\u{E8D6}', "Multimedia"),
        (WidgetKind::Note, '\u{E70B}', "Nota"),
        (WidgetKind::Calendar, '\u{E787}', "Calendario"),
        (WidgetKind::System, '\u{E9D9}', "Sistema"),
    ];
    let add = kinds.map(|(kind, symbol, name)| Row::Choice {
        symbol,
        name: name.into(),
        detail: "Añadir",
        active: false,
        command: Some(Command::AddWidget(kind)),
    });
    vec![
        card("Widgets", 0.0, add.into()),
        card(
            "",
            0.0,
            vec![
                Row::Note("Arrástralos para moverlos"),
                Row::Note("La rueda cambia su tamaño"),
                Row::Note("El clic derecho cambia su diseño"),
                Row::Choice {
                    symbol: '\u{E73E}',
                    name: "Listo".into(),
                    detail: "",
                    active: true,
                    command: Some(Command::Done),
                },
            ],
        ),
    ]
}

fn sound(data: &Data) -> Vec<Card> {
    let mut cards = Vec::new();
    if data.media.is_some() {
        cards.push(media(data.media.as_ref()));
    }
    let mut main = match data.level {
        Some(level) => vec![Row::Slider {
            picture: Picture::Symbol(modules::volume_glyph(Some(level))),
            name: "General".into(),
            percent: level.percent,
            muted: level.muted,
            target: Target::Master,
        }],
        None => vec![Row::Note("No hay ningún dispositivo de salida")],
    };
    // Con una sola salida no hay nada que elegir.
    if data.outputs.len() > 1 {
        main.extend(data.outputs.iter().map(|output| Row::Choice {
            symbol: '\u{E7F5}',
            name: output.name.clone(),
            detail: "",
            active: output.current,
            command: (!output.current).then(|| Command::Output(output.id.clone())),
        }));
    }
    cards.push(card("Salida", 0.0, main));
    let apps = data.apps.iter().map(|app| Row::Slider {
        picture: if app.app.is_empty() {
            Picture::Symbol('\u{E7F4}')
        } else {
            Picture::App(app.app.clone())
        },
        name: app.name.clone(),
        percent: app.percent,
        muted: app.muted,
        target: Target::App(app.app.clone()),
    });
    if !data.apps.is_empty() {
        cards.push(card("Aplicaciones", 0.4, apps.collect()));
    }
    cards
}

fn connections(data: &Data) -> Vec<Card> {
    let Some(wireless) = &data.wireless else {
        return vec![card("Conexiones", 0.0, vec![Row::Note("Buscando…")])];
    };
    let mut cards = Vec::new();
    if let Some(wifi) = &wireless.wifi {
        cards.push(Card {
            switch: Some((wifi.on, Command::Wifi(!wifi.on))),
            ..card("Wi-Fi", 0.0, networks(wifi))
        });
    }
    if let Some(bluetooth) = &wireless.bluetooth {
        cards.push(Card {
            switch: Some((bluetooth.on, Command::Bluetooth(!bluetooth.on))),
            ..card("Bluetooth", 0.15, devices(bluetooth))
        });
    }
    if cards.is_empty() {
        let none = vec![Row::Note("Este equipo no tiene Wi-Fi ni Bluetooth")];
        cards.push(card("Conexiones", 0.0, none));
    }
    cards.push(card(
        "",
        0.0,
        vec![open("Más ajustes de red", "ms-settings:network")],
    ));
    cards
}

fn networks(wifi: &Wifi) -> Vec<Row> {
    if !wifi.on {
        return vec![Row::Note("Desactivado")];
    }
    if wifi.denied {
        return vec![
            Row::Note("Windows solo enseña las redes con la ubicación activada"),
            open("Permitir la ubicación", "ms-settings:privacy-location"),
        ];
    }
    if wifi.networks.is_empty() {
        return vec![Row::Note("No se encuentra ninguna red")];
    }
    let listed = wifi.networks.iter().take(MAX_LISTED);
    let rows = listed.map(|network| Row::Choice {
        symbol: match network.signal {
            ..=25 => '\u{E872}',
            26..=50 => '\u{E873}',
            51..=75 => '\u{E874}',
            _ => '\u{E701}',
        },
        name: network.name.clone(),
        detail: match (network.connected, network.secured) {
            (true, _) => "Conectada",
            (false, true) if network.profile.is_none() => "Pide contraseña",
            (false, false) => "Abierta",
            _ => "",
        },
        active: network.connected,
        command: Some(match (&network.profile, network.connected) {
            (_, true) => Command::Disconnect,
            (Some(profile), false) => Command::Connect(profile.clone()),
            // La contraseña la pide Windows.
            (None, false) => Command::Open("ms-availablenetworks:"),
        }),
    });
    rows.collect()
}

fn devices(bluetooth: &Bluetooth) -> Vec<Row> {
    if !bluetooth.on {
        return vec![Row::Note("Desactivado")];
    }
    let listed = bluetooth.devices.iter().take(MAX_LISTED);
    let mut rows: Vec<Row> = listed
        .map(|device| Row::Choice {
            symbol: '\u{E702}',
            name: device.name.clone(),
            detail: if device.connected { "Conectado" } else { "" },
            active: device.connected,
            command: None,
        })
        .collect();
    rows.push(open("Añadir o administrar", "ms-settings:bluetooth"));
    rows
}

/// `away` son los meses que se aleja del actual.
pub fn month(away: i32) -> Card {
    let today = clock::today();
    let shown = today.month_away(away);
    let days = shown.grid(clock::first_weekday());
    let month = Month {
        title: clock::format_date("MMMM yyyy", shown),
        weekdays: array::from_fn(|day| {
            let name = clock::format_date("ddd", days[day]);
            name.chars().take(2).collect()
        }),
        days,
        month: shown.month,
        today,
    };
    card("", 0.0, vec![Row::Month(Box::new(month))])
}

fn part(used: u64, total: u64) -> u32 {
    (used * 100 / total.max(1)) as u32
}

pub fn gauges(usage: Usage) -> Vec<Gauge> {
    let gauge = |name, percent| Gauge { name, percent };
    vec![
        gauge("Procesador", usage.cpu),
        gauge("Memoria", part(usage.memory_used, usage.memory_total)),
        gauge("Disco C:", part(usage.disk_used, usage.disk_total)),
    ]
}

pub fn system(usage: Usage) -> Card {
    let gigabytes = |bytes: u64| format!("{:.1}", bytes as f64 / f64::from(1 << 30));
    card(
        "Sistema",
        0.4,
        vec![
            Row::Meter {
                name: "Procesador",
                detail: format!("{} %", usage.cpu),
                percent: usage.cpu,
            },
            Row::Meter {
                name: "Memoria",
                detail: format!(
                    "{} de {} GB",
                    gigabytes(usage.memory_used),
                    gigabytes(usage.memory_total)
                ),
                percent: part(usage.memory_used, usage.memory_total),
            },
            Row::Meter {
                name: "Disco C:",
                detail: format!("{} de {} GB", usage.disk_used >> 30, usage.disk_total >> 30),
                percent: part(usage.disk_used, usage.disk_total),
            },
        ],
    )
}

fn calendar(data: &Data) -> Vec<Card> {
    vec![
        month(data.month),
        system(data.usage),
        card(
            "",
            0.0,
            vec![Row::Choice {
                symbol: '\u{EA8F}',
                name: "Notificaciones de Windows".into(),
                detail: "",
                active: false,
                command: Some(Command::Notifications),
            }],
        ),
    ]
}

fn tray(data: &Data) -> Vec<Card> {
    let rows = if data.tray.is_empty() {
        vec![Row::Note("Ningún programa tiene icono aquí")]
    } else {
        vec![Row::Tray(data.tray.clone())]
    };
    vec![card("Bandeja", 0.0, rows)]
}

fn open(name: &str, target: &'static str) -> Row {
    Row::Choice {
        symbol: '\u{E713}',
        name: name.into(),
        detail: "",
        active: false,
        command: Some(Command::Open(target)),
    }
}

#[cfg(test)]
mod tests {
    use blazon_win::wireless::Network;

    use super::*;

    fn network(connected: bool, secured: bool, profile: Option<&str>) -> Network {
        Network {
            name: "Casa".into(),
            signal: 80,
            secured,
            connected,
            profile: profile.map(Into::into),
        }
    }

    #[test]
    fn a_network_does_what_its_state_allows() {
        let wifi = Wifi {
            on: true,
            denied: false,
            networks: vec![
                network(true, true, Some("Casa")),
                network(false, true, Some("Casa")),
                network(false, true, None),
            ],
        };
        let commands: Vec<_> = networks(&wifi)
            .into_iter()
            .map(|row| match row {
                Row::Choice { command, .. } => command,
                _ => None,
            })
            .collect();
        let expected = [
            Command::Disconnect,
            Command::Connect("Casa".into()),
            Command::Open("ms-availablenetworks:"),
        ];
        assert_eq!(commands, expected.map(Some));
    }

    #[test]
    fn one_output_is_not_a_choice() {
        let output = |id: &str| Output {
            id: id.into(),
            name: id.into(),
            current: id == "a",
        };
        let mut data = Data {
            outputs: vec![output("a")],
            ..Data::default()
        };
        assert_eq!(sound(&data)[0].rows.len(), 1);
        data.outputs.push(output("b"));
        assert_eq!(sound(&data)[0].rows.len(), 3);
    }
}
