//! Configuración de Blazon: `config.toml`, que edita el usuario, y `pins.toml` y
//! `widgets.toml`, que escribe Blazon.

mod edit;
mod groups;
mod notch;
mod shortcut;
mod widgets;

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

use blazon_core::{Edge, color::Rgb};
use serde::{Deserialize, Serialize};
use toml::{Table, Value};

pub use edit::{
    Change, ImportError, NameError, Origin, Scope, change, export_theme, import_theme,
    remove_theme, rounded, save_theme_as, theme_origin,
};
pub use groups::{Group, Groups, load_groups, save_groups};
pub use notch::{Notch, Seen, load_notch, save_notch};
pub use shortcut::Shortcut;
pub use widgets::{
    ClockDesign, Design, MediaDesign, SystemDesign, Widget, WidgetKind, clamp_zoom, load_widgets,
    save_widgets,
};

pub const CONFIG_FILE: &str = "config.toml";
const PINS_FILE: &str = "pins.toml";
/// Lo que se escribe la primera vez, con comentarios para el usuario.
const DEFAULT: &str = include_str!("default.toml");
/// Archivos que completan la configuración: uno incluido o del usuario.
struct Library {
    folder: &'static str,
    /// Para los mensajes.
    what: &'static str,
    included: &'static [(&'static str, &'static str)],
}

/// Dónde está cada barra y qué lleva.
const LAYOUTS: Library = Library {
    folder: "layouts",
    what: "la distribución",
    included: &[
        (
            DEFAULT_LAYOUT,
            include_str!("../../../layouts/floating.toml"),
        ),
        ("island", include_str!("../../../layouts/island.toml")),
        ("dock", include_str!("../../../layouts/dock.toml")),
        ("frame", include_str!("../../../layouts/frame.toml")),
        ("minimal", include_str!("../../../layouts/minimal.toml")),
        ("classic", include_str!("../../../layouts/classic.toml")),
    ],
};

/// Cómo se ve todo. Se aplica sobre la distribución.
const THEMES: Library = Library {
    folder: "themes",
    what: "el tema",
    included: &[
        (DEFAULT_THEME, include_str!("../../../themes/blazzito.toml")),
        ("holograma", include_str!("../../../themes/holograma.toml")),
        ("vice", include_str!("../../../themes/vice.toml")),
        ("synthwave", include_str!("../../../themes/synthwave.toml")),
        ("minimal", include_str!("../../../themes/minimal.toml")),
        ("elegante", include_str!("../../../themes/elegante.toml")),
    ],
};

const DEFAULT_LAYOUT: &str = "floating";
const DEFAULT_THEME: &str = "blazzito";

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Dónde está todo.
    pub layout: String,
    /// Cómo se ve.
    pub theme: String,
    /// Quién hizo el tema.
    pub about: About,
    pub hide_windows_taskbar: bool,
    /// Qué se cambia en las ventanas de otros programas.
    pub windows: WindowFrames,
    /// Al mover una ventana junto a otra se pega a ella o, con Mayúsculas, se
    /// reparten el sitio.
    pub docking: bool,
    /// Miniaturas de las ventanas al señalar una aplicación en la barra.
    pub previews: bool,
    /// Al abrirse, mira si hay una versión nueva.
    pub updates: bool,
    /// Lado de la barra principal, si no es el que dice el tema.
    pub position: Position,
    /// Radio de las esquinas redondeadas del área de trabajo.
    pub corners: i32,
    pub colors: Colors,
    pub style: Style,
    pub clock: Clock,
    pub launcher: Launcher,
    pub volume: Volume,
    pub widgets: WidgetStyle,
    #[serde(rename = "bar")]
    pub bars: Vec<Bar>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct About {
    pub author: String,
    pub description: String,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum WindowFrames {
    /// Borde, esquinas y barra de título.
    Full,
    /// Solo el borde y las esquinas.
    Border,
    None,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Colors {
    pub source: ColorSource,
    pub mode: ColorMode,
    pub tint: f32,
    /// Cuánto cambian de tono unas secciones y otras: de 0 (un solo color) a 1.
    pub variety: f32,
    pub background: Option<Hex>,
    pub text: Option<Hex>,
    pub accent: Option<Hex>,
    /// Donde acaban los degradados.
    pub second: Option<Hex>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(from = "String")]
pub enum ColorSource {
    Wallpaper,
    Windows,
    Color(Rgb),
    Image(PathBuf),
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ColorMode {
    Auto,
    Dark,
    Light,
}

/// Color escrito como `#rrggbb`.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(try_from = "String")]
pub struct Hex(pub Rgb);

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Style {
    pub font: String,
    /// Letra de los números grandes, y su grosor de 100 a 900.
    pub display: String,
    pub display_weight: i32,
    pub display_italic: bool,
    /// Opacidad de las barras que no tengan la suya.
    pub bar_opacity: f32,
    /// Línea del color de acento alrededor de barras y paneles.
    pub border: f32,
    /// Luz alrededor de lo que se dibuja en los widgets sin caja.
    pub glow: f32,
    /// Sombra detrás, para leerse sobre cualquier fondo.
    pub shadow: f32,
    /// Líneas horizontales, como las de una pantalla antigua.
    pub scanlines: f32,
    /// Esquinas marcadas en lugar de un borde continuo.
    pub brackets: bool,
    /// Los indicadores se dividen en tramos.
    pub segments: bool,
    /// Iconos y carátulas del color del tema.
    pub tinted: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Clock {
    pub time: String,
    pub date: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Launcher {
    #[serde(deserialize_with = "shortcut::optional")]
    pub shortcut: Option<Shortcut>,
    /// También con la tecla Windows sola.
    pub windows_key: bool,
    pub width: i32,
    pub rows: i32,
    pub radius: i32,
    pub opacity: f32,
    pub blur: bool,
    /// Órdenes propias: nombre y lo que abren.
    pub commands: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Volume {
    /// Puntos de cada muesca de la rueda o pulsación.
    pub step: i32,
    /// Muestra el nivel al cambiarlo.
    pub indicator: bool,
    /// Atiende las teclas de volumen en lugar de Windows.
    pub keys: bool,
}

/// Aspecto de los widgets; cuáles hay y dónde está en `widgets.toml`.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct WidgetStyle {
    pub frame: WidgetFrame,
    /// Solo con `frame = "card"`.
    pub radius: i32,
    pub opacity: f32,
    pub blur: bool,
    /// Perspectiva, como si rodearan a quien mira: de 0 a 1.
    pub tilt: f32,
    pub clock: ClockDesign,
    pub media: MediaDesign,
    pub system: SystemDesign,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum WidgetFrame {
    Card,
    None,
    /// Luz que sale de una base.
    Projection,
    /// Sobre un suelo de rejilla que se pierde en el horizonte.
    Horizon,
    /// Subrayado por tres franjas de color.
    Stripes,
    /// Entre dos líneas finas.
    Rules,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Bar {
    pub monitor: Monitors,
    pub edge: EdgeName,
    pub mode: Mode,
    pub visibility: Visibility,
    pub size: i32,
    pub margin: i32,
    pub radius: i32,
    /// Si falta, la del tema.
    pub opacity: Option<f32>,
    pub blur: bool,
    pub tasks: Tasks,
    pub start: Vec<Module>,
    pub center: Vec<Module>,
    pub end: Vec<Module>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(untagged, expecting = "se esperaba \"all\", \"primary\" o un número")]
pub enum Monitors {
    Named(MonitorName),
    Number(usize),
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MonitorName {
    All,
    Primary,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum EdgeName {
    Left,
    Top,
    Right,
    Bottom,
    /// El lado que da al exterior del conjunto de monitores.
    Outer,
    /// El contrario de `Outer`.
    Inner,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(
    from = "PositionName",
    expecting = "se esperaba \"auto\" o un lado, como \"top\""
)]
pub enum Position {
    /// Donde diga el tema.
    Auto,
    Edge(EdgeName),
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum PositionName {
    Auto,
    Left,
    Top,
    Right,
    Bottom,
    Outer,
    Inner,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Docked,
    Floating,
    Island,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Visibility {
    Always,
    Autohide,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Tasks {
    /// Todas en la barra del monitor principal; en las demás, solo lo abierto
    /// en su pantalla.
    Main,
    All,
    Monitor,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Module {
    Launcher,
    Workspaces,
    Tasks,
    Tray,
    Network,
    Volume,
    Clock,
    Session,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            layout: DEFAULT_LAYOUT.into(),
            theme: DEFAULT_THEME.into(),
            about: About::default(),
            hide_windows_taskbar: true,
            windows: WindowFrames::Full,
            docking: true,
            previews: true,
            updates: true,
            position: Position::Auto,
            corners: 0,
            colors: Colors::default(),
            style: Style::default(),
            clock: Clock::default(),
            launcher: Launcher::default(),
            volume: Volume::default(),
            widgets: WidgetStyle::default(),
            bars: vec![Bar::default()],
        }
    }
}

impl Default for Colors {
    fn default() -> Self {
        Self {
            source: ColorSource::Wallpaper,
            mode: ColorMode::Auto,
            tint: 0.7,
            variety: 0.0,
            background: None,
            text: None,
            accent: None,
            second: None,
        }
    }
}

impl From<String> for ColorSource {
    fn from(text: String) -> Self {
        match text.as_str() {
            "wallpaper" => Self::Wallpaper,
            "windows" => Self::Windows,
            _ => Rgb::from_hex(&text).map_or_else(|| Self::Image(text.into()), Self::Color),
        }
    }
}

impl TryFrom<String> for Hex {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        Rgb::from_hex(&text)
            .map(Self)
            .ok_or_else(|| format!("{text:?} no es un color como \"#7aa2f7\""))
    }
}

impl Default for Style {
    fn default() -> Self {
        Self {
            font: "Segoe UI Variable Text".into(),
            display: "Segoe UI Variable Display".into(),
            display_weight: 400,
            display_italic: false,
            bar_opacity: 0.8,
            border: 0.0,
            glow: 0.0,
            shadow: 0.0,
            scanlines: 0.0,
            brackets: false,
            segments: false,
            tinted: false,
        }
    }
}

impl Default for Clock {
    fn default() -> Self {
        Self {
            time: String::new(),
            date: "ddd d MMM".into(),
        }
    }
}

impl Default for Launcher {
    fn default() -> Self {
        Self {
            shortcut: Some(Shortcut {
                ctrl: false,
                alt: true,
                shift: true,
                win: false,
                key: 0x20,
            }),
            windows_key: false,
            width: 640,
            rows: 8,
            radius: 16,
            opacity: 0.85,
            blur: true,
            commands: BTreeMap::new(),
        }
    }
}

impl Default for Volume {
    fn default() -> Self {
        Self {
            step: 2,
            indicator: true,
            keys: false,
        }
    }
}

impl Default for WidgetStyle {
    fn default() -> Self {
        Self {
            frame: WidgetFrame::Card,
            radius: 14,
            opacity: 0.6,
            blur: true,
            tilt: 0.0,
            clock: ClockDesign::Digits,
            media: MediaDesign::Row,
            system: SystemDesign::Bars,
        }
    }
}

impl From<PositionName> for Position {
    fn from(name: PositionName) -> Self {
        Self::Edge(match name {
            PositionName::Auto => return Self::Auto,
            PositionName::Left => EdgeName::Left,
            PositionName::Top => EdgeName::Top,
            PositionName::Right => EdgeName::Right,
            PositionName::Bottom => EdgeName::Bottom,
            PositionName::Outer => EdgeName::Outer,
            PositionName::Inner => EdgeName::Inner,
        })
    }
}

impl Default for Bar {
    fn default() -> Self {
        Self {
            monitor: Monitors::Named(MonitorName::All),
            edge: EdgeName::Bottom,
            mode: Mode::Floating,
            visibility: Visibility::Always,
            size: 48,
            margin: 8,
            radius: 14,
            opacity: None,
            blur: true,
            tasks: Tasks::Main,
            start: vec![Module::Launcher, Module::Workspaces],
            center: vec![Module::Tasks],
            end: vec![
                Module::Tray,
                Module::Network,
                Module::Volume,
                Module::Clock,
                Module::Session,
            ],
        }
    }
}

impl EdgeName {
    /// `outer` es el lado exterior del monitor donde estará la barra.
    pub const fn resolve(self, outer: Edge) -> Edge {
        match self {
            Self::Left => Edge::Left,
            Self::Top => Edge::Top,
            Self::Right => Edge::Right,
            Self::Bottom => Edge::Bottom,
            Self::Outer => outer,
            Self::Inner => outer.opposite(),
        }
    }
}

impl Bar {
    /// Solo adorna, como los lados finos de un marco.
    pub const fn is_empty(&self) -> bool {
        self.start.is_empty() && self.center.is_empty() && self.end.is_empty()
    }
}

impl Monitors {
    /// `index` cuenta desde cero.
    pub const fn includes(self, index: usize, primary: bool) -> bool {
        match self {
            Self::Named(MonitorName::All) => true,
            Self::Named(MonitorName::Primary) => primary,
            Self::Number(number) => number == index + 1,
        }
    }
}

impl Config {
    /// Lado de cada barra en un monitor, en el orden de `bars`. `on_screen`
    /// dice cuáles se ven en él.
    ///
    /// Al mover la principal, la que hubiera en su nuevo sitio ocupa el que
    /// deja: así un marco sigue cerrado.
    pub fn edges(&self, outer: Edge, on_screen: impl Fn(&Bar) -> bool) -> Vec<Edge> {
        let edges: Vec<Edge> = self
            .bars
            .iter()
            .map(|bar| bar.edge.resolve(outer))
            .collect();
        let main = self
            .bars
            .iter()
            .position(|bar| on_screen(bar) && !bar.is_empty());
        let (Position::Edge(wanted), Some(main)) = (self.position, main) else {
            return edges;
        };
        let (from, to) = (edges[main], wanted.resolve(outer));
        let moved = edges.iter().map(|&edge| match edge {
            edge if edge == from => to,
            edge if edge == to => from,
            edge => edge,
        });
        moved.collect()
    }

    /// Une la distribución, el tema y, por encima, el archivo del usuario. Si
    /// el archivo no existe, lo crea con los valores iniciales.
    pub fn load(folder: &Path) -> Result<Self, String> {
        let file = folder.join(CONFIG_FILE);
        let text = match fs::read_to_string(&file) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                fs::create_dir_all(folder.join(THEMES.folder))
                    .and_then(|()| fs::create_dir_all(folder.join(LAYOUTS.folder)))
                    .and_then(|()| fs::write(&file, DEFAULT))
                    .map_err(|error| format!("no se pudo crear: {error}"))?;
                DEFAULT.to_owned()
            }
            Err(error) => return Err(format!("no se pudo leer: {error}")),
        };
        // Cada archivo se comprueba por separado para poder decir la línea.
        let (own, own_table) = parse(&text)?;
        let mut table = LAYOUTS.table(folder, &own.layout)?;
        merge(&mut table, THEMES.table(folder, &own.theme)?);
        merge(&mut table, own_table);
        Self::deserialize(Value::Table(table)).map_err(|error| error.message().to_owned())
    }

    /// Lo que se usa si el archivo del usuario tiene un error.
    pub fn included() -> Self {
        let mut table = Table::new();
        for (library, name) in [(LAYOUTS, DEFAULT_LAYOUT), (THEMES, DEFAULT_THEME)] {
            if let Some(Ok((_, part))) = library.included_text(name).map(parse) {
                merge(&mut table, part);
            }
        }
        Self::deserialize(Value::Table(table)).unwrap_or_default()
    }

    fn check(&self) -> Result<(), String> {
        if !(0.0..=1.0).contains(&self.colors.tint) {
            return Err("tint debe estar entre 0.0 y 1.0".into());
        }
        if !(0.0..=1.0).contains(&self.colors.variety) {
            return Err("variety debe estar entre 0.0 y 1.0".into());
        }
        let style = &self.style;
        for (name, value) in [
            ("bar_opacity", style.bar_opacity),
            ("border", style.border),
            ("glow", style.glow),
            ("shadow", style.shadow),
            ("scanlines", style.scanlines),
        ] {
            if !(0.0..=1.0).contains(&value) {
                return Err(format!("style: {name} debe estar entre 0.0 y 1.0"));
            }
        }
        if !(100..=900).contains(&style.display_weight) {
            return Err("style: display_weight debe estar entre 100 y 900".into());
        }
        if !(0..=80).contains(&self.corners) {
            return Err("corners debe estar entre 0 y 80".into());
        }
        let launcher = &self.launcher;
        for (name, valid, range) in [
            (
                "width",
                (320..=1600).contains(&launcher.width),
                "entre 320 y 1600",
            ),
            ("rows", (1..=20).contains(&launcher.rows), "entre 1 y 20"),
            (
                "radius",
                (0..=40).contains(&launcher.radius),
                "entre 0 y 40",
            ),
            (
                "opacity",
                (0.0..=1.0).contains(&launcher.opacity),
                "entre 0.0 y 1.0",
            ),
        ] {
            if !valid {
                return Err(format!("launcher: {name} debe estar {range}"));
            }
        }
        if !(1..=20).contains(&self.volume.step) {
            return Err("volume: step debe estar entre 1 y 20".into());
        }
        let widgets = &self.widgets;
        if !(0..=40).contains(&widgets.radius) {
            return Err("widgets: radius debe estar entre 0 y 40".into());
        }
        if !(0.0..=1.0).contains(&widgets.opacity) {
            return Err("widgets: opacity debe estar entre 0.0 y 1.0".into());
        }
        if !(0.0..=1.0).contains(&widgets.tilt) {
            return Err("widgets: tilt debe estar entre 0.0 y 1.0".into());
        }
        for (index, bar) in self.bars.iter().enumerate() {
            let check = |name: &str, valid: bool, range: &str| {
                if valid {
                    Ok(())
                } else {
                    Err(format!("barra {}: {name} debe estar {range}", index + 1))
                }
            };
            if bar.is_empty() {
                check("size", (1..=160).contains(&bar.size), "entre 1 y 160")?;
            } else {
                check("size", (24..=160).contains(&bar.size), "entre 24 y 160")?;
            }
            check("margin", (0..=100).contains(&bar.margin), "entre 0 y 100")?;
            check("radius", (0..=80).contains(&bar.radius), "entre 0 y 80")?;
            check(
                "opacity",
                bar.opacity
                    .is_none_or(|opacity| (0.0..=1.0).contains(&opacity)),
                "entre 0.0 y 1.0",
            )?;
            check(
                "monitor",
                bar.monitor != Monitors::Number(0),
                "numerado desde 1",
            )?;
        }
        Ok(())
    }
}

fn parse(text: &str) -> Result<(Config, Table), String> {
    let describe = |error: toml::de::Error| {
        let line = error
            .span()
            .map(|span| text[..span.start.min(text.len())].matches('\n').count() + 1);
        match line {
            Some(line) => format!("línea {line}: {}", error.message()),
            None => error.message().to_owned(),
        }
    };
    let config: Config = toml::from_str(text).map_err(describe)?;
    config.check()?;
    Ok((config, toml::from_str(text).map_err(describe)?))
}

/// Las secciones se combinan; los demás valores, barras incluidas, se sustituyen.
fn merge(base: &mut Table, over: Table) {
    for (key, value) in over {
        match (base.get_mut(&key), value) {
            (Some(Value::Table(base)), Value::Table(over)) => merge(base, over),
            (_, value) => {
                base.insert(key, value);
            }
        }
    }
}

impl Library {
    fn table(&self, folder: &Path, name: &str) -> Result<Table, String> {
        let text = self
            .text(folder, name)
            .ok_or_else(|| format!("no existe {} {name:?}", self.what))?;
        let (_, mut table) =
            parse(&text).map_err(|error| format!("{} {name:?}, {error}", self.what))?;
        // También si el usuario lo ha copiado a mano en la carpeta.
        if self.folder == THEMES.folder {
            edit::keep_look(&mut table);
        }
        Ok(table)
    }

    /// Un archivo del usuario manda sobre el incluido del mismo nombre.
    fn text(&self, folder: &Path, name: &str) -> Option<String> {
        // El nombre no puede salir de su carpeta.
        let plain = !name.is_empty() && !name.contains(['/', '\\', ':', '.']);
        let own = plain
            .then(|| folder.join(self.folder).join(format!("{name}.toml")))
            .and_then(|file| fs::read_to_string(file).ok());
        own.or_else(|| self.included_text(name).map(str::to_owned))
    }

    fn included_text(&self, name: &str) -> Option<&'static str> {
        let mut included = self.included.iter();
        included
            .find(|(known, _)| *known == name)
            .map(|(_, text)| *text)
    }

    /// Nombres de los incluidos y, después, los del usuario.
    fn names(&self, folder: &Path) -> Vec<String> {
        let mut own: Vec<String> = fs::read_dir(folder.join(self.folder))
            .into_iter()
            .flatten()
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "toml")
            })
            .filter_map(|path| Some(path.file_stem()?.to_str()?.to_owned()))
            .filter(|name| self.included_text(name).is_none())
            .collect();
        own.sort();
        let included = self.included.iter().map(|(name, _)| (*name).to_owned());
        included.chain(own).collect()
    }
}

pub fn themes(folder: &Path) -> Vec<String> {
    THEMES.names(folder)
}

pub fn layouts(folder: &Path) -> Vec<String> {
    LAYOUTS.names(folder)
}

/// Lo que se elige desde la propia aplicación.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    Theme,
    Layout,
    /// Lado de la barra principal, o "auto".
    Position,
    /// Las de otros programas: "full", "border" o "none".
    Windows,
}

/// Cambia un ajuste en `config.toml` sin tocar el resto del archivo.
pub fn choose(folder: &Path, setting: Setting, value: &str) -> io::Result<()> {
    let file = folder.join(CONFIG_FILE);
    let text = fs::read_to_string(&file)?;
    let name = match setting {
        Setting::Theme => "theme",
        Setting::Layout => "layout",
        Setting::Position => "position",
        Setting::Windows => "windows",
    };
    let value = Value::String(value.to_owned());
    write_whole(&file, &edit::with_key(&text, "", name, Some(&value)))
}

/// Escribe aparte y renombra: un corte a mitad no pierde el archivo.
fn write_whole(file: &Path, text: &str) -> io::Result<()> {
    let temporary = file.with_extension("tmp");
    fs::write(&temporary, text)?;
    fs::rename(temporary, file)
}

#[derive(Default, Deserialize, Serialize)]
struct Pins {
    pinned: Vec<String>,
}

/// Aplicaciones fijadas; `None` si nunca se han guardado.
pub fn load_pins(folder: &Path) -> Option<Vec<String>> {
    let text = fs::read_to_string(folder.join(PINS_FILE)).ok()?;
    toml::from_str::<Pins>(&text).ok().map(|pins| pins.pinned)
}

pub fn save_pins(folder: &Path, pinned: &[String]) -> io::Result<()> {
    let text = toml::to_string_pretty(&Pins {
        pinned: pinned.to_vec(),
    })
    .map_err(io::Error::other)?;
    fs::create_dir_all(folder)?;
    write_whole(&folder.join(PINS_FILE), &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Carpeta propia de cada prueba, que se borra al terminar.
    pub struct Folder(pub PathBuf);

    impl Folder {
        pub fn new(name: &str, config: &str) -> Self {
            let folder = format!("blazon-test-{}-{name}", std::process::id());
            let folder = std::env::temp_dir().join(folder);
            fs::create_dir_all(folder.join(THEMES.folder)).unwrap();
            fs::create_dir_all(folder.join(LAYOUTS.folder)).unwrap();
            fs::write(folder.join(CONFIG_FILE), config).unwrap();
            Self(folder)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn load(name: &str, config: &str) -> Result<Config, String> {
        Config::load(&Folder::new(name, config).0)
    }

    #[test]
    fn shipped_file_matches_the_defaults() {
        assert_eq!(parse(DEFAULT).unwrap().0, Config::default());
        assert_eq!(load("defaults", DEFAULT), Ok(Config::included()));
    }

    #[test]
    fn shipped_files_are_valid_and_different() {
        let mut bars: Vec<Vec<Bar>> = Vec::new();
        for (name, _) in LAYOUTS.included {
            let config = load(name, &format!("layout = \"{name}\"")).expect(name);
            assert!(!bars.contains(&config.bars), "{name}");
            bars.push(config.bars);
        }
        let mut looks: Vec<(Style, WidgetStyle)> = Vec::new();
        for (name, _) in THEMES.included {
            let text = format!("layout = \"dock\"\ntheme = \"{name}\"");
            let config = load(name, &text).expect(name);
            let look = (config.style, config.widgets);
            // Un tema no decide dónde van las barras.
            assert_eq!(config.bars.len(), 2, "{name}");
            assert!(!looks.contains(&look), "{name}");
            looks.push(look);
        }
    }

    #[test]
    fn own_settings_win_over_the_theme() {
        let config = load(
            "over",
            "layout = \"minimal\"\n[clock]\ntime = \"HH:mm\"\n[colors]\naccent = \"#ff0000\"",
        )
        .unwrap();
        assert_eq!(config.bars[0].size, 28);
        // Del tema se conserva lo que el usuario no ha tocado.
        assert_eq!(
            (config.clock.time.as_str(), config.clock.date.as_str()),
            ("HH:mm", "")
        );
        assert!(config.colors.accent.is_some());
        let bars = load("bars", "layout = \"dock\"\n[[bar]]\nedge = \"left\"")
            .unwrap()
            .bars;
        assert_eq!((bars.len(), bars[0].edge), (1, EdgeName::Left));
    }

    #[test]
    fn own_theme_files_are_found() {
        let folder = Folder::new("own", "theme = \"mio\"");
        assert!(Config::load(&folder.0).unwrap_err().contains("mio"));
        fs::write(folder.0.join("themes/mio.toml"), "[style]\nglow = 0.7").unwrap();
        assert_eq!(Config::load(&folder.0).unwrap().style.glow, 0.7);
        assert_eq!(themes(&folder.0).last().unwrap(), "mio");
        fs::write(folder.0.join("themes/mio.toml"), "\n\nsise = 70").unwrap();
        let error = Config::load(&folder.0).unwrap_err();
        assert!(
            error.contains("mio") && error.contains("línea 3"),
            "{error}"
        );
        assert!(load("escape", r#"theme = "..\\config""#).is_err());
    }

    #[test]
    fn choosing_a_theme_keeps_the_rest_of_the_file() {
        let changed = edit::with_key(DEFAULT, "", "theme", Some(&"dock".into()));
        assert_eq!(
            changed,
            DEFAULT.replace("theme = \"blazzito\"", "theme = \"dock\"")
        );
        assert_eq!(
            edit::with_key("[clock]\n", "", "theme", Some(&"dock".into())),
            "theme = \"dock\"\n[clock]\n"
        );
    }

    #[test]
    fn missing_fields_use_defaults() {
        let bar = &load("missing", "[[bar]]\nedge = \"left\"\nmonitor = 2")
            .unwrap()
            .bars[0];
        assert_eq!((bar.edge, bar.size), (EdgeName::Left, 48));
        assert!(bar.monitor.includes(1, false));
        assert!(!bar.monitor.includes(0, true));
    }

    #[test]
    fn mistakes_say_where_they_are() {
        let typo = load("typo", "[[bar]]\nsize = 40\nedje = \"top\"").unwrap_err();
        assert!(typo.starts_with("línea 3"), "{typo}");
        let range = load("range", "[[bar]]\nsize = 4000").unwrap_err();
        assert!(range.contains("size"), "{range}");
        let color = load("color", "[colors]\naccent = \"rojo\"").unwrap_err();
        assert!(color.contains("rojo"), "{color}");
    }

    #[test]
    fn launcher_settings_are_read_and_checked() {
        let launcher = load(
            "launcher",
            "[launcher]\nshortcut = \"\"\n[launcher.commands]\n\"Mi web\" = \"https://x.y\"",
        )
        .unwrap()
        .launcher;
        assert_eq!(launcher.shortcut, None);
        assert_eq!(launcher.commands["Mi web"], "https://x.y");
        let error = load("launcher-key", "[launcher]\nshortcut = \"ctrl+zz\"").unwrap_err();
        assert!(error.contains("zz") && error.contains("línea 2"), "{error}");
        assert!(load("launcher-rows", "[launcher]\nrows = 0").is_err());
    }

    #[test]
    fn moving_the_bar_keeps_the_frame_closed() {
        let edges = |position: &str| {
            let folder = Folder::new(
                &format!("position-{position}"),
                &format!("layout = \"frame\"\nposition = \"{position}\""),
            );
            let config = Config::load(&folder.0).unwrap();
            config.edges(Edge::Left, |_| true)
        };
        use Edge::{Bottom, Left, Right, Top};
        assert_eq!(edges("auto"), [Left, Top, Right, Bottom]);
        assert_eq!(edges("top"), [Top, Left, Right, Bottom]);
        assert_eq!(edges("right"), [Right, Top, Left, Bottom]);
        assert_eq!(edges("bottom"), [Bottom, Top, Right, Left]);
    }

    #[test]
    fn pins_survive_a_round_trip() {
        let folder = Folder::new("pins", "");
        assert_eq!(load_pins(&folder.0), None);
        let pins = vec![r"C:\Windows\notepad.exe".to_owned()];
        save_pins(&folder.0, &pins).unwrap();
        assert_eq!(load_pins(&folder.0), Some(pins));
    }
}
