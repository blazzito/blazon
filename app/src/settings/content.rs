//! Qué hay en cada página de los ajustes y qué cambia cada control.

use blazon_config::{
    Change, ClockDesign, ColorMode, ColorSource, Config, EdgeName, Hex, MediaDesign, Origin,
    Position, SystemDesign, WidgetFrame, WindowFrames, rounded,
};
use blazon_core::color::{Palette, Rgb};

use super::{Act, Editing, Facts, Knob, Page, Slot};
use crate::panel::{
    content::{Card, Command, Field, Row, card},
    controls::{Chip, Dial, Entry, Swatch},
};
use crate::update::{Status, VERSION};

/// Redondez máxima de las esquinas.
const MAX_RADIUS: f32 = 40.0;

pub fn pages(current: Page) -> Card {
    let pages = [
        (Page::Themes, '\u{E771}', "Temas"),
        (Page::Colors, '\u{E790}', "Colores"),
        (Page::Letters, '\u{E8D2}', "Letra"),
        (Page::Effects, '\u{E706}', "Efectos"),
        (Page::Widgets, '\u{E80A}', "Widgets"),
        (Page::Bar, '\u{E7C4}', "Barra"),
        (Page::System, '\u{E770}', "Sistema"),
    ];
    let rows = pages.map(|(page, symbol, name)| Row::Choice {
        symbol,
        name: name.into(),
        detail: "",
        active: page == current,
        command: Some(Command::Act(Act::Page(page))),
    });
    card("", 0.0, rows.into())
}

pub fn cards(editing: &Editing, config: &Config, palette: &Palette, facts: &Facts) -> Vec<Card> {
    match editing.page {
        Page::Themes => themes(editing, config, facts),
        Page::Colors => colors(editing, config, palette),
        Page::Letters => letters(config, facts),
        Page::Effects => effects(config),
        Page::Widgets => widgets(config),
        Page::Bar => bar(config, facts),
        Page::System => system(config, facts),
    }
}

fn button(symbol: char, name: &str, act: Act) -> Row {
    Row::Choice {
        symbol,
        name: name.into(),
        detail: "",
        active: false,
        command: Some(Command::Act(act)),
    }
}

fn chip(label: &str, active: bool, change: Change) -> Chip {
    Chip {
        label: label.into(),
        active,
        act: Act::Set(change),
        family: None,
    }
}

const fn chips(name: &'static str, columns: i32, chips: Vec<Chip>) -> Row {
    Row::Chips {
        name,
        chips,
        columns,
    }
}

/// Opciones de una clave: lo que se lee, cómo se escribe y lo que significa.
fn options<T: PartialEq + Copy>(
    name: &'static str,
    columns: i32,
    current: T,
    list: &[(&str, &str, T)],
    change: impl Fn(String) -> Change,
) -> Row {
    let list = list
        .iter()
        .map(|(label, value, it)| chip(label, *it == current, change((*value).into())));
    chips(name, columns, list.collect())
}

fn field(editing: &Editing, field: Field, text: &str, hint: &'static str) -> Row {
    let input = editing
        .field
        .as_ref()
        .filter(|(editing, _)| *editing == field)
        .map(|(_, input)| input);
    Row::Field(Entry {
        field,
        text: input.map_or(text, |input| input.text()).to_owned(),
        caret: input.map(|input| input.before_caret().len()),
        selected: input.is_some_and(|input| input.is_selected()),
        hint,
    })
}

fn percent(part: f32) -> String {
    format!("{} %", (part * 100.0).round())
}

fn knob(name: &'static str, knob: Knob, config: &Config) -> Row {
    let part = part(knob, config);
    let detail = match knob {
        Knob::Weight => config.style.display_weight.to_string(),
        Knob::PanelRadius => config.launcher.radius.to_string(),
        Knob::CardRadius => config.widgets.radius.to_string(),
        _ => percent(part),
    };
    Row::Knob(Dial {
        name,
        detail,
        part,
        knob,
        track: Vec::new(),
    })
}

/// Uno de los ajustes del tema que se encienden y se apagan.
fn toggle(name: &'static str, on: bool, key: &'static str) -> Row {
    Row::Switch {
        name,
        on,
        act: Act::Set(Change::theme("style", key, !on)),
    }
}

fn themes(editing: &Editing, config: &Config, facts: &Facts) -> Vec<Card> {
    let mut cards = Vec::new();
    if let Some(note) = editing.note {
        cards.push(card("", 0.0, vec![Row::Note(note)]));
    }
    let gallery = Row::Gallery(facts.themes.clone());
    cards.push(card("Temas", 0.0, vec![gallery]));
    let mut own = match facts.origin {
        Origin::Included => vec![Row::Note("Lo que cambies se guarda en este tema")],
        Origin::Changed => vec![
            Row::Note("Este tema tiene cambios tuyos"),
            button('\u{E7A7}', "Volver al original", Act::Restore),
        ],
        Origin::Own => vec![field(
            editing,
            Field::Author,
            &config.about.author,
            "Autor del tema (opcional)",
        )],
    };
    own.push(field(
        editing,
        Field::ThemeName,
        "",
        "Guardar como tema nuevo: ponle nombre",
    ));
    if facts.origin == Origin::Own {
        own.push(button('\u{E74D}', "Eliminar este tema", Act::Delete));
    }
    cards.push(card("Este tema", 0.0, own));
    let share = vec![
        button('\u{E8B5}', "Importar un tema…", Act::Import),
        button('\u{EDE1}', "Exportar este tema…", Act::Export),
        Row::Note("Un tema solo cambia el aspecto: no puede abrir nada"),
    ];
    cards.push(card("Compartir", 0.0, share));
    cards
}

const fn slot_key(slot: Slot) -> &'static str {
    match slot {
        Slot::Accent => "accent",
        Slot::Second => "second",
        Slot::Background => "background",
        Slot::Text => "text",
    }
}

const fn chosen(slot: Slot, config: &Config) -> Option<Hex> {
    let colors = &config.colors;
    match slot {
        Slot::Accent => colors.accent,
        Slot::Second => colors.second,
        Slot::Background => colors.background,
        Slot::Text => colors.text,
    }
}

/// El color que se ve, elegido a mano o no.
pub fn shown(slot: Slot, palette: &Palette) -> Rgb {
    match slot {
        Slot::Accent => palette.accent,
        Slot::Second => palette.second.unwrap_or(palette.accent),
        Slot::Background => palette.background,
        Slot::Text => palette.text,
    }
}

pub fn set_color(slot: Slot, color: Rgb) -> Change {
    Change::theme("colors", slot_key(slot), color.to_hex())
}

fn colors(editing: &Editing, config: &Config, palette: &Palette) -> Vec<Card> {
    let slot = editing.slot;
    let swatch = |name, it| Swatch {
        name,
        color: shown(it, palette),
        active: it == slot,
        act: Act::Slot(it),
    };
    let (h, s, v) = editing.hsv;
    let dial = |name, knob, part, detail, track: Vec<(f32, f32, f32)>| {
        Row::Knob(Dial {
            name,
            detail,
            part,
            knob,
            track: track.into_iter().map(Rgb::from_hsv).collect(),
        })
    };
    let wheel = (0..=6).map(|step| (step as f32 / 6.0, 1.0, 1.0)).collect();
    let automatic = if slot == Slot::Second {
        "El mismo que el acento"
    } else {
        "Automático"
    };
    let color = shown(slot, palette);
    let by_hand = chosen(slot, config).is_some();
    let swatches = vec![
        swatch("Acento", Slot::Accent),
        swatch("Segundo", Slot::Second),
        swatch("Fondo", Slot::Background),
        swatch("Texto", Slot::Text),
    ];
    let edited = vec![
        Row::Swatches(swatches),
        dial(
            "Tono",
            Knob::Hue,
            h,
            format!("{}°", (h * 360.0).round()),
            wheel,
        ),
        dial(
            "Intensidad",
            Knob::Saturation,
            s,
            percent(s),
            vec![(h, 0.0, v), (h, 1.0, v)],
        ),
        dial(
            "Brillo",
            Knob::Brightness,
            v,
            percent(v),
            vec![(h, s, 0.0), (h, s, 1.0)],
        ),
        field(editing, Field::Hex, &color.to_hex(), "#rrggbb"),
        chips(
            "",
            2,
            vec![
                chip(automatic, !by_hand, Change::unset("colors", slot_key(slot))),
                chip("Elegido a mano", by_hand, set_color(slot, color)),
            ],
        ),
    ];
    let source = &config.colors.source;
    let automatic = vec![
        chips(
            "De dónde salen",
            2,
            vec![
                chip(
                    "Fondo de pantalla",
                    *source == ColorSource::Wallpaper,
                    Change::theme("colors", "source", "wallpaper"),
                ),
                chip(
                    "Color de Windows",
                    *source == ColorSource::Windows,
                    Change::theme("colors", "source", "windows"),
                ),
            ],
        ),
        options(
            "Claro u oscuro",
            3,
            config.colors.mode,
            &[
                ("Como Windows", "auto", ColorMode::Auto),
                ("Oscuro", "dark", ColorMode::Dark),
                ("Claro", "light", ColorMode::Light),
            ],
            |value| Change::theme("colors", "mode", value),
        ),
        knob("Cuánto se tiñe el fondo", Knob::Tint, config),
        knob("Variedad entre secciones", Knob::Variety, config),
    ];
    vec![
        card("Colores del tema", 0.0, edited),
        card("Los automáticos", 0.0, automatic),
    ]
}

fn letters(config: &Config, facts: &Facts) -> Vec<Card> {
    let fonts = |list: &[String], key: &'static str, current: &str| {
        let list = list.iter().map(|family| Chip {
            // "Segoe UI Variable Text" no cabe, y el final es un tecnicismo.
            label: family
                .trim_end_matches(" Text")
                .trim_end_matches(" Display")
                .into(),
            active: family == current,
            act: Act::Set(Change::theme("style", key, family.as_str())),
            family: Some(family.clone()),
        });
        chips("", 2, list.collect())
    };
    let style = &config.style;
    vec![
        card(
            "Números grandes",
            0.0,
            vec![
                fonts(&facts.display_fonts, "display", &style.display),
                knob("Grosor", Knob::Weight, config),
                toggle("Inclinados", style.display_italic, "display_italic"),
            ],
        ),
        card(
            "Texto",
            0.0,
            vec![fonts(&facts.text_fonts, "font", &style.font)],
        ),
    ]
}

fn effects(config: &Config) -> Vec<Card> {
    let style = &config.style;
    vec![
        card(
            "Luz",
            0.0,
            vec![
                knob("Brillo alrededor de los widgets", Knob::Glow, config),
                knob("Sombra detrás de los widgets", Knob::Shadow, config),
                knob("Líneas de escaneo", Knob::Scanlines, config),
            ],
        ),
        card(
            "Barra y paneles",
            0.0,
            vec![
                knob("Opacidad de la barra", Knob::BarOpacity, config),
                knob("Opacidad de los paneles", Knob::PanelOpacity, config),
                knob("Borde de color", Knob::Border, config),
                knob("Esquinas redondeadas", Knob::PanelRadius, config),
            ],
        ),
        card(
            "Detalles",
            0.0,
            vec![
                toggle(
                    "Solo esquinas en lugar de borde",
                    style.brackets,
                    "brackets",
                ),
                toggle("Indicadores por tramos", style.segments, "segments"),
                toggle("Iconos y carátulas teñidos", style.tinted, "tinted"),
            ],
        ),
    ]
}

fn widgets(config: &Config) -> Vec<Card> {
    let style = &config.widgets;
    let theme = |key| move |value: String| Change::theme("widgets", key, value);
    let mut shape = vec![options(
        "",
        3,
        style.frame,
        &[
            ("Sin caja", "none", WidgetFrame::None),
            ("Tarjeta", "card", WidgetFrame::Card),
            ("Holograma", "projection", WidgetFrame::Projection),
            ("Rejilla", "horizon", WidgetFrame::Horizon),
            ("Franjas", "stripes", WidgetFrame::Stripes),
            ("Líneas", "rules", WidgetFrame::Rules),
        ],
        theme("frame"),
    )];
    if style.frame == WidgetFrame::Card {
        shape.push(knob("Opacidad", Knob::CardOpacity, config));
        shape.push(knob("Esquinas redondeadas", Knob::CardRadius, config));
    }
    shape.push(knob("Perspectiva en el escritorio", Knob::Tilt, config));
    let design = vec![
        options(
            "Reloj",
            4,
            style.clock,
            &[
                ("Números", "digits", ClockDesign::Digits),
                ("Anillo", "ring", ClockDesign::Ring),
                ("Sol", "sun", ClockDesign::Sun),
                ("Agujas", "hands", ClockDesign::Hands),
            ],
            theme("clock"),
        ),
        options(
            "Sistema",
            3,
            style.system,
            &[
                ("Barras", "bars", SystemDesign::Bars),
                ("Arcos", "arcs", SystemDesign::Arcs),
                ("Anillos", "rings", SystemDesign::Rings),
            ],
            theme("system"),
        ),
        options(
            "Multimedia",
            2,
            style.media,
            &[
                ("En una fila", "row", MediaDesign::Row),
                ("Carátula grande", "cover", MediaDesign::Cover),
            ],
            theme("media"),
        ),
        Row::Note("El clic derecho sobre un widget cambia solo ese"),
    ];
    let place = button('\u{E710}', "Añadir y mover widgets", Act::EditWidgets);
    vec![
        card("Marco", 0.0, shape),
        card("Diseño", 0.0, design),
        card("Escritorio", 0.0, vec![place]),
    ]
}

fn bar(config: &Config, facts: &Facts) -> Vec<Card> {
    let layouts = facts.layouts.iter().map(|(label, value)| {
        let change = Change::own("", "layout", value.as_str());
        chip(label, *value == config.layout, change)
    });
    let position = options(
        "",
        3,
        config.position,
        &[
            ("Arriba", "top", Position::Edge(EdgeName::Top)),
            ("Abajo", "bottom", Position::Edge(EdgeName::Bottom)),
            ("Automática", "auto", Position::Auto),
            ("Izquierda", "left", Position::Edge(EdgeName::Left)),
            ("Derecha", "right", Position::Edge(EdgeName::Right)),
        ],
        |value| Change::own("", "position", value),
    );
    let time = options(
        "",
        4,
        config.clock.time.as_str(),
        &[
            ("Regional", "", ""),
            ("14:05", "HH:mm", "HH:mm"),
            ("14:05:09", "HH:mm:ss", "HH:mm:ss"),
            ("2:05 PM", "h:mm tt", "h:mm tt"),
        ],
        |value| Change::own("clock", "time", value),
    );
    vec![
        card("Distribución", 0.0, vec![chips("", 3, layouts.collect())]),
        card("Posición", 0.0, vec![position]),
        card("Hora", 0.0, vec![time]),
    ]
}

fn system(config: &Config, facts: &Facts) -> Vec<Card> {
    let own = |name, on: bool, section, key| Row::Switch {
        name,
        on,
        act: Act::Set(Change::own(section, key, !on)),
    };
    let windows = options(
        "",
        3,
        config.windows,
        &[
            ("Borde y título", "full", WindowFrames::Full),
            ("Solo el borde", "border", WindowFrames::Border),
            ("Sin cambios", "none", WindowFrames::None),
        ],
        |value| Change::own("", "windows", value),
    );
    let start = vec![
        Row::Switch {
            name: "Abrir Blazon con Windows",
            on: facts.startup,
            act: Act::Startup(!facts.startup),
        },
        own(
            "La tecla Windows abre el buscador",
            config.launcher.windows_key,
            "launcher",
            "windows_key",
        ),
        Row::Note("Mira el teclado: algún juego en línea puede recelar"),
        own(
            "Miniaturas al señalar una aplicación en la barra",
            config.previews,
            "",
            "previews",
        ),
        own(
            "Enseñar el volumen al cambiarlo",
            config.volume.indicator,
            "volume",
            "indicator",
        ),
    ];
    let file = button(
        '\u{E70F}',
        "Abrir el archivo de configuración",
        Act::EditConfig,
    );
    let docking = own(
        "Pegarlas entre sí al moverlas",
        config.docking,
        "",
        "docking",
    );
    let share = Row::Note("Con Mayúsculas, sobre un lado de otra, se reparten el sitio");
    vec![
        card("Versión", 0.0, version(config, &facts.update)),
        card(
            "Ventanas de otros programas",
            0.0,
            vec![windows, docking, share],
        ),
        card("Funcionamiento", 0.0, start),
        card("Avanzado", 0.0, vec![file]),
    ]
}

fn version(config: &Config, update: &Status) -> Vec<Row> {
    let mut rows = vec![paragraph(&format!("Blazon {VERSION}"))];
    let again = || button('\u{E72C}', "Buscar actualizaciones", Act::CheckUpdates);
    match update {
        Status::Unknown => rows.push(again()),
        Status::Checking => rows.push(Row::Note("Buscando…")),
        Status::Current => rows.extend([Row::Note("Tienes la última versión"), again()]),
        Status::Failed(what) => rows.extend([Row::Note(what), again()]),
        Status::Found(release) | Status::Installing(release) => {
            let news = format!("Novedades de la {}:\n{}", release.version, release.notes);
            rows.push(paragraph(&news));
            rows.push(if matches!(update, Status::Installing(_)) {
                Row::Note("Descargando. Blazon se cerrará y volverá a abrirse")
            } else {
                let name = format!("Actualizar a la {}", release.version);
                button('\u{E896}', &name, Act::Update)
            });
        }
    }
    rows.push(Row::Switch {
        name: "Buscar una versión nueva al abrirse",
        on: config.updates,
        act: Act::Set(Change::own("", "updates", !config.updates)),
    });
    rows
}

/// Texto que puede ocupar varias líneas.
fn paragraph(text: &str) -> Row {
    /// Letras que caben en una línea, por lo bajo, y alto de cada una.
    const LETTERS: usize = 50;
    const LINE: i32 = 20;
    let lines = text.lines().map(|line| line.chars().count() / LETTERS + 1);
    Row::Memo {
        text: text.to_owned(),
        height: lines.sum::<usize>() as i32 * LINE + 8,
        caret: None,
        selected: false,
    }
}

/// Dónde está un ajuste, de 0 a 1. Los de color se enseñan aparte.
fn part(knob: Knob, config: &Config) -> f32 {
    let (style, widgets) = (&config.style, &config.widgets);
    match knob {
        Knob::Hue | Knob::Saturation | Knob::Brightness => 0.0,
        Knob::Tint => config.colors.tint,
        Knob::Variety => config.colors.variety,
        Knob::Weight => (style.display_weight - 100) as f32 / 800.0,
        Knob::Glow => style.glow,
        Knob::Shadow => style.shadow,
        Knob::Scanlines => style.scanlines,
        Knob::Border => style.border,
        Knob::BarOpacity => style.bar_opacity,
        Knob::PanelOpacity => config.launcher.opacity,
        Knob::PanelRadius => config.launcher.radius as f32 / MAX_RADIUS,
        Knob::Tilt => widgets.tilt,
        Knob::CardRadius => widgets.radius as f32 / MAX_RADIUS,
        Knob::CardOpacity => widgets.opacity,
    }
}

/// Qué hay que guardar al llevar un ajuste a `part`.
pub fn change(knob: Knob, part: f32, slot: Slot, hsv: (f32, f32, f32)) -> Change {
    let radius = i64::from((part * MAX_RADIUS).round() as i32);
    let (section, key) = match knob {
        Knob::Hue | Knob::Saturation | Knob::Brightness => {
            return set_color(slot, Rgb::from_hsv(hsv));
        }
        Knob::Weight => {
            // Las letras no distinguen pasos más finos.
            let weight = 100 + i64::from((part * 16.0).round() as i32) * 50;
            return Change::theme("style", "display_weight", weight);
        }
        Knob::PanelRadius => return Change::theme("launcher", "radius", radius),
        Knob::CardRadius => return Change::theme("widgets", "radius", radius),
        Knob::Tint => ("colors", "tint"),
        Knob::Variety => ("colors", "variety"),
        Knob::Glow => ("style", "glow"),
        Knob::Shadow => ("style", "shadow"),
        Knob::Scanlines => ("style", "scanlines"),
        Knob::Border => ("style", "border"),
        Knob::BarOpacity => ("style", "bar_opacity"),
        Knob::PanelOpacity => ("launcher", "opacity"),
        Knob::Tilt => ("widgets", "tilt"),
        Knob::CardOpacity => ("widgets", "opacity"),
    };
    Change::theme(section, key, rounded(part))
}
