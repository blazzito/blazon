//! El shell: une configuración, servicios y barras.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, Sender, channel},
    thread,
    time::{Duration, Instant},
};

use anyhow::Result;
use blazon_config::{
    CONFIG_FILE, Change, Config, EdgeName, ImportError, NameError, Position, Setting, WidgetKind,
    WindowFrames, change, choose, export_theme, import_theme, layouts, load_pins, remove_theme,
    save_pins, save_theme_as, theme_origin, themes,
};
use blazon_core::{Edge, Rect, until_next_minute};
use blazon_win::{
    appearance, apps,
    badges::{self, Badges},
    clipboard, desktop_icons, desktop_moves,
    desktops::{self, Desktops},
    dialogs,
    frames::{Frames, Look},
    hotkey::{Hotkey, Modifiers, WindowsKey},
    keys,
    monitors::{self, Monitor},
    network, promoted,
    session::SessionAction,
    signal, startup, taskbar,
    tasks::{self, Held, Tasks},
    tray::{Press, Tray, TrayIcon},
    volume::Volume,
};
use windows::Win32::{
    Foundation::{HINSTANCE, HWND},
    Graphics::Gdi::HMONITOR,
    System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
    UI::Input::KeyboardAndMouse::{VK_VOLUME_DOWN, VK_VOLUME_MUTE, VK_VOLUME_UP},
    UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow, PostQuitMessage, WHEEL_DELTA},
};

use crate::{
    bar::{Bar, Place},
    blur::Blur,
    catalog::{Catalog, Choice, Found, Looks},
    claude::connect,
    clock,
    corners::Corners,
    docking::Docking,
    events::{
        self, Button, Event, HOTKEY_LAUNCHER, HOTKEY_VOLUME_DOWN, HOTKEY_VOLUME_MUTE,
        HOTKEY_VOLUME_UP, HOTKEY_WINDOWS_KEY, Source, VolumeKey,
    },
    groups::{self, Ground, Groups},
    indicator::Indicator,
    launcher::{Launcher, Outcome},
    log,
    menu::{self, Entry},
    modules::Action,
    notch::{self, Notch},
    panel::{self, Anchor, Kind, Panel, Target, controls::Sample},
    preview::{Preview, Spot},
    render::{Family, Gpu},
    settings::{self, Act, Facts, Page, Settings},
    state::State,
    theme::Theme,
    update::Updates,
    widgets::Widgets,
    window,
};

/// Filas que avanza el launcher con cada muesca de la rueda.
const WHEEL_ROWS: i32 = 3;

/// Letras entre las que se puede elegir, si están instaladas.
const TEXT_FONTS: [&str; 12] = [
    "Segoe UI Variable Text",
    "Segoe UI",
    "Bahnschrift",
    "Sitka Text",
    "Aptos",
    "Calibri",
    "Candara",
    "Corbel",
    "Trebuchet MS",
    "Verdana",
    "Georgia",
    "Cascadia Mono",
];
const DISPLAY_FONTS: [&str; 14] = [
    "Segoe UI Variable Display",
    "Segoe UI Black",
    "Bahnschrift",
    "Sitka Display",
    "Impact",
    "Franklin Gothic Medium",
    "Georgia",
    "Constantia",
    "Candara",
    "Trebuchet MS",
    "Cascadia Mono",
    "Consolas",
    "Gabriola",
    "Ink Free",
];

/// Archivo elegido para un tema.
enum Picked {
    Import(PathBuf),
    /// Cuál y adónde.
    Export(String, PathBuf),
}

/// Un escritorio virtual que se está quitando.
struct Closing {
    index: usize,
    /// Dónde estaba el usuario.
    back: usize,
    /// Cuántos había.
    count: usize,
    asked: Instant,
    /// Ya se le ha pedido a Windows: otra vez quitaría uno de más.
    sent: bool,
}

pub struct Shell {
    settings: Option<Settings>,
    /// Falta dibujar lo último que ha pasado en los ajustes.
    settings_changed: bool,
    picked: (Sender<Picked>, Receiver<Picked>),
    launcher: Option<Launcher>,
    panel: Option<Panel>,
    /// Miniaturas de la aplicación señalada en una barra.
    preview: Option<Preview>,
    preview_changed: bool,
    /// Ventanas que se han sacado de debajo de una barra: cuándo empezó y
    /// cuántas veces. Si una no para de volver, se deja de insistir un rato.
    rescued: HashMap<isize, (Instant, u32)>,
    /// Lo mismo, de las veces que se ha vuelto a pedir el sitio de las barras.
    reclaimed: (Instant, u32),
    /// Se ha pulsado ya: no vuelven a salir hasta señalar otra cosa.
    pressed_app: Option<String>,
    closing: Option<Closing>,
    /// Ventana que mueve el usuario, por si la suelta en un escritorio.
    held: Option<Held>,
    docking: Docking,
    /// Se ha abierto el buscador: barras y notch salen aunque haya algo a
    /// pantalla completa.
    peeking: bool,
    updates: Updates,
    /// Aplicación pulsada en una barra y dónde: se arrastra si se mueve.
    lifted: Option<(String, i32, i32)>,
    indicator: Option<Indicator>,
    tray: Option<Tray>,
    badges: Badges,
    /// Falta dibujar lo último que ha pasado en el launcher.
    launcher_changed: bool,
    /// Lo mismo, en el panel abierto.
    panel_changed: bool,
    bars: Vec<Bar>,
    corners: Vec<Corners>,
    widgets: Widgets,
    groups: Groups,
    notch: Notch,
    /// Las ventanas de los demás programas.
    frames: Frames,
    /// Falta comprobar si hay que dibujar algún widget.
    widgets_changed: bool,
    groups_changed: bool,
    notch_changed: bool,
    gpu: Gpu,
    /// Solo si Windows tiene activadas las transparencias.
    blur: Option<Blur>,
    theme: Theme,
    catalog: Catalog,
    hotkey: Option<Hotkey>,
    windows_key: Option<WindowsKey>,
    volume_keys: Vec<Hotkey>,
    instance: HINSTANCE,
    controller: HWND,
    folder: PathBuf,
    config: Config,
    monitors: Vec<Monitor>,
    tasks: Tasks,
    volume: Option<Volume>,
    state: State,
    /// Giro de rueda que aún no llega a una muesca.
    wheel: i32,
}

impl Shell {
    pub fn new(instance: HINSTANCE, controller: HWND) -> Result<Self> {
        let folder = PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("Blazon");
        let (config, config_error) = match Config::load(&folder) {
            Ok(config) => (config, None),
            Err(error) => {
                let error = format!("{CONFIG_FILE}: {error}");
                log(&error);
                (Config::included(), Some(error))
            }
        };
        let mut tasks = Tasks::default();
        let volume = Volume::new(
            events::signal(Source::Level),
            events::signal(Source::AudioDevice),
        )
        .inspect_err(|error| log(&format!("sin control de volumen: {error}")))
        .ok();
        let mut theme = Theme::new();
        let mut state = State {
            palette: theme.palette(&config.colors),
            style: config.style.clone(),
            time: String::new(),
            date: String::new(),
            desktops: desktops::read(),
            carrying: false,
            update: None,
            network: network::read(),
            volume: volume.as_ref().and_then(Volume::level),
            windows: Vec::new(),
            pins: load_pins(&folder).unwrap_or_else(apps::windows_pins),
            opened: Vec::new(),
            badges: HashMap::new(),
            unread: Vec::new(),
            overlays: HashMap::new(),
            tray: Vec::new(),
            flashing: Vec::new(),
            config_error,
            shortcut_error: None,
        };
        state.set_windows(tasks.list());

        let mut shell = Self {
            settings: None,
            settings_changed: false,
            picked: channel(),
            launcher: None,
            panel: None,
            preview: None,
            preview_changed: false,
            rescued: HashMap::new(),
            reclaimed: (Instant::now(), 0),
            pressed_app: None,
            closing: None,
            held: None,
            docking: Docking::default(),
            peeking: false,
            updates: Updates::new(),
            lifted: None,
            indicator: None,
            tray: None,
            badges: Badges::watch(events::signal(Source::Badges)),
            launcher_changed: false,
            panel_changed: false,
            bars: Vec::new(),
            corners: Vec::new(),
            widgets: Widgets::new(&folder),
            groups: Groups::new(&folder),
            notch: Notch::new(&folder),
            frames: Frames::default(),
            widgets_changed: true,
            groups_changed: true,
            notch_changed: true,
            gpu: Gpu::new(&config.style)?,
            blur: None,
            theme,
            catalog: Catalog::new(),
            hotkey: None,
            windows_key: None,
            volume_keys: Vec::new(),
            instance,
            controller,
            folder,
            config,
            monitors: Vec::new(),
            tasks,
            volume,
            state,
            wheel: 0,
        };
        shell.dress();
        shell.update_clock();
        shell.update_hotkeys();
        shell.apply_config()?;
        shell.take_tray();

        signal::watch_folder(&shell.folder, events::signal(Source::Config));
        desktops::watch(events::signal(Source::Desktops));
        network::watch(events::signal(Source::Network));
        promoted::watch(events::signal(Source::Promoted));
        appearance::watch_wallpaper(events::signal(Source::Wallpaper));
        if shell.config.updates {
            shell.updates.check();
        }
        Ok(shell)
    }

    /// Atiende los eventos y presenta el resultado una sola vez.
    pub fn handle(&mut self, events: Vec<Event>) -> Result<()> {
        let mut changed = false;
        for event in events {
            changed |= self.react(event)?;
        }
        self.peek()?;
        if changed {
            for bar in &mut self.bars {
                bar.refresh(&self.gpu, &self.state)?;
            }
        }
        if (changed || self.launcher_changed)
            && let Some(launcher) = &mut self.launcher
        {
            launcher.draw(&self.gpu, &self.state)?;
        }
        self.launcher_changed = false;
        if (changed || self.panel_changed)
            && let Some(panel) = &mut self.panel
        {
            panel.draw(&self.gpu, &self.state)?;
        }
        self.panel_changed = false;
        if changed || self.preview_changed {
            self.draw_preview()?;
        }
        self.preview_changed = false;
        if self.settings_changed
            && let Some(settings) = &mut self.settings
        {
            settings.draw(&self.gpu, &self.state.time)?;
        }
        self.settings_changed = false;
        if changed || self.widgets_changed {
            self.widgets.refresh(&self.gpu, &self.state)?;
        }
        self.widgets_changed = false;
        if self.groups_changed {
            self.groups.refresh(&self.gpu, &self.state)?;
        }
        self.groups_changed = false;
        if changed || self.notch_changed {
            self.notch.refresh(&self.gpu, &self.state)?;
        }
        self.notch_changed = false;
        self.place_corners()?;
        self.gpu.present()
    }

    /// Devuelve si ha cambiado lo que muestran las barras.
    fn react(&mut self, event: Event) -> Result<bool> {
        Ok(match event {
            Event::Clock => {
                let changed = self.update_clock();
                self.settings_changed |= changed;
                changed
            }
            Event::Displays => {
                self.docking.clear();
                if monitors::all() == self.monitors {
                    for bar in &mut self.bars {
                        bar.reclaim(&self.gpu, &self.state)?;
                    }
                } else {
                    self.rebuild()?;
                }
                false
            }
            Event::ExplorerRestarted => {
                self.apply_config()?;
                self.take_tray();
                self.groups.explorer_restarted();
                false
            }
            Event::Windows => {
                self.docking.windows_changed();
                self.widgets.windows_changed();
                self.widgets_changed = true;
                self.groups.windows_changed();
                self.groups_changed = true;
                self.update_windows()?
            }
            Event::Flash(hwnd) => {
                let new = !self.state.flashing.contains(&hwnd)
                    && self
                        .state
                        .windows
                        .iter()
                        .any(|window| window.hwnd == hwnd && !window.active);
                if new {
                    self.state.flashing.push(hwnd);
                }
                new
            }
            Event::Desktops => {
                let changed = replace(&mut self.state.desktops, desktops::read());
                self.close_desktop();
                changed
            }
            Event::Level => self.update_volume(),
            Event::AudioDevice => {
                if let Some(volume) = &mut self.volume {
                    volume.reconnect();
                }
                self.update_volume()
            }
            Event::Network => replace(&mut self.state.network, network::read()),
            Event::Config => self.reload()?,
            Event::Icons => {
                let new = self.gpu.receive_icons();
                if new {
                    self.groups.touch();
                    self.groups_changed = true;
                    self.notch.touch();
                }
                new
            }
            Event::Dropped => {
                if self.groups.dropped() {
                    self.build_groups()?;
                }
                self.groups_changed = true;
                false
            }
            Event::Desktop => {
                if self.groups.receive(&self.gpu) {
                    self.build_groups()?;
                }
                self.groups.refresh(&self.gpu, &self.state)?;
                self.gpu.present()?;
                self.groups.hide_windows_icons();
                false
            }
            Event::Apps => {
                if self.catalog.receive()
                    && let Some(launcher) = &mut self.launcher
                {
                    launcher.search(&self.catalog);
                    self.launcher_changed = true;
                }
                false
            }
            Event::Tray => {
                let icons = self.tray.as_ref().map(Tray::icons).unwrap_or_default();
                let in_bar = |icons: &[TrayIcon]| {
                    let promoted = icons.iter().filter(|icon| icon.promoted);
                    let seen = promoted.map(|icon| (icon.key.clone(), icon.image.clone()));
                    seen.collect::<Vec<_>>()
                };
                let moved = in_bar(&icons) != in_bar(&self.state.tray);
                self.state.tray = icons;
                self.panel_changed = true;
                let overlays = self.tray.as_ref().map(Tray::overlays);
                replace(&mut self.state.overlays, overlays.unwrap_or_default()) || moved
            }
            Event::Promoted => {
                if let Some(tray) = &mut self.tray {
                    tray.reload_promoted();
                    events::signal(Source::Tray).send();
                }
                false
            }
            Event::Badges => {
                let badges::Found { badges, unread } = self.badges.get();
                self.state.unread = unread;
                let changed = replace(&mut self.state.badges, badges);
                self.notch.count(&self.state);
                self.notch_changed = true;
                changed
            }
            Event::Notch => {
                self.notch.receive();
                self.notch_changed = true;
                false
            }
            Event::Update => {
                self.updates.receive();
                let found = self.updates.found().map(|new| new.version.clone());
                let changed = replace(&mut self.state.update, found);
                self.update_settings();
                changed
            }
            Event::Claude => {
                self.notch.hear(&self.gpu, &self.state)?;
                self.notch_changed = true;
                false
            }
            Event::Stowed => {
                self.notch.stow(&self.gpu, &self.state)?;
                self.notch_changed = true;
                false
            }
            Event::Launcher => {
                self.toggle_launcher(monitor_under_pointer)?;
                false
            }
            Event::VolumeKey(key) => {
                let step = self.config.volume.step;
                if let Some(volume) = &self.volume {
                    match key {
                        VolumeKey::Up => volume.change(step),
                        VolumeKey::Down => volume.change(-step),
                        VolumeKey::Mute => volume.toggle_mute(),
                    }
                }
                self.show_indicator()?;
                false
            }
            Event::WidgetData => {
                self.widgets.receive();
                self.widgets_changed = true;
                false
            }
            Event::Panel => {
                if let Some(panel) = &mut self.panel {
                    panel.receive();
                    self.panel_changed = true;
                }
                false
            }
            Event::Files => {
                let picked: Vec<Picked> = self.picked.1.try_iter().collect();
                for file in picked {
                    self.receive_file(file);
                }
                false
            }
            Event::Tick(hwnd) => {
                if let Some(panel) = self.panel_at(hwnd) {
                    panel.tick();
                    self.panel_changed = true;
                } else if let Some(preview) = self.preview_at(hwnd) {
                    if preview.tick() {
                        self.close_preview();
                    }
                    self.preview_changed = true;
                } else if self.widgets.has(hwnd) {
                    self.widgets.tick(hwnd);
                    self.widgets_changed = true;
                } else if self.notch.has(hwnd) {
                    self.notch.tick(&self.gpu, &self.state)?;
                    self.notch_changed = true;
                } else if self.docking.has(hwnd) {
                    self.docking.tick();
                } else if self
                    .indicator
                    .as_ref()
                    .is_some_and(|open| open.hwnd() == hwnd)
                {
                    self.indicator = None;
                }
                false
            }
            Event::Press(hwnd, x, y) => {
                if let Some(panel) = self.panel_at(hwnd) {
                    let outcome = panel.press(x, y);
                    self.finish_panel(outcome)?;
                } else if let Some(settings) = self.settings_at(hwnd) {
                    let outcome = settings.press(x, y);
                    self.finish_settings(outcome)?;
                } else if self.notch.has(hwnd) {
                    self.notch.press(x, y);
                } else if self.groups.has(hwnd) {
                    self.groups.press(hwnd, x, y);
                } else if let Some(bar) = find(&mut self.bars, hwnd) {
                    self.lifted = match bar.action_at(x, y) {
                        Some(Action::App(app)) if self.state.desktops.count > 1 => {
                            Some((app.clone(), x, y))
                        }
                        _ => None,
                    };
                } else {
                    self.widgets.press(hwnd, x, y);
                }
                false
            }
            Event::Text(letter) => {
                if let Some(launcher) = &mut self.launcher {
                    launcher.text(&self.catalog, letter);
                    self.launcher_changed = true;
                } else if let Some(settings) = self.focused_settings() {
                    settings.text(letter);
                    self.settings_changed = true;
                } else if self.notch.is_writing() {
                    self.notch.text(letter);
                    self.notch_changed = true;
                } else if self.groups.is_writing() {
                    self.groups.text(letter);
                    self.groups_changed = true;
                } else {
                    self.widgets.text(letter);
                    self.widgets_changed = true;
                }
                false
            }
            Event::Key(key) => {
                if let Some(launcher) = &mut self.launcher {
                    let outcome = launcher.key(&self.catalog, key);
                    self.finish(outcome)?;
                } else if let Some(panel) = &mut self.panel {
                    let outcome = panel.key(key);
                    self.finish_panel(outcome)?;
                } else if let Some(settings) = self.focused_settings() {
                    let outcome = settings.key(key);
                    self.finish_settings(outcome)?;
                } else if self.notch.is_writing() {
                    self.notch.key(&self.gpu, key);
                    self.notch_changed = true;
                } else if self.groups.is_writing() {
                    self.groups.key(key);
                    self.groups_changed = true;
                } else {
                    self.widgets.key(&self.gpu, key);
                    self.widgets_changed = true;
                }
                false
            }
            Event::Dismiss(hwnd) => {
                if self.launcher_at(hwnd).is_some() {
                    self.close_launcher();
                } else if self.panel_at(hwnd).is_some() {
                    self.close_panel()?;
                } else if self.settings_at(hwnd).is_some() {
                    self.close_settings();
                } else if self.notch.has(hwnd) {
                    self.notch.dismiss();
                    self.notch_changed = true;
                } else if self.groups.has(hwnd) {
                    self.groups.dismiss(hwnd);
                    self.groups_changed = true;
                } else if self.widgets.has(hwnd) {
                    self.widgets.dismiss(hwnd);
                    self.widgets_changed = true;
                }
                false
            }
            Event::Appearance => {
                if appearance::has_transparency() != self.blur.is_some() {
                    self.rebuild()?;
                }
                let changed = self.update_palette()?;
                if changed {
                    self.update_settings();
                }
                changed
            }
            Event::Grabbed(hwnd) => {
                let windows = &self.state.windows;
                let known = windows.iter().any(|window| window.hwnd == hwnd);
                let useful = known && self.state.desktops.count > 1;
                self.held = useful.then(|| Held::new(hwnd)).flatten();
                self.docking.grab(hwnd, known && self.config.docking);
                false
            }
            Event::Carried(hwnd) => {
                let (x, y) = window::cursor();
                let over = self.bars.iter().any(|bar| bar.local(x, y).is_some());
                self.docking
                    .carry(&self.gpu, self.instance, &self.state, &self.monitors, !over)?;
                let held = self.held.as_ref().filter(|held| held.hwnd == hwnd);
                if !held.is_some_and(Held::is_moving) {
                    return Ok(false);
                }
                if !over && !self.state.carrying {
                    return Ok(false);
                }
                self.carry(over)?;
                false
            }
            Event::Released(hwnd) => {
                self.docking.release(&self.gpu, self.instance)?;
                let held = self.held.take().filter(|held| held.hwnd == hwnd);
                let target = self.desktop_under_pointer();
                if let (Some(held), Some(target)) = (held, target)
                    && held.is_moving()
                {
                    // Ha quedado debajo de la barra, medio fuera de la pantalla.
                    held.settle();
                    send_to_desktop(&[hwnd], target);
                }
                self.carry(false)?;
                false
            }
            Event::Unheld(hwnd) => {
                // Otra ventana ha tomado el ratón antes de soltarlo.
                if self.lifted.take().is_some() {
                    self.carry(false)?;
                }
                if self.settings_at(hwnd).is_some_and(Settings::cancel_drag) {
                    self.gpu.set_fonts(&self.config.style);
                    self.update_settings();
                }
                false
            }
            Event::Place(hwnd) => {
                if let Some(bar) = find(&mut self.bars, hwnd) {
                    bar.place(&self.gpu, &self.state)?;
                } else if let Some(settings) = &mut self.settings {
                    settings.rescale(&self.gpu)?;
                    self.settings_changed = true;
                }
                false
            }
            Event::Pointer(hwnd, x, y) => {
                if let Some(launcher) = self.launcher_at(hwnd) {
                    self.launcher_changed |= launcher.pointer(x, y);
                } else if let Some(panel) = self.panel_at(hwnd) {
                    if let Some(outcome) = panel.pointer(Some((x, y))) {
                        self.finish_panel(outcome)?;
                    }
                } else if let Some(settings) = self.settings_at(hwnd) {
                    if let Some(outcome) = settings.pointer(Some((x, y))) {
                        self.finish_settings(outcome)?;
                    }
                } else if self.notch.has(hwnd) {
                    self.notch.pointer(&self.gpu, &self.state, Some((x, y)))?;
                    self.notch_changed = true;
                } else if self.groups.has(hwnd) {
                    let at = Some((x, y));
                    self.groups.pointer(&self.gpu, hwnd, at, &self.monitors)?;
                    self.groups_changed = true;
                } else if self.widgets.has(hwnd) {
                    self.widgets.pointer(hwnd, Some((x, y)), &self.monitors)?;
                    self.widgets_changed = true;
                } else if let Some(preview) = self.preview_at(hwnd) {
                    self.preview_changed |= preview.pointer(Some((x, y)));
                } else if self.lifts(x, y) {
                    self.close_preview();
                    self.carry(true)?;
                } else if let Some(bar) = find(&mut self.bars, hwnd) {
                    bar.pointer(&self.gpu, &self.state, Some((x, y)))?;
                    self.point_app(hwnd)?;
                }
                false
            }
            Event::PointerLeft(hwnd) => {
                if let Some(panel) = self.panel_at(hwnd) {
                    self.panel_changed |= panel.pointer(None).is_some();
                } else if let Some(settings) = self.settings_at(hwnd) {
                    self.settings_changed |= settings.pointer(None).is_some();
                } else if self.notch.has(hwnd) {
                    self.notch.pointer(&self.gpu, &self.state, None)?;
                    self.notch_changed = true;
                } else if self.groups.has(hwnd) {
                    self.groups.pointer(&self.gpu, hwnd, None, &self.monitors)?;
                    self.groups_changed = true;
                } else if self.widgets.has(hwnd) {
                    self.widgets.pointer(hwnd, None, &self.monitors)?;
                    self.widgets_changed = true;
                } else if let Some(bar) = find(&mut self.bars, hwnd) {
                    bar.pointer(&self.gpu, &self.state, None)?;
                    if bar.autohides() {
                        events::schedule_hide(hwnd);
                    }
                    self.point_app(hwnd)?;
                } else if let Some(preview) = self.preview_at(hwnd) {
                    self.preview_changed |= preview.pointer(None);
                }
                false
            }
            Event::HideDue(hwnd) => {
                // Lo que ha abierto la barra sigue a su lado: se espera.
                if self.panel.is_none()
                    && self.launcher.is_none()
                    && self.preview.is_none()
                    && let Some(bar) = find(&mut self.bars, hwnd)
                {
                    bar.tuck()?;
                }
                false
            }
            Event::Click(hwnd, button, x, y) if self.launcher_at(hwnd).is_some() => {
                if let (Button::Left, Some(launcher)) = (button, &mut self.launcher) {
                    let outcome = launcher.click(x, y);
                    self.finish(outcome)?;
                }
                false
            }
            Event::Click(hwnd, button, x, y) if self.panel_at(hwnd).is_some() => {
                self.click_panel(button, x, y)?;
                false
            }
            Event::Click(hwnd, button, x, y) if self.preview_at(hwnd).is_some() => {
                self.click_preview(button, x, y);
                false
            }
            Event::Click(hwnd, button, x, y) if self.settings_at(hwnd).is_some() => {
                if let (Button::Left, Some(settings)) = (button, &mut self.settings) {
                    let outcome = settings.click(x, y);
                    self.finish_settings(outcome)?;
                }
                false
            }
            Event::Click(hwnd, button, x, y) if self.groups.has(hwnd) => {
                self.groups_changed = true;
                let outcome = self.groups.click(&self.gpu, hwnd, button, (x, y))?;
                if matches!(outcome, groups::Outcome::Menu) {
                    self.group_menu(hwnd)?;
                }
                false
            }
            Event::Click(hwnd, button, x, y) if self.notch.has(hwnd) => {
                self.notch_changed = true;
                self.click_notch(hwnd, button, (x, y))?;
                false
            }
            Event::Click(hwnd, button, x, y) if self.widgets.has(hwnd) => {
                self.click_widget(hwnd, button, x, y)?;
                false
            }
            Event::Click(hwnd, Button::Left, ..)
                if self.lifted.is_some() && self.state.carrying =>
            {
                if let (Some((app, ..)), Some(target)) =
                    (self.lifted.take(), self.desktop_under_pointer())
                {
                    let windows = self.state.windows_of(&app, self.tasks_monitor(hwnd));
                    let handles: Vec<HWND> = windows.iter().map(|window| window.hwnd).collect();
                    send_to_desktop(&handles, target);
                }
                self.carry(false)?;
                false
            }
            Event::Click(hwnd, button, x, y) => {
                self.lifted = None;
                let bar = find(&mut self.bars, hwnd);
                let action = bar.and_then(|bar| bar.action_at(x, y)).cloned();
                self.close_preview();
                self.pressed_app = match &action {
                    Some(Action::App(app)) => Some(app.clone()),
                    _ => None,
                };
                if let (Button::Left, Some(Action::App(app)), Some(launcher)) =
                    (button, &action, &mut self.launcher)
                    && !self.state.windows_of(app, None).is_empty()
                {
                    launcher.forget_previous();
                }
                if (button, &action) != (Button::Left, &Some(Action::Launcher)) {
                    self.close_launcher();
                }
                // Pulsar lo que lo abrió lo cierra, y lo demás lo cambia.
                let open = self.panel.as_ref().map(Panel::kind);
                self.close_panel()?;
                let wanted = action.as_ref().and_then(panel_of);
                if button == Button::Left && wanted.is_some() && wanted == open {
                    return Ok(false);
                }
                self.click(hwnd, button, action)?
            }
            Event::Wheel(hwnd, delta) => {
                self.wheel(hwnd, delta)?;
                false
            }
        })
    }

    /// Si el icono pulsado ya se está arrastrando.
    fn lifts(&self, x: i32, y: i32) -> bool {
        const SLACK: i32 = 8;
        self.lifted.as_ref().is_some_and(|&(_, from_x, from_y)| {
            self.state.carrying || (x - from_x).abs().max((y - from_y).abs()) > SLACK
        })
    }

    /// Enseña dónde soltar lo que se arrastra, o deja las barras como estaban.
    fn carry(&mut self, carrying: bool) -> Result<()> {
        if self.state.carrying != carrying {
            self.state.carrying = carrying;
            for bar in &mut self.bars {
                bar.refresh(&self.gpu, &self.state)?;
            }
            if !carrying {
                self.hide_bars();
            }
        }
        let (x, y) = window::cursor();
        for bar in &mut self.bars {
            let at = bar.local(x, y);
            bar.pointer(&self.gpu, &self.state, at)?;
        }
        Ok(())
    }

    /// El que se señala, si no es el actual.
    fn desktop_under_pointer(&self) -> Option<usize> {
        let (x, y) = window::cursor();
        self.bars.iter().find_map(|bar| {
            let (x, y) = bar.local(x, y)?;
            match bar.action_at(x, y) {
                Some(&Action::Desktop(index)) if index != self.state.desktops.current => {
                    Some(index)
                }
                _ => None,
            }
        })
    }

    fn click(&mut self, hwnd: HWND, button: Button, action: Option<Action>) -> Result<bool> {
        if let Some(Action::Icon(key)) = &action {
            let mut icons = self.state.tray.iter();
            if let Some(icon) = icons.find(|icon| icon.key == *key) {
                let press = match button {
                    Button::Left => Press::Left,
                    Button::Middle => Press::Middle,
                    Button::Right => Press::Right,
                };
                press_icon(icon, press);
            }
            return Ok(false);
        }
        match (button, action) {
            (Button::Left, Some(action)) => match action {
                Action::Launcher => {
                    let bar = self.bars.iter().find(|bar| bar.hwnd() == hwnd);
                    let handle = bar.map(Bar::monitor);
                    self.toggle_launcher(|monitor| Some(monitor.handle) == handle)?;
                }
                Action::Desktop(index) => desktops::switch_to(index),
                Action::Desktops => self.open_panel(hwnd, &action)?,
                Action::App(app) => self.use_app(hwnd, &app),
                // Con la barra de Windows a la vista, la bandeja es la suya.
                Action::Tray if self.tray.is_none() => keys::hidden_icons(),
                Action::Tray | Action::Network | Action::Volume | Action::Clock => {
                    self.open_panel(hwnd, &action)?;
                }
                Action::Icon(_) => {}
                Action::Session => session_menu(hwnd),
                Action::EditConfig => self.edit_config(),
                Action::Update => self.open_update()?,
            },
            (Button::Middle, Some(Action::App(app))) => launch(app),
            (Button::Middle, Some(Action::Launcher)) => keys::start_menu(),
            (Button::Middle, Some(Action::Volume)) => {
                if let Some(volume) = &self.volume {
                    volume.toggle_mute();
                }
                self.show_indicator()?;
            }
            (Button::Right, Some(Action::App(app))) => return Ok(self.app_menu(hwnd, &app)),
            (Button::Right, Some(Action::Network)) => launch("ms-settings:network".into()),
            (Button::Right, Some(Action::Volume)) => launch("ms-settings:sound".into()),
            (Button::Right, Some(Action::Clock)) => launch("ms-settings:dateandtime".into()),
            (Button::Right, _) => self.bar_menu(hwnd)?,
            (Button::Left | Button::Middle, _) => {}
        }
        Ok(false)
    }

    fn panel_at(&mut self, hwnd: HWND) -> Option<&mut Panel> {
        self.panel.as_mut().filter(|open| open.hwnd() == hwnd)
    }

    /// Junto al elemento de la barra que lo pide.
    fn open_panel(&mut self, bar: HWND, action: &Action) -> Result<()> {
        let bar = self.bars.iter().find(|open| open.hwnd() == bar);
        let anchor = bar.and_then(|bar| bar.anchor(action));
        if let (Some(anchor), Some(kind)) = (anchor, panel_of(action)) {
            self.show_panel(kind, anchor)?;
        }
        Ok(())
    }

    fn show_panel(&mut self, kind: Kind, anchor: Anchor) -> Result<()> {
        self.panel = Some(Panel::open(
            &self.gpu,
            self.blur.as_ref(),
            self.instance,
            self.config.launcher.clone(),
            kind,
            anchor,
            &self.state,
        )?);
        Ok(())
    }

    fn settings_at(&mut self, hwnd: HWND) -> Option<&mut Settings> {
        self.settings.as_mut().filter(|open| open.hwnd() == hwnd)
    }

    fn focused_settings(&mut self) -> Option<&mut Settings> {
        self.settings.as_mut().filter(|open| open.has_focus())
    }

    /// En el monitor del puntero, o donde ya estén.
    /// Los ajustes, por donde se ven las novedades y se actualiza.
    fn open_update(&mut self) -> Result<()> {
        self.open_settings()?;
        if let Some(settings) = &mut self.settings {
            settings.turn_to(Page::System);
            self.settings_changed = true;
        }
        Ok(())
    }

    fn open_settings(&mut self) -> Result<()> {
        if self.settings.is_none() {
            let monitor = self
                .monitors
                .iter()
                .find(|monitor| monitor_under_pointer(monitor));
            let Some(&monitor) = monitor.or(self.monitors.first()) else {
                return Ok(());
            };
            let facts = self.facts();
            let mut settings = Settings::open(
                &self.gpu,
                self.instance,
                monitor,
                self.config.clone(),
                self.state.palette,
                facts,
            )?;
            settings.draw(&self.gpu, &self.state.time)?;
            self.gpu.present()?;
            self.settings = Some(settings);
        }
        if let Some(settings) = &self.settings {
            settings.focus();
        }
        Ok(())
    }

    fn facts(&mut self) -> Facts {
        let mut samples = Vec::new();
        for name in themes(&self.folder) {
            // Uno con errores no se puede elegir.
            let change = Change::own("", "theme", name.as_str());
            let Ok(config) = Config::preview(&self.folder, &change) else {
                continue;
            };
            samples.push(Sample {
                label: capitalized(&name),
                palette: self.theme.palette(&config.colors),
                family: Family {
                    name: config.style.display,
                    weight: config.style.display_weight,
                    italic: config.style.display_italic,
                },
                active: name == self.config.theme,
                name,
            });
        }
        let fonts = |known: &[&str], current: &str| {
            let installed = known.iter().filter(|name| self.gpu.has_font(name));
            let mut fonts: Vec<String> = installed.map(|name| (*name).to_owned()).collect();
            if !fonts.iter().any(|name| name == current) {
                fonts.insert(0, current.to_owned());
            }
            fonts
        };
        Facts {
            themes: samples,
            layouts: layouts(&self.folder)
                .into_iter()
                .map(|name| (shown(&name), name))
                .collect(),
            origin: theme_origin(&self.folder, &self.config.theme),
            startup: startup::is_enabled(),
            update: self.updates.status.clone(),
            text_fonts: fonts(&TEXT_FONTS, &self.config.style.font),
            display_fonts: fonts(&DISPLAY_FONTS, &self.config.style.display),
        }
    }

    /// Los ajustes abiertos enseñan lo que hay guardado.
    fn update_settings(&mut self) {
        if self.settings.is_none() {
            return;
        }
        let facts = self.facts();
        if let Some(settings) = &mut self.settings {
            settings.update(&self.config, self.state.palette, facts);
            self.settings_changed = true;
        }
    }

    fn close_settings(&mut self) {
        self.settings = None;
        // Una vista previa a medias no se queda en las barras.
        self.gpu.set_fonts(&self.config.style);
    }

    fn finish_settings(&mut self, outcome: settings::Outcome) -> Result<()> {
        self.settings_changed = true;
        let act = match outcome {
            settings::Outcome::Stay => return Ok(()),
            settings::Outcome::Close => {
                self.close_settings();
                return Ok(());
            }
            settings::Outcome::Preview(change) => {
                self.preview(&change);
                return Ok(());
            }
            settings::Outcome::Run(act) => act,
        };
        match act {
            // De estas se encarga la propia ventana.
            Act::Page(_) | Act::Slot(_) => {}
            Act::Set(set) => {
                // El archivo tarda un momento en dar la vuelta: se enseña ya.
                self.preview(&set);
                self.save(&set);
            }
            Act::SaveAs(name) => match save_theme_as(&self.folder, &self.config.theme, &name) {
                Ok(name) => {
                    if self.save(&Change::own("", "theme", name)) {
                        self.note("Guardado. Ahora usas este tema");
                    }
                }
                Err(NameError::Invalid) => {
                    self.note("El nombre solo puede llevar letras, números y espacios");
                }
                Err(NameError::Taken) => self.note("Ya hay un tema con ese nombre"),
                Err(NameError::Failed) => self.note("No se pudo guardar el tema"),
            },
            Act::Restore => self.drop_theme("Perder mis cambios", None),
            Act::Delete => {
                let first = themes(&self.folder).into_iter().next();
                self.drop_theme("Eliminar el tema", first);
            }
            Act::Import => self.pick_file(None),
            Act::Export => self.pick_file(Some(self.config.theme.clone())),
            Act::EditWidgets => {
                if let Some(settings) = &self.settings {
                    let (x, y) = window::cursor();
                    let monitor = self
                        .monitors
                        .iter()
                        .find(|monitor| monitor.rect.contains(x, y));
                    let rect = window::area(settings.hwnd());
                    if let Some(&monitor) = monitor.or(self.monitors.first()) {
                        // Los ajustes taparían los widgets.
                        self.close_settings();
                        self.edit_widgets(beside(monitor, rect))?;
                    }
                }
            }
            Act::EditConfig => self.edit_config(),
            Act::CheckUpdates => {
                self.updates.check();
                self.update_settings();
            }
            Act::Update => {
                self.updates.install();
                self.update_settings();
            }
            Act::Startup(on) => {
                if let Err(error) = startup::set(on) {
                    log(&format!("no se pudo cambiar el inicio: {error}"));
                }
                self.update_settings();
            }
        }
        Ok(())
    }

    /// Enseña un cambio en la ventana de ajustes, sin guardarlo.
    fn preview(&mut self, change: &Change) {
        let Ok(config) = Config::preview(&self.folder, change) else {
            return;
        };
        self.gpu.set_fonts(&config.style);
        let palette = self.theme.palette(&config.colors);
        if let Some(settings) = &mut self.settings {
            settings.show(config, palette);
        }
    }

    /// Al guardarse el archivo, el vigilante aplica el cambio. Devuelve si se
    /// ha guardado.
    fn save(&mut self, set: &Change) -> bool {
        if let Err(error) = change(&self.folder, &self.config.theme, set) {
            log(&format!("no se pudo guardar {}: {error}", set.key));
            self.note("No se pudo guardar el cambio");
            self.update_settings();
            return false;
        }
        // Lo que se toque a continuación ya es del tema nuevo, no del anterior.
        if set.section.is_empty()
            && set.key == "theme"
            && let Err(error) = self.reload()
        {
            log(&format!("no se pudo aplicar el tema: {error}"));
        }
        true
    }

    fn note(&mut self, note: &'static str) {
        if let Some(settings) = &mut self.settings {
            settings.set_note(note);
            self.settings_changed = true;
        }
    }

    /// Borra el archivo del tema puesto, si se confirma, y pasa a `next`.
    fn drop_theme(&mut self, question: &str, next: Option<String>) {
        let Some(hwnd) = self.settings.as_ref().map(Settings::hwnd) else {
            return;
        };
        let name = self.config.theme.clone();
        let entries = vec![
            Entry::Command(question.into(), true),
            Entry::Command("Cancelar".into(), false),
        ];
        if menu::show(hwnd, entries) != Some(true) {
            return;
        }
        // Sin cambiar antes a otro, la configuración pediría uno que no existe.
        if let Some(next) = next
            && !self.save(&Change::own("", "theme", next))
        {
            return;
        }
        if let Err(error) = remove_theme(&self.folder, &name) {
            log(&format!("no se pudo borrar el tema {name}: {error}"));
            self.note("No se pudo borrar");
        }
    }

    /// Pregunta qué archivo importar, o dónde exportar el tema `export`.
    fn pick_file(&self, export: Option<String>) {
        let Some(hwnd) = self.settings.as_ref().map(Settings::hwnd) else {
            return;
        };
        let (owner, sender) = (hwnd.0 as isize, self.picked.0.clone());
        let signal = events::signal(Source::Files);
        in_background(move || {
            let owner = HWND(owner as _);
            let filter = dialogs::Filter {
                name: "Tema de Blazon",
                extension: "toml",
            };
            let picked = match export {
                None => dialogs::open(owner, &filter).map(Picked::Import),
                Some(name) => {
                    dialogs::save(owner, &filter, &name).map(|file| Picked::Export(name, file))
                }
            };
            if let Some(picked) = picked
                && sender.send(picked).is_ok()
            {
                signal.send();
            }
        });
    }

    fn receive_file(&mut self, file: Picked) {
        match file {
            Picked::Export(name, file) => match export_theme(&self.folder, &name, &file) {
                Ok(()) => self.note("Exportado. Ya puedes compartir el archivo"),
                Err(error) => {
                    log(&format!("no se pudo exportar: {error}"));
                    self.note("No se pudo escribir ahí");
                }
            },
            Picked::Import(file) => match import_theme(&self.folder, &file) {
                Ok(name) => {
                    if self.save(&Change::own("", "theme", name)) {
                        self.note("Importado. Ahora usas este tema");
                    }
                }
                Err(ImportError::NotATheme) => self.note("Ese archivo no es un tema de Blazon"),
                Err(ImportError::Failed) => self.note("No se pudo leer el archivo"),
            },
        }
    }

    /// Lo que se puede elegir y lo que está puesto.
    fn looks(&self) -> Looks {
        let options = |names: Vec<String>, current: &str, label: fn(&str) -> String| {
            let option = |name: String| (label(&name), name.clone(), name == current);
            names.into_iter().map(option).collect()
        };
        let position = self.config.position;
        let side = |label: &str, value: &str, it: Position| {
            (label.to_owned(), value.to_owned(), it == position)
        };
        vec![
            (
                Setting::Theme,
                options(themes(&self.folder), &self.config.theme, capitalized),
            ),
            (
                Setting::Layout,
                options(layouts(&self.folder), &self.config.layout, shown),
            ),
            (
                Setting::Position,
                vec![
                    side("Arriba", "top", Position::Edge(EdgeName::Top)),
                    side("Abajo", "bottom", Position::Edge(EdgeName::Bottom)),
                    side("Izquierda", "left", Position::Edge(EdgeName::Left)),
                    side("Derecha", "right", Position::Edge(EdgeName::Right)),
                    side("La de la distribución", "auto", Position::Auto),
                ],
            ),
            (
                Setting::Windows,
                [
                    ("Borde y título", "full", WindowFrames::Full),
                    ("Solo el borde", "border", WindowFrames::Border),
                    ("Como las pone Windows", "none", WindowFrames::None),
                ]
                .map(|(label, value, it)| (label.into(), value.into(), it == self.config.windows))
                .into(),
            ),
        ]
    }

    fn close_panel(&mut self) -> Result<()> {
        if let Some(panel) = self.panel.take() {
            panel.close();
            // Los widgets se editan mientras su panel está abierto.
            self.widgets.edit(false)?;
            self.widgets_changed = true;
            self.hide_bars();
        }
        Ok(())
    }

    fn preview_at(&mut self, hwnd: HWND) -> Option<&mut Preview> {
        self.preview.as_mut().filter(|open| open.hwnd() == hwnd)
    }

    /// Prepara, cambia o retira las miniaturas según lo que se señala en esa
    /// barra.
    fn point_app(&mut self, hwnd: HWND) -> Result<()> {
        let Some(bar) = self.bars.iter().find(|bar| bar.hwnd() == hwnd) else {
            return Ok(());
        };
        let scope = bar.tasks_monitor();
        let pointed = match bar.hovered() {
            Some(action @ Action::App(app)) => bar.anchor(action).map(|anchor| (app, anchor)),
            _ => None,
        };
        if pointed.as_ref().map(|(app, _)| *app) != self.pressed_app.as_ref() {
            self.pressed_app = None;
        }
        let busy = !self.config.previews
            || self.state.carrying
            || self.panel.is_some()
            || self.pressed_app.is_some();
        let pointed = pointed
            .filter(|(app, _)| !busy && !self.state.windows_of(app, scope).is_empty())
            .map(|(app, anchor)| (app.clone(), anchor));
        match (pointed, &mut self.preview) {
            (Some((app, anchor)), Some(preview)) => {
                self.preview_changed |= preview.point(&app, anchor, scope);
            }
            (Some((app, anchor)), None) => {
                self.preview = Some(Preview::new(
                    &self.gpu,
                    self.blur.as_ref(),
                    self.instance,
                    self.config.launcher.clone(),
                    app,
                    (anchor, scope),
                )?);
            }
            (None, Some(preview)) => {
                if preview.leave() {
                    self.close_preview();
                }
            }
            (None, None) => {}
        }
        Ok(())
    }

    fn draw_preview(&mut self) -> Result<()> {
        if let Some(preview) = &mut self.preview
            && !preview.draw(&self.gpu, &self.state)?
        {
            // Se ha cerrado la última ventana.
            self.close_preview();
        }
        Ok(())
    }

    fn close_preview(&mut self) {
        if self.preview.take().is_some() {
            self.hide_bars();
        }
    }

    fn click_preview(&mut self, button: Button, x: i32, y: i32) {
        let spot = self
            .preview
            .as_ref()
            .and_then(|preview| preview.spot_at(x, y));
        match (button, spot) {
            (Button::Left, Some(Spot::Window(hwnd))) => {
                self.close_preview();
                tasks::activate(hwnd);
            }
            (Button::Left, Some(Spot::Close(hwnd)))
            | (Button::Middle, Some(Spot::Window(hwnd) | Spot::Close(hwnd))) => tasks::close(hwnd),
            _ => {}
        }
    }

    /// Las que se ocultan solas, si el puntero ya no está en ellas.
    fn hide_bars(&self) {
        for bar in self.bars.iter().filter(|bar| bar.autohides()) {
            events::schedule_hide(bar.hwnd());
        }
    }

    fn click_panel(&mut self, button: Button, x: i32, y: i32) -> Result<()> {
        let Some(panel) = &mut self.panel else {
            return Ok(());
        };
        let press = match button {
            Button::Left => {
                let outcome = panel.click(x, y);
                return self.finish_panel(outcome);
            }
            Button::Middle => Press::Middle,
            Button::Right => Press::Right,
        };
        if let Some(icon) = panel.tray_at(x, y) {
            press_icon(icon, press);
        }
        Ok(())
    }

    fn finish_panel(&mut self, outcome: panel::Outcome) -> Result<()> {
        self.panel_changed = true;
        let command = match outcome {
            panel::Outcome::Stay => return Ok(()),
            panel::Outcome::Close => return self.close_panel(),
            panel::Outcome::Tray(icon) => {
                press_icon(&icon, Press::Left);
                return Ok(());
            }
            panel::Outcome::Run(command) => command,
        };
        match command {
            panel::Command::Level(Target::Master, percent) => {
                if let Some(volume) = &self.volume {
                    volume.set(percent);
                }
            }
            panel::Command::Mute(Target::Master) => {
                if let Some(volume) = &self.volume {
                    volume.toggle_mute();
                }
            }
            panel::Command::Open(target) => {
                self.close_panel()?;
                launch(target.into());
            }
            panel::Command::Notifications => {
                self.close_panel()?;
                keys::notifications();
            }
            panel::Command::Done => self.close_panel()?,
            panel::Command::Desktop(index) => {
                self.leave_desktop()?;
                desktops::switch_to(index);
            }
            panel::Command::NewDesktop => {
                self.leave_desktop()?;
                desktops::create();
            }
            panel::Command::RemoveDesktop(index) => {
                self.leave_desktop()?;
                let Desktops { count, current } = desktops::read();
                self.closing = Some(Closing {
                    index,
                    back: current,
                    count,
                    asked: Instant::now(),
                    sent: false,
                });
                desktops::switch_to(index);
                self.close_desktop();
            }
            panel::Command::AddWidget(kind) => self.add_widget(kind)?,
            other => {
                if let Some(panel) = &mut self.panel {
                    panel.run(other);
                }
            }
        }
        Ok(())
    }

    /// Cierra el panel antes de pasar a otro escritorio.
    fn leave_desktop(&mut self) -> Result<()> {
        if let Some(panel) = &mut self.panel {
            panel.forget_previous();
        }
        self.close_panel()
    }

    /// Windows solo cierra el escritorio actual: hay que ir a él y volver.
    fn close_desktop(&mut self) {
        const PATIENCE: Duration = Duration::from_secs(3);
        let Some(closing) = &mut self.closing else {
            return;
        };
        let Desktops { count, current } = self.state.desktops;
        if closing.asked.elapsed() > PATIENCE {
            self.closing = None;
        } else if !closing.sent && count == closing.count && current == closing.index {
            closing.sent = true;
            desktops::close_current();
        } else if closing.sent && count < closing.count && desktops::is_settled() {
            let Closing { index, back, .. } = *closing;
            self.closing = None;
            if back != index {
                desktops::switch_to(back - usize::from(back > index));
            }
        }
    }

    fn edit_widgets(&mut self, anchor: Anchor) -> Result<()> {
        self.close_panel()?;
        self.widgets.edit(true)?;
        self.widgets_changed = true;
        self.show_panel(Kind::Widgets, anchor)
    }

    /// En el monitor donde está abierto el panel.
    fn add_widget(&mut self, kind: WidgetKind) -> Result<()> {
        let Some(monitor) = self.panel.as_ref().map(Panel::monitor) else {
            return Ok(());
        };
        let index = self.monitors.iter().position(|known| *known == monitor);
        let area = free_area(&self.bars, &monitor);
        self.widgets
            .add(kind, index.unwrap_or_default() + 1, monitor, area);
        self.build_widgets()
    }

    fn build_widgets(&mut self) -> Result<()> {
        self.widgets_changed = true;
        self.widgets.build(
            &self.gpu,
            self.blur.as_ref(),
            self.instance,
            &self.config.widgets,
            &self.monitors,
        )?;
        self.widgets.windows_changed();
        self.widgets.refresh(&self.gpu, &self.state)
    }

    fn build_groups(&mut self) -> Result<()> {
        self.groups_changed = true;
        let taken = self.widgets.rects();
        let first = self.monitors.first();
        self.groups.build(&Ground {
            gpu: &self.gpu,
            blur: self.blur.as_ref(),
            instance: self.instance,
            style: &self.config.widgets,
            monitors: &self.monitors,
            free: first.map_or_else(Rect::default, |monitor| free_area(&self.bars, monitor)),
            taken: &taken,
        })
    }

    /// En el monitor principal, por encima de su barra.
    fn build_notch(&mut self) -> Result<()> {
        self.notch_changed = true;
        let main = self.monitors.iter().find(|monitor| monitor.is_primary());
        let main = main.or(self.monitors.first()).copied();
        let place = main.map(|monitor| {
            let strip = free_area(&self.bars, &monitor).top - monitor.rect.top;
            (monitor, (strip > 0).then_some(strip))
        });
        let lined = self.config.corners == 0;
        self.notch.build(&self.gpu, self.instance, place, lined)?;
        let home = self.notch.monitor().map(|monitor| monitor.handle);
        for bar in &mut self.bars {
            let top = bar
                .docked_strip()
                .is_some_and(|(edge, _)| edge == Edge::Top);
            let hollow = top && home == Some(bar.monitor());
            bar.set_hollow(&self.gpu, &self.state, hollow)?;
        }
        self.cover_notch()
    }

    fn cover_notch(&mut self) -> Result<()> {
        let monitor = self.notch.monitor();
        let covered = monitor.is_some_and(|monitor| self.is_covered(monitor.handle));
        self.notch.set_covered(covered)
    }

    fn is_covered(&self, monitor: HMONITOR) -> bool {
        !self.peeking && self.state.is_covered(monitor)
    }

    /// Con el buscador abierto se ve todo, también sobre un juego. Dura hasta
    /// que se termina con lo que se haya abierto desde ahí.
    fn peek(&mut self) -> Result<()> {
        let busy = self.panel.is_some() || self.notch.is_writing();
        let peeking = self.launcher.is_some() || (self.peeking && busy);
        if std::mem::replace(&mut self.peeking, peeking) != peeking {
            self.notch_changed = true;
            if !peeking {
                self.close_preview();
            }
            self.cover_all()?;
        }
        Ok(())
    }

    /// Barras, esquinas y notch se apartan de lo que está a pantalla completa.
    fn cover_all(&mut self) -> Result<()> {
        let covered: Vec<bool> = self
            .bars
            .iter()
            .map(|bar| self.is_covered(bar.monitor()))
            .collect();
        for (bar, covered) in self.bars.iter_mut().zip(covered) {
            bar.set_covered(&self.gpu, &self.state, covered)?;
        }
        let covered: Vec<bool> = self
            .corners
            .iter()
            .map(|corners| self.is_covered(corners.monitor()))
            .collect();
        for (corners, covered) in self.corners.iter_mut().zip(covered) {
            corners.set_covered(covered)?;
        }
        self.cover_notch()
    }

    fn click_notch(&mut self, hwnd: HWND, button: Button, at: (i32, i32)) -> Result<()> {
        match self.notch.click(&self.gpu, &self.state, button, at) {
            notch::Outcome::Done => {}
            notch::Outcome::Open(path) => launch(path),
            notch::Outcome::App(app) => match self.state.windows_of(&app, None).first() {
                Some(window) => tasks::activate(window.hwnd),
                None => launch(app),
            },
            notch::Outcome::Calendar => {
                let open = self.panel.as_ref().map(Panel::kind) == Some(Kind::Calendar);
                self.close_panel()?;
                if let (false, Some(monitor), Some(place)) =
                    (open, self.notch.monitor(), self.notch.area())
                {
                    let anchor = Anchor {
                        edge: Edge::Top,
                        bar: place,
                        item: place,
                        monitor,
                    };
                    self.show_panel(Kind::Calendar, anchor)?;
                }
            }
            notch::Outcome::Menu(file) => self.notch_menu(hwnd, file)?,
        }
        Ok(())
    }

    fn notch_menu(&mut self, hwnd: HWND, file: Option<usize>) -> Result<()> {
        #[derive(Clone, Copy)]
        enum Choice {
            Open,
            Folder,
            Forget,
            Empty,
            Clear,
            Notifications,
            Claude,
            Off,
        }
        const CLAUDE: &str = "Avisos de Claude Code aquí";
        let connected = connect::is_connected();
        let path = file.and_then(|index| self.notch.files().get(index));
        let path = path.cloned();
        let mut entries = Vec::new();
        if path.is_some() {
            entries.extend([
                Entry::Command("Abrir".into(), Choice::Open),
                Entry::Command("Abrir su carpeta".into(), Choice::Folder),
                Entry::Command("Quitar de la repisa, sin borrarlo".into(), Choice::Forget),
                Entry::Separator,
            ]);
        }
        if !self.notch.files().is_empty() {
            let label = "Vaciar la repisa, sin borrar nada";
            entries.push(Entry::Command(label.into(), Choice::Empty));
        }
        if self.notch.has_alerts() {
            let label = "Limpiar todos los avisos";
            entries.push(Entry::Command(label.into(), Choice::Clear));
        }
        entries.extend([
            Entry::Command("Centro de notificaciones".into(), Choice::Notifications),
            Entry::Separator,
            if connected {
                Entry::Checked(CLAUDE.into(), Choice::Claude)
            } else {
                Entry::Command(CLAUDE.into(), Choice::Claude)
            },
            Entry::Command("Quitar el notch".into(), Choice::Off),
        ]);
        match (menu::show(hwnd, entries), path) {
            (Some(Choice::Open), Some(path)) => launch(path),
            (Some(Choice::Folder), Some(path)) => {
                if let Some(folder) = Path::new(&path).parent() {
                    launch(folder.display().to_string());
                }
            }
            (Some(Choice::Forget), Some(_)) => self.notch.forget(file),
            (Some(Choice::Empty), _) => self.notch.forget(None),
            (Some(Choice::Clear), _) => self.notch.clear_alerts(&self.state, None),
            (Some(Choice::Notifications), _) => keys::notifications(),
            (Some(Choice::Claude), _) => {
                if (connected || confirms_claude(hwnd))
                    && let Err(error) = connect::set(!connected)
                {
                    log(&format!("claude code: {error:#}"));
                    let entries = vec![Entry::Command(format!("No se pudo: {error}"), ())];
                    menu::show(hwnd, entries);
                }
            }
            (Some(Choice::Off), _) => self.toggle_notch()?,
            _ => {}
        }
        Ok(())
    }

    fn toggle_notch(&mut self) -> Result<()> {
        self.notch.enable(!self.notch.is_enabled());
        self.build_notch()
    }

    /// Sustituye los iconos de Windows por los grupos, o al revés.
    fn toggle_groups(&mut self) -> Result<()> {
        self.groups.enable(!self.groups.is_enabled());
        self.build_groups()
    }

    fn group_menu(&mut self, hwnd: HWND) -> Result<()> {
        #[derive(Clone, Copy)]
        enum Choice {
            Fold,
            New,
            Rename,
            Remove,
            Reset,
            Off,
        }
        let fold = if self.groups.is_folded(hwnd) {
            "Desplegar"
        } else {
            "Plegar"
        };
        let mut entries = vec![
            Entry::Command("Nuevo grupo".into(), Choice::New),
            Entry::Command("Cambiar el nombre".into(), Choice::Rename),
            Entry::Command(fold.into(), Choice::Fold),
            Entry::Separator,
            Entry::Command("Ordenar todo por categorías".into(), Choice::Reset),
            Entry::Command("Volver a los iconos de Windows".into(), Choice::Off),
        ];
        if self.groups.can_remove(hwnd) {
            // Los archivos se quedan: pasan a otro grupo.
            let label = "Quitar el grupo, sin borrar lo que tiene";
            entries.insert(3, Entry::Command(label.into(), Choice::Remove));
        }
        match menu::show(hwnd, entries) {
            Some(Choice::New) => {
                self.groups.add(hwnd);
                self.build_groups()?;
                self.groups.name_last();
                Ok(())
            }
            Some(Choice::Rename) => {
                self.groups.rename(hwnd);
                Ok(())
            }
            Some(Choice::Remove) => {
                self.groups.remove(hwnd);
                self.build_groups()
            }
            Some(Choice::Reset) if confirms_reset(hwnd) => {
                self.groups.reset();
                self.build_groups()
            }
            Some(Choice::Fold) => self.groups.fold(&self.gpu, hwnd),
            Some(Choice::Off) => self.toggle_groups(),
            Some(Choice::Reset) | None => Ok(()),
        }
    }

    fn click_widget(&mut self, hwnd: HWND, button: Button, x: i32, y: i32) -> Result<()> {
        self.widgets_changed = true;
        match button {
            Button::Left => {
                // Una nota escrita no se recupera: se pregunta antes.
                if self.widgets.click(&self.gpu, hwnd, x, y)
                    && (!self.widgets.has_text(hwnd) || confirms_removal(hwnd))
                {
                    self.widgets.remove(hwnd);
                }
            }
            Button::Right if !self.widgets.is_editing() => {
                let remove = if self.widgets.has_text(hwnd) {
                    "Quitar la nota y su texto"
                } else {
                    "Quitar"
                };
                #[derive(Clone, Copy)]
                enum Choice {
                    Edit,
                    Design,
                    Remove,
                }
                let mut entries = vec![
                    Entry::Command("Mover y añadir widgets".into(), Choice::Edit),
                    Entry::Separator,
                    Entry::Command(remove.into(), Choice::Remove),
                ];
                if self.widgets.has_designs(hwnd) {
                    entries.insert(1, Entry::Command("Otro diseño".into(), Choice::Design));
                }
                match menu::show(hwnd, entries) {
                    Some(Choice::Remove) => self.widgets.remove(hwnd),
                    Some(Choice::Design) => self.widgets.change_design(hwnd),
                    Some(Choice::Edit) => {
                        if let Some((monitor, rect)) = self.widgets.place_of(hwnd) {
                            self.edit_widgets(beside(monitor, rect))?;
                        }
                    }
                    None => {}
                }
            }
            Button::Right => self.widgets.change_design(hwnd),
            Button::Middle => {}
        }
        Ok(())
    }

    /// Enseña el volumen en el monitor del puntero, salvo que ya se vea en el
    /// panel de sonido.
    fn show_indicator(&mut self) -> Result<()> {
        let seen = self.panel.as_ref().map(Panel::kind) == Some(Kind::Sound);
        let level = self.volume.as_ref().and_then(Volume::level);
        let (Some(level), true, false) = (level, self.config.volume.indicator, seen) else {
            return Ok(());
        };
        let monitor = self
            .monitors
            .iter()
            .find(|monitor| monitor_under_pointer(monitor));
        let Some(&monitor) = monitor.or(self.monitors.first()) else {
            return Ok(());
        };
        if self.indicator.as_ref().map(Indicator::monitor) != Some(monitor) {
            self.indicator = None;
            self.indicator = Some(Indicator::new(&self.gpu, self.instance, monitor)?);
        }
        if let Some(indicator) = &self.indicator {
            indicator.show(&self.gpu, &self.state, level)?;
        }
        Ok(())
    }

    fn launcher_at(&mut self, hwnd: HWND) -> Option<&mut Launcher> {
        self.launcher.as_mut().filter(|open| open.hwnd() == hwnd)
    }

    /// Lo cierra o lo abre en el monitor que cumpla `wanted`.
    fn toggle_launcher(&mut self, wanted: impl Fn(&Monitor) -> bool) -> Result<()> {
        if self.launcher.is_some() {
            self.close_launcher();
            return Ok(());
        }
        self.close_panel()?;
        let monitor = self.monitors.iter().find(|monitor| wanted(monitor));
        if let Some(&monitor) = monitor.or(self.monitors.first()) {
            self.catalog
                .update(self.looks(), &self.config.launcher.commands);
            self.launcher = Some(Launcher::open(
                &self.gpu,
                self.blur.as_ref(),
                self.instance,
                self.config.launcher.clone(),
                monitor,
                &self.catalog,
                &self.state,
            )?);
        }
        Ok(())
    }

    fn close_launcher(&mut self) {
        if let Some(launcher) = self.launcher.take() {
            launcher.close();
            self.hide_bars();
        }
    }

    fn finish(&mut self, outcome: Outcome) -> Result<()> {
        self.launcher_changed = true;
        match outcome {
            Outcome::Stay => {}
            Outcome::Close => self.close_launcher(),
            Outcome::Run { found, admin } => {
                // Mientras el foco es nuestro, se permite que lo tome lo que
                // se abra. Después ya no se podría.
                // SAFETY: Sin punteros.
                unsafe {
                    let _ = AllowSetForegroundWindow(ASFW_ANY);
                }
                self.close_launcher();
                self.catalog.used(&found);
                return self.run(found, admin);
            }
        }
        Ok(())
    }

    fn run(&mut self, found: Found, admin: bool) -> Result<()> {
        match found.choice {
            Choice::App(app) if admin => in_background(move || apps::open_as_admin(&app)),
            Choice::App(app) => launch(app),
            Choice::Run(line) => in_background(move || apps::run(&line)),
            Choice::Copy(text) => {
                if let Err(error) = clipboard::set(self.controller, &text) {
                    log(&format!("no se pudo copiar: {error}"));
                }
            }
            Choice::Session(action) => end_session(action),
            Choice::Set(setting, value) => self.choose(setting, &value),
            Choice::ToggleMute => {
                if let Some(volume) = &self.volume {
                    volume.toggle_mute();
                }
            }
            Choice::StartMenu => keys::start_menu(),
            Choice::Settings => self.open_settings()?,
            Choice::EditConfig => self.edit_config(),
            // SAFETY: Termina el bucle de este hilo.
            Choice::Quit => unsafe { PostQuitMessage(0) },
        }
        Ok(())
    }

    fn update_hotkeys(&mut self) {
        // Primero se sueltan los anteriores, que pueden ser los mismos.
        self.hotkey = None;
        self.windows_key = None;
        self.volume_keys.clear();
        self.state.shortcut_error = None;
        if let Some(shortcut) = self.config.launcher.shortcut {
            let modifiers = Modifiers {
                ctrl: shortcut.ctrl,
                alt: shortcut.alt,
                shift: shortcut.shift,
                win: shortcut.win,
            };
            let hotkey = Hotkey::new(self.controller, HOTKEY_LAUNCHER, modifiers, shortcut.key);
            self.hotkey = hotkey
                .inspect_err(|error| {
                    log(&format!("atajo del launcher: {error}"));
                    let text = "El atajo del launcher ya lo usa otro programa";
                    self.state.shortcut_error = Some(text.into());
                })
                .ok();
        }
        if self.config.volume.keys {
            let keys = [
                (HOTKEY_VOLUME_UP, VK_VOLUME_UP),
                (HOTKEY_VOLUME_DOWN, VK_VOLUME_DOWN),
                (HOTKEY_VOLUME_MUTE, VK_VOLUME_MUTE),
            ];
            for (id, key) in keys {
                match Hotkey::repeating(self.controller, id, key.0) {
                    Ok(hotkey) => self.volume_keys.push(hotkey),
                    Err(error) => {
                        log(&format!("teclas de volumen: {error}"));
                        let text = "Las teclas de volumen ya las usa otro programa";
                        self.state.shortcut_error = Some(text.into());
                    }
                }
            }
        }
        if self.config.launcher.windows_key {
            self.windows_key = WindowsKey::new(self.controller, HOTKEY_WINDOWS_KEY)
                .inspect_err(|error| {
                    log(&format!("tecla Windows: {error}"));
                    let text = "No se puede usar la tecla Windows sola";
                    self.state.shortcut_error = Some(text.into());
                })
                .ok();
        }
    }

    /// Abre la aplicación, la trae al frente, recorre sus ventanas o la minimiza.
    fn use_app(&mut self, bar: HWND, app: &str) {
        let monitor = self.tasks_monitor(bar);
        let windows = self.state.windows_of(app, monitor);
        match windows[..] {
            [] => launch(app.to_owned()),
            [only] if only.active && !only.minimized => tasks::minimize(only.hwnd),
            [first, ..] if !first.active => tasks::activate(first.hwnd),
            _ => {
                // La lista va de la más reciente a la menos: la última es la
                // siguiente de la ronda.
                if let Some(next) = windows.last() {
                    tasks::activate(next.hwnd);
                }
            }
        }
    }

    fn wheel(&mut self, hwnd: HWND, delta: i32) -> Result<()> {
        self.wheel += delta;
        let notches = self.wheel / WHEEL_DELTA as i32;
        if notches == 0 {
            return Ok(());
        }
        self.wheel %= WHEEL_DELTA as i32;
        if let Some(launcher) = self.launcher_at(hwnd) {
            launcher.scroll(-notches * WHEEL_ROWS);
            self.launcher_changed = true;
            return Ok(());
        }
        let step = self.config.volume.step;
        if let Some(settings) = self.settings_at(hwnd) {
            settings.wheel(notches);
            self.settings_changed = true;
            return Ok(());
        }
        if let Some(panel) = self.panel_at(hwnd) {
            let outcome = panel.wheel(notches, step);
            return self.finish_panel(outcome);
        }
        if self.groups.has(hwnd) {
            self.groups.wheel(hwnd, notches);
            self.groups_changed = true;
            return Ok(());
        }
        if self.notch.has(hwnd) {
            self.notch.wheel(notches);
            self.notch_changed = true;
            return Ok(());
        }
        if self.widgets.has(hwnd) {
            self.widgets.wheel(hwnd, notches);
            self.widgets_changed = true;
            return Ok(());
        }
        let action = find(&mut self.bars, hwnd).and_then(|bar| bar.hovered().cloned());
        match action {
            Some(Action::Volume) => {
                if let Some(volume) = &self.volume {
                    volume.change(notches * step);
                }
                self.show_indicator()?;
            }
            Some(Action::Desktop(_) | Action::Desktops) => {
                let current = self.state.desktops.current as i32;
                desktops::switch_to((current - notches).max(0) as usize);
            }
            _ => {}
        }
        Ok(())
    }

    /// Devuelve si cambió la lista de fijadas.
    fn app_menu(&mut self, bar: HWND, app: &str) -> bool {
        #[derive(Clone, Copy)]
        enum Choice {
            Window(HWND),
            Open,
            Pin,
            Send(usize),
            Close,
            Kill,
        }
        let windows = self.state.windows_of(app, self.tasks_monitor(bar));
        let handles: Vec<HWND> = windows.iter().map(|window| window.hwnd).collect();
        let mut entries: Vec<Entry<Choice>> = windows
            .iter()
            .map(|window| {
                let title = shorten(&window.title);
                let choice = Choice::Window(window.hwnd);
                if window.active {
                    Entry::Checked(title, choice)
                } else {
                    Entry::Command(title, choice)
                }
            })
            .collect();
        if !entries.is_empty() {
            entries.push(Entry::Separator);
        }
        entries.push(Entry::Command(
            format!("Abrir {}", apps::name(app)),
            Choice::Open,
        ));
        let pin = if self.state.is_pinned(app) {
            "Desfijar de la barra"
        } else {
            "Fijar en la barra"
        };
        entries.push(Entry::Command(pin.into(), Choice::Pin));
        if !handles.is_empty() {
            let close = if handles.len() == 1 {
                "Cerrar ventana"
            } else {
                "Cerrar todas las ventanas"
            };
            entries.push(Entry::Separator);
            let Desktops { count, current } = self.state.desktops;
            entries.extend((0..count).filter(|&index| index != current).map(|index| {
                let label = format!("Mover al escritorio {}", index + 1);
                Entry::Command(label, Choice::Send(index))
            }));
            entries.push(Entry::Command(close.into(), Choice::Close));
            // Sin Explorer no habría escritorio.
            if app != apps::EXPLORER {
                entries.push(Entry::Command("Finalizar tarea".into(), Choice::Kill));
            }
        }
        match menu::show(bar, entries) {
            Some(Choice::Window(hwnd)) => tasks::activate(hwnd),
            Some(Choice::Open) => launch(app.to_owned()),
            Some(Choice::Close) => handles.into_iter().for_each(tasks::close),
            Some(Choice::Kill) => {
                for process in tasks::processes(&handles) {
                    if let Err(error) = tasks::kill(process) {
                        log(&format!("no se pudo finalizar {app}: {error}"));
                    }
                }
            }
            Some(Choice::Send(index)) => send_to_desktop(&handles, index),
            Some(Choice::Pin) => {
                self.state.toggle_pin(app);
                if let Err(error) = save_pins(&self.folder, &self.state.pins) {
                    log(&format!("no se pudieron guardar las fijadas: {error}"));
                }
                return true;
            }
            None => {}
        }
        false
    }

    fn bar_menu(&mut self, bar: HWND) -> Result<()> {
        const GROUPS: &str = "Agrupar los iconos del escritorio";
        enum Choice {
            Settings,
            Widgets,
            Groups,
            Notch,
            Edit,
            TaskManager,
            Quit,
        }
        let mut entries = vec![
            Entry::Command("Ajustes".into(), Choice::Settings),
            Entry::Command("Widgets del escritorio".into(), Choice::Widgets),
            if self.groups.is_enabled() {
                Entry::Checked(GROUPS.into(), Choice::Groups)
            } else {
                Entry::Command(GROUPS.into(), Choice::Groups)
            },
            if self.notch.is_enabled() {
                Entry::Checked("Notch".into(), Choice::Notch)
            } else {
                Entry::Command("Notch".into(), Choice::Notch)
            },
            Entry::Command("Administrador de tareas".into(), Choice::TaskManager),
            Entry::Separator,
            Entry::Command("Salir de Blazon".into(), Choice::Quit),
        ];
        if let Some(warning) = self.state.warning() {
            entries.insert(0, Entry::Separator);
            entries.insert(0, Entry::Command(shorten(warning), Choice::Edit));
        }
        match menu::show(bar, entries) {
            Some(Choice::Settings) => self.open_settings()?,
            Some(Choice::Widgets) => {
                let bar = self.bars.iter().find(|open| open.hwnd() == bar);
                if let Some(anchor) = bar.map(Bar::anchor_at_pointer) {
                    self.edit_widgets(anchor)?;
                }
            }
            Some(Choice::Groups) => self.toggle_groups()?,
            Some(Choice::Notch) => self.toggle_notch()?,
            Some(Choice::Edit) => self.edit_config(),
            Some(Choice::TaskManager) => launch("taskmgr.exe".into()),
            // SAFETY: Termina el bucle de este hilo.
            Some(Choice::Quit) => unsafe { PostQuitMessage(0) },
            None => {}
        }
        Ok(())
    }

    fn choose(&self, setting: Setting, value: &str) {
        // Al guardarse el archivo, el vigilante aplica el cambio.
        if let Err(error) = choose(&self.folder, setting, value) {
            log(&format!("no se pudo cambiar {setting:?}: {error}"));
        }
    }

    fn edit_config(&self) {
        launch(self.folder.join(CONFIG_FILE).display().to_string());
    }

    fn tasks_monitor(&self, hwnd: HWND) -> Option<windows::Win32::Graphics::Gdi::HMONITOR> {
        self.bars
            .iter()
            .find(|bar| bar.hwnd() == hwnd)
            .and_then(Bar::tasks_monitor)
    }

    fn update_clock(&mut self) -> bool {
        let formats = &self.config.clock;
        let now = clock::now();
        // Solo se despierta cada segundo si el formato los muestra.
        events::schedule_clock(if formats.time.contains('s') {
            1020 - u32::from(now.wMilliseconds)
        } else {
            until_next_minute(now.wSecond, now.wMilliseconds)
        });
        let time = clock::format_time(&formats.time);
        let date = clock::format_date(&formats.date, clock::today());
        let time_changed = replace(&mut self.state.time, time);
        let date_changed = replace(&mut self.state.date, date);
        time_changed || date_changed
    }

    fn update_palette(&mut self) -> Result<bool> {
        let palette = self.theme.palette(&self.config.colors);
        let changed = replace(&mut self.state.palette, palette);
        if changed {
            self.groups.touch();
            self.groups_changed = true;
            self.dress();
            for corners in &self.corners {
                corners.draw(&self.gpu, &self.state)?;
            }
        }
        Ok(changed)
    }

    /// Viste los menús y las ventanas ajenas con los colores del tema.
    fn dress(&mut self) {
        let (palette, style) = (&self.state.palette, &self.state.style);
        menu::set_look(palette, &style.font);
        let look = (self.config.windows != WindowFrames::None).then(|| Look {
            border: (palette.accent, palette.background.mix(palette.accent, 0.35)),
            title: (self.config.windows == WindowFrames::Full)
                .then_some((palette.background, palette.text)),
            square: style.brackets,
        });
        self.frames.update(&self.state.windows, look);
    }

    fn update_volume(&mut self) -> bool {
        let level = self.volume.as_ref().and_then(Volume::level);
        replace(&mut self.state.volume, level)
    }

    fn update_windows(&mut self) -> Result<bool> {
        self.hide_taskbar();
        let changed = self.state.set_windows(self.tasks.list());
        self.keep_reserved()?;
        self.rescue_titles();
        if !changed {
            return Ok(false);
        }
        self.dress();
        self.cover_all()?;
        Ok(true)
    }

    /// Windows olvida a veces el espacio de una barra, por ejemplo al salir de
    /// un juego: se vuelve a pedir.
    fn keep_reserved(&mut self) -> Result<()> {
        const ROUND: Duration = Duration::from_secs(10);
        const ATTEMPTS: u32 = 5;
        for index in 0..self.bars.len() {
            // Bajo un juego no hace falta, y al salir se vuelve a mirar.
            if self.state.is_covered(self.bars[index].monitor()) || !self.bars[index].is_forgotten()
            {
                continue;
            }
            let (since, times) = &mut self.reclaimed;
            if since.elapsed() > ROUND {
                (*since, *times) = (Instant::now(), 0);
            }
            *times += 1;
            if *times <= ATTEMPTS {
                log("Windows había olvidado el espacio de una barra");
                self.bars[index].reclaim(&self.gpu, &self.state)?;
                self.refit_maximized(self.bars[index].monitor());
                events::windows_may_have_changed();
            }
        }
        Ok(())
    }

    /// Devuelve a las ventanas maximizadas el tope de las barras. Windows no
    /// recoloca las que ya lo estaban.
    fn refit_maximized(&self, handle: HMONITOR) {
        let mut monitors = self.monitors.iter();
        let Some(monitor) = monitors.find(|monitor| monitor.handle == handle) else {
            return;
        };
        let Some(area) = monitors::work_area(handle) else {
            return;
        };
        // Se conserva lo que reserven otras aplicaciones.
        let free = area.intersection(unbarred_area(&self.bars, monitor));
        monitors::set_work_area(free);
        for window in &self.state.windows {
            if window.monitor == handle
                && !window.minimized
                && !window.fullscreen
                && tasks::is_maximized(window.hwnd)
            {
                tasks::refit(window.hwnd, monitor.rect, free);
            }
        }
    }

    /// Con el título debajo de la barra no habría por dónde coger la ventana.
    fn rescue_titles(&mut self) {
        const ROUND: Duration = Duration::from_secs(3);
        const ATTEMPTS: u32 = 5;
        for window in &self.state.windows {
            if window.minimized || window.fullscreen || tasks::is_maximized(window.hwnd) {
                continue;
            }
            let mut monitors = self.monitors.iter();
            let monitor = monitors.find(|monitor| monitor.handle == window.monitor);
            let (Some(monitor), Some(place)) = (monitor, blazon_win::docking::place(window.hwnd))
            else {
                continue;
            };
            let Some(by) = blazon_core::hidden_title(place, unbarred_area(&self.bars, monitor))
            else {
                continue;
            };
            // Mientras se arrastra, manda quien la arrastra. No se espera a que
            // Windows diga que la ha soltado: al arrastrar una pestaña, algunos
            // navegadores cambian de ventana a mitad.
            if blazon_win::docking::is_button_down() {
                events::windows_may_have_changed();
                return;
            }
            let key = window.hwnd.0 as isize;
            let (since, times) = self.rescued.entry(key).or_insert((Instant::now(), 0));
            if since.elapsed() > ROUND {
                (*since, *times) = (Instant::now(), 0);
            }
            *times += 1;
            if *times <= ATTEMPTS {
                tasks::lower(window.hwnd, by);
            }
        }
        let windows = &self.state.windows;
        self.rescued
            .retain(|&hwnd, _| windows.iter().any(|window| window.hwnd.0 as isize == hwnd));
    }

    fn reload(&mut self) -> Result<bool> {
        if let Some(pins) = load_pins(&self.folder) {
            self.state.pins = pins;
        }
        // Lo que escribe Blazon ya lo tiene; esto es para cambios a mano.
        if self.widgets.reload() {
            self.build_widgets()?;
        }
        if self.groups.reload() {
            self.build_groups()?;
        }
        if self.notch.reload() {
            self.build_notch()?;
        }
        self.notch.recount(&self.state);
        self.notch_changed = true;
        match Config::load(&self.folder) {
            Ok(config) => {
                self.state.config_error = None;
                // También tras una vista previa que no se ha guardado.
                self.gpu.set_fonts(&config.style);
                if config != self.config {
                    self.use_config(config)?;
                }
                self.update_settings();
            }
            Err(error) => {
                let error = format!("{CONFIG_FILE}: {error}");
                log(&error);
                self.state.config_error = Some(error);
            }
        }
        Ok(true)
    }

    fn use_config(&mut self, config: Config) -> Result<()> {
        self.close_launcher();
        self.close_panel()?;
        let old = std::mem::replace(&mut self.config, config);
        if !self.config.docking {
            self.docking.clear();
        }
        let new = &self.config;
        // Si las barras siguen siendo las mismas, basta con repintar. El
        // desenfoque, en cambio, se decide al crear cada ventana.
        let same_windows = self.blur.is_none()
            && (
                &old.bars,
                old.position,
                old.corners,
                old.hide_windows_taskbar,
            ) == (
                &new.bars,
                new.position,
                new.corners,
                new.hide_windows_taskbar,
            );
        let same_keys = (
            &old.launcher.shortcut,
            old.launcher.windows_key,
            old.volume.keys,
        ) == (
            &new.launcher.shortcut,
            new.launcher.windows_key,
            new.volume.keys,
        );
        let restyled = old.style != new.style || old.widgets != new.widgets;
        if !same_keys {
            self.update_hotkeys();
        }
        self.state.style = self.config.style.clone();
        self.update_clock();
        self.update_palette()?;
        self.dress();
        if !same_windows {
            self.apply_config()?;
        } else if restyled {
            self.corners.clear();
            self.create_corners()?;
            self.widgets.restyle(&self.config.widgets);
            self.groups.restyle(&self.config.widgets);
            self.groups_changed = true;
        }
        if self.tray.is_some() != self.replaces_taskbar() {
            self.take_tray();
        }
        Ok(())
    }

    fn apply_config(&mut self) -> Result<()> {
        if !self.replaces_taskbar() {
            taskbar::restore();
        }
        self.rebuild()
    }

    /// Empieza a recibir los iconos de la bandeja, o de nuevo si Explorer ha
    /// reiniciado. Solo si la barra de Windows no se ve.
    fn take_tray(&mut self) {
        self.tray = None;
        if self.replaces_taskbar() {
            self.tray = Tray::new(events::signal(Source::Tray));
        }
    }

    /// Sin barras propias no se deja al usuario sin ninguna.
    fn replaces_taskbar(&self) -> bool {
        self.config.hide_windows_taskbar && !self.config.bars.is_empty()
    }

    fn hide_taskbar(&self) {
        if self.replaces_taskbar()
            && let Err(error) = taskbar::hide()
        {
            log(&format!("no se oculta la barra de Windows: {error}"));
        }
    }

    /// Crea todas las barras de nuevo, según la configuración y los monitores.
    fn rebuild(&mut self) -> Result<()> {
        // Estaban colocados según las barras de antes.
        self.close_panel()?;
        self.preview = None;
        self.indicator = None;
        self.widgets.clear();
        self.groups.clear();
        self.notch.clear();
        self.bars.clear();
        self.corners.clear();
        if !appearance::has_transparency() {
            self.blur = None;
        } else if self.blur.is_none() {
            self.blur = Blur::new()
                .inspect_err(|error| log(&format!("sin desenfoque: {error:#}")))
                .ok();
        }
        self.monitors = monitors::all();
        let screens: Vec<Rect> = self.monitors.iter().map(|monitor| monitor.rect).collect();
        for (index, &monitor) in self.monitors.iter().enumerate() {
            let on_screen =
                |bar: &blazon_config::Bar| bar.monitor.includes(index, monitor.is_primary());
            let outer = Edge::outer(monitor.rect, &screens);
            let edges = self.config.edges(outer, on_screen);
            let bars = self.config.bars.iter().zip(edges);
            for (config, edge) in bars.filter(|(bar, _)| on_screen(bar)) {
                let mut bar = Bar::new(
                    &self.gpu,
                    self.blur.as_ref(),
                    self.instance,
                    config.clone(),
                    Place {
                        edge,
                        framed: self.config.corners > 0,
                        monitor,
                    },
                    &self.state,
                )?;
                let covered = self.is_covered(monitor.handle);
                bar.set_covered(&self.gpu, &self.state, covered)?;
                self.bars.push(bar);
            }
        }
        // Las barras ya se ven; lo que sigue espera a Explorer, que tarda.
        self.gpu.present()?;
        self.hide_taskbar();
        for bar in &mut self.bars {
            bar.place(&self.gpu, &self.state)?;
        }
        self.create_corners()?;
        self.build_widgets()?;
        self.build_groups()?;
        self.groups.refresh(&self.gpu, &self.state)?;
        self.build_notch()?;
        self.notch.refresh(&self.gpu, &self.state)?;
        self.gpu.present()
    }

    fn create_corners(&mut self) -> Result<()> {
        for monitor in &self.monitors {
            let radius = blazon_core::scale(self.config.corners, monitor.dpi);
            let docked = self
                .bars
                .iter()
                .find(|bar| bar.monitor() == monitor.handle && bar.docked_strip().is_some());
            let (Some(bar), true) = (docked, radius > 0) else {
                continue;
            };
            let mut corners = Corners::new(
                &self.gpu,
                self.instance,
                monitor.handle,
                free_area(&self.bars, monitor),
                radius,
                bar.opacity(&self.state.style),
            )?;
            corners.draw(&self.gpu, &self.state)?;
            corners.set_covered(self.is_covered(monitor.handle))?;
            corners.show();
            self.corners.push(corners);
        }
        Ok(())
    }

    /// Sigue a las barras, que Explorer puede haber movido.
    fn place_corners(&mut self) -> Result<()> {
        for corners in &mut self.corners {
            let monitor = self
                .monitors
                .iter()
                .find(|monitor| monitor.handle == corners.monitor());
            if let Some(monitor) = monitor {
                corners.set_area(free_area(&self.bars, monitor))?;
            }
        }
        Ok(())
    }

    /// Tras un fallo de dibujo (controlador actualizado, GPU reiniciada) hay
    /// que crear de nuevo el dispositivo y todo lo que depende de él.
    pub fn recover(&mut self) -> Result<()> {
        self.settings = None;
        self.launcher = None;
        self.panel = None;
        self.indicator = None;
        self.widgets.clear();
        self.groups.clear();
        self.notch.clear();
        self.bars.clear();
        self.corners.clear();
        self.gpu = Gpu::new(&self.config.style)?;
        self.rebuild()
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        self.settings = None;
        self.launcher = None;
        self.panel = None;
        self.indicator = None;
        // Guarda la nota que se estuviera escribiendo.
        self.widgets.clear();
        self.groups.clear();
        self.notch.clear();
        desktop_icons::restore();
        // Primero se libera el espacio y luego vuelve la barra de Windows.
        self.bars.clear();
        self.tray = None;
        self.frames = Frames::default();
        taskbar::restore();
    }
}

fn send_to_desktop(windows: &[HWND], index: usize) {
    for &hwnd in windows {
        if let Err(error) = desktop_moves::move_window(hwnd, index) {
            log(&format!(
                "no se pudo mover al escritorio {}: {error}",
                index + 1
            ));
        }
    }
}

const fn panel_of(action: &Action) -> Option<Kind> {
    match action {
        Action::Volume => Some(Kind::Sound),
        Action::Network => Some(Kind::Connections),
        Action::Clock => Some(Kind::Calendar),
        Action::Tray => Some(Kind::Tray),
        Action::Desktops => Some(Kind::Desktops),
        _ => None,
    }
}

/// Nombre de una distribución. Las del usuario se llaman como su archivo.
fn shown(name: &str) -> String {
    let known = match name {
        "floating" => "Flotante",
        "island" => "Isla",
        "frame" => "Marco",
        "classic" => "Clásica",
        "minimal" => "Mínima",
        _ => "",
    };
    if !known.is_empty() {
        return known.into();
    }
    capitalized(name)
}

fn capitalized(name: &str) -> String {
    let mut letters = name.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// El programa abre su menú o su ventana, que se quedan con el foco.
fn press_icon(icon: &TrayIcon, press: Press) {
    let (x, y) = window::cursor();
    icon.press(press, x, y);
}

/// Junto a un widget, hacia el centro de su monitor.
const fn beside(monitor: Monitor, rect: Rect) -> Anchor {
    let middle = (monitor.rect.left + monitor.rect.right) / 2;
    Anchor {
        edge: if (rect.left + rect.right) / 2 < middle {
            Edge::Left
        } else {
            Edge::Right
        },
        bar: rect,
        item: rect,
        monitor,
    }
}

/// Se pierden los grupos propios y lo que se haya movido a mano.
fn confirms_reset(hwnd: HWND) -> bool {
    let entries = vec![
        Entry::Command("Perder mis grupos y ordenar de nuevo".into(), true),
        Entry::Command("Cancelar".into(), false),
    ];
    menu::show(hwnd, entries) == Some(true)
}

/// Cambia la configuración de otro programa: se dice antes.
fn confirms_claude(hwnd: HWND) -> bool {
    let label = "Añadir Blazon a la configuración de Claude Code";
    let entries = vec![
        Entry::Command(label.into(), true),
        Entry::Command("Cancelar".into(), false),
    ];
    menu::show(hwnd, entries) == Some(true)
}

fn confirms_removal(widget: HWND) -> bool {
    let entries = vec![
        Entry::Command("Quitar la nota y su texto".into(), true),
        Entry::Command("Conservarla".into(), false),
    ];
    menu::show(widget, entries) == Some(true)
}

fn session_menu(bar: HWND) {
    let entries = vec![
        Entry::Command("Bloquear".into(), SessionAction::Lock),
        Entry::Command("Suspender".into(), SessionAction::Sleep),
        Entry::Separator,
        Entry::Command("Cerrar sesión".into(), SessionAction::SignOut),
        Entry::Command("Reiniciar".into(), SessionAction::Restart),
        Entry::Command("Apagar".into(), SessionAction::ShutDown),
    ];
    if let Some(action) = menu::show(bar, entries) {
        end_session(action);
    }
}

fn end_session(action: SessionAction) {
    if let Err(error) = action.run() {
        log(&format!("{action:?}: {error}"));
    }
}

fn monitor_under_pointer(monitor: &Monitor) -> bool {
    let (x, y) = window::cursor();
    monitor.rect.contains(x, y)
}

fn launch(target: String) {
    in_background(move || apps::open(&target));
}

/// Abre algo sin bloquear las barras: Windows puede tardar, por ejemplo
/// mientras pregunta si se permite ejecutarlo como administrador.
fn in_background(open: impl FnOnce() + Send + 'static) {
    thread::spawn(move || {
        // SAFETY: COM se inicia y se cierra en este hilo.
        unsafe {
            let started = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
            open();
            if started {
                CoUninitialize();
            }
        }
    });
}

/// Lo que dejan libre las barras pegadas a los bordes de un monitor.
fn free_area(bars: &[Bar], monitor: &Monitor) -> Rect {
    without(bars, monitor, Bar::docked_strip)
}

/// Lo que no tapa ninguna barra, tampoco las separadas del borde.
fn unbarred_area(bars: &[Bar], monitor: &Monitor) -> Rect {
    without(bars, monitor, Bar::reserved_strip)
}

fn without(bars: &[Bar], monitor: &Monitor, strip: impl Fn(&Bar) -> Option<(Edge, Rect)>) -> Rect {
    let mut area = monitor.rect;
    let strips = bars
        .iter()
        .filter(|bar| bar.monitor() == monitor.handle)
        .filter_map(strip);
    for (edge, strip) in strips {
        match edge {
            Edge::Left => area.left = area.left.max(strip.right),
            Edge::Top => area.top = area.top.max(strip.bottom),
            Edge::Right => area.right = area.right.min(strip.left),
            Edge::Bottom => area.bottom = area.bottom.min(strip.top),
        }
    }
    area
}

fn find(bars: &mut [Bar], hwnd: HWND) -> Option<&mut Bar> {
    bars.iter_mut().find(|bar| bar.hwnd() == hwnd)
}

/// Cambia el valor y devuelve si era distinto.
fn replace<T: PartialEq>(old: &mut T, new: T) -> bool {
    let changed = *old != new;
    *old = new;
    changed
}

fn shorten(text: &str) -> String {
    const MAX: usize = 60;
    if text.chars().count() <= MAX {
        return text.to_owned();
    }
    let start: String = text.chars().take(MAX - 1).collect();
    format!("{}…", start.trim_end())
}
