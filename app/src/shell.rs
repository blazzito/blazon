//! El shell: une configuración, servicios y barras.

use std::{path::PathBuf, thread};

use anyhow::Result;
use blazon_config::{CONFIG_FILE, Config, choose_theme, load_pins, save_pins, themes};
use blazon_core::{Edge, Rect, until_next_minute};
use blazon_win::{
    appearance, apps, clipboard, desktops,
    hotkey::{Hotkey, Modifiers, WindowsKey},
    keys,
    monitors::{self, Monitor},
    network,
    session::SessionAction,
    signal, taskbar,
    tasks::{self, Tasks},
    volume::Volume,
};
use windows::{
    Win32::{
        Foundation::{HINSTANCE, HWND, POINT},
        Globalization::{
            ENUM_DATE_FORMATS_FLAGS, GetDateFormatEx, GetTimeFormatEx, TIME_FORMAT_FLAGS,
            TIME_NOSECONDS,
        },
        System::{
            Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
            SystemInformation::GetLocalTime,
        },
        UI::WindowsAndMessaging::{
            ASFW_ANY, AllowSetForegroundWindow, GetCursorPos, PostQuitMessage, WHEEL_DELTA,
        },
    },
    core::{HSTRING, PCWSTR},
};

use crate::{
    bar::Bar,
    blur::Blur,
    catalog::{Catalog, Choice, Found},
    corners::Corners,
    events::{self, Button, Event, Source},
    launcher::{Launcher, Outcome},
    log,
    menu::{self, Entry},
    modules::Action,
    render::Gpu,
    state::State,
    theme::Theme,
};

const VOLUME_STEP: i32 = 2;
/// Filas que avanza el launcher con cada muesca de la rueda.
const WHEEL_ROWS: i32 = 3;

const HOTKEY_LAUNCHER: i32 = 1;
const HOTKEY_WINDOWS_KEY: i32 = 2;

pub struct Shell {
    launcher: Option<Launcher>,
    /// Falta dibujar lo último que ha pasado en el launcher.
    launcher_changed: bool,
    bars: Vec<Bar>,
    corners: Vec<Corners>,
    gpu: Gpu,
    /// Solo si Windows tiene activadas las transparencias.
    blur: Option<Blur>,
    theme: Theme,
    catalog: Catalog,
    hotkey: Option<Hotkey>,
    windows_key: Option<WindowsKey>,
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
                (Config::default(), Some(error))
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
            time: String::new(),
            date: String::new(),
            desktops: desktops::read(),
            network: network::read(),
            volume: volume.as_ref().and_then(Volume::level),
            windows: Vec::new(),
            pins: load_pins(&folder).unwrap_or_else(apps::windows_pins),
            opened: Vec::new(),
            flashing: Vec::new(),
            config_error,
            shortcut_error: None,
        };
        state.set_windows(tasks.list());

        let mut shell = Self {
            launcher: None,
            launcher_changed: false,
            bars: Vec::new(),
            corners: Vec::new(),
            gpu: Gpu::new(&config.style.font)?,
            blur: None,
            theme,
            catalog: Catalog::new(),
            hotkey: None,
            windows_key: None,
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
        shell.update_clock();
        shell.update_hotkeys();
        shell.apply_config()?;

        signal::watch_folder(&shell.folder, events::signal(Source::Config));
        desktops::watch(events::signal(Source::Desktops));
        network::watch(events::signal(Source::Network));
        appearance::watch_wallpaper(events::signal(Source::Wallpaper));
        Ok(shell)
    }

    /// Atiende los eventos y presenta el resultado una sola vez.
    pub fn handle(&mut self, events: Vec<Event>) -> Result<()> {
        let mut changed = false;
        for event in events {
            changed |= self.react(event)?;
        }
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
        self.place_corners()?;
        self.gpu.present()
    }

    /// Devuelve si ha cambiado lo que muestran las barras.
    fn react(&mut self, event: Event) -> Result<bool> {
        Ok(match event {
            Event::Clock => self.update_clock(),
            Event::Displays => {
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
                false
            }
            Event::Windows => self.update_windows()?,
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
            Event::Desktops => replace(&mut self.state.desktops, desktops::read()),
            Event::Level => self.update_volume(),
            Event::AudioDevice => {
                if let Some(volume) = &mut self.volume {
                    volume.reconnect();
                }
                self.update_volume()
            }
            Event::Network => replace(&mut self.state.network, network::read()),
            Event::Config => self.reload()?,
            Event::Icons => self.gpu.receive_icons(),
            Event::Apps => {
                if self.catalog.receive()
                    && let Some(launcher) = &mut self.launcher
                {
                    launcher.search(&self.catalog);
                    self.launcher_changed = true;
                }
                false
            }
            Event::Launcher => {
                self.toggle_launcher(monitor_under_pointer)?;
                false
            }
            Event::Text(letter) => {
                if let Some(launcher) = &mut self.launcher {
                    launcher.text(&self.catalog, letter);
                    self.launcher_changed = true;
                }
                false
            }
            Event::Key(key) => {
                if let Some(launcher) = &mut self.launcher {
                    let outcome = launcher.key(&self.catalog, key);
                    self.finish(outcome);
                }
                false
            }
            Event::Dismiss(hwnd) => {
                if self.launcher_at(hwnd).is_some() {
                    self.close_launcher();
                }
                false
            }
            Event::Appearance => {
                if appearance::has_transparency() != self.blur.is_some() {
                    self.rebuild()?;
                }
                self.update_palette()?
            }
            Event::Place(hwnd) => {
                if let Some(bar) = find(&mut self.bars, hwnd) {
                    bar.place(&self.gpu, &self.state)?;
                }
                false
            }
            Event::Pointer(hwnd, x, y) => {
                if let Some(launcher) = self.launcher_at(hwnd) {
                    self.launcher_changed |= launcher.pointer(x, y);
                } else if let Some(bar) = find(&mut self.bars, hwnd) {
                    bar.pointer(&self.gpu, &self.state, Some((x, y)))?;
                }
                false
            }
            Event::PointerLeft(hwnd) => {
                if let Some(bar) = find(&mut self.bars, hwnd) {
                    bar.pointer(&self.gpu, &self.state, None)?;
                    if bar.autohides() {
                        events::schedule_hide(hwnd);
                    }
                }
                false
            }
            Event::HideDue(hwnd) => {
                if let Some(bar) = find(&mut self.bars, hwnd) {
                    bar.tuck()?;
                }
                false
            }
            Event::Click(hwnd, button, x, y) if self.launcher_at(hwnd).is_some() => {
                if let (Button::Left, Some(launcher)) = (button, &mut self.launcher) {
                    let outcome = launcher.click(x, y);
                    self.finish(outcome);
                }
                false
            }
            Event::Click(hwnd, button, x, y) => {
                let bar = find(&mut self.bars, hwnd);
                let action = bar.and_then(|bar| bar.action_at(x, y)).cloned();
                if (button, &action) != (Button::Left, &Some(Action::Launcher)) {
                    self.close_launcher();
                }
                self.click(hwnd, button, action)?
            }
            Event::Wheel(hwnd, delta) => {
                self.wheel(hwnd, delta);
                false
            }
        })
    }

    fn click(&mut self, hwnd: HWND, button: Button, action: Option<Action>) -> Result<bool> {
        match (button, action) {
            (Button::Left, Some(action)) => match action {
                Action::Launcher => {
                    let bar = self.bars.iter().find(|bar| bar.hwnd() == hwnd);
                    let handle = bar.map(Bar::monitor);
                    self.toggle_launcher(|monitor| Some(monitor.handle) == handle)?;
                }
                Action::Desktop(index) => desktops::switch_to(index),
                Action::App(app) => self.use_app(hwnd, &app),
                Action::Tray => keys::hidden_icons(),
                Action::Network => keys::quick_settings(),
                Action::Volume => {
                    if let Some(volume) = &self.volume {
                        volume.toggle_mute();
                    }
                }
                Action::Clock => keys::notifications(),
                Action::Session => session_menu(hwnd),
                Action::EditConfig => self.edit_config(),
            },
            (Button::Middle, Some(Action::App(app))) => launch(app),
            (Button::Middle, Some(Action::Launcher)) => keys::start_menu(),
            (Button::Right, Some(Action::App(app))) => return Ok(self.app_menu(hwnd, &app)),
            (Button::Right, Some(Action::Network)) => launch("ms-settings:network".into()),
            (Button::Right, Some(Action::Volume)) => launch("ms-settings:sound".into()),
            (Button::Right, Some(Action::Clock)) => launch("ms-settings:dateandtime".into()),
            (Button::Right, _) => self.bar_menu(hwnd),
            (Button::Left | Button::Middle, _) => {}
        }
        Ok(false)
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
        let monitor = self.monitors.iter().find(|monitor| wanted(monitor));
        if let Some(&monitor) = monitor.or(self.monitors.first()) {
            self.catalog
                .update(themes(&self.folder), &self.config.launcher.commands);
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
        }
    }

    fn finish(&mut self, outcome: Outcome) {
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
                self.run(found, admin);
            }
        }
    }

    fn run(&self, found: Found, admin: bool) {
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
            Choice::Theme(name) => self.set_theme(&name),
            Choice::ToggleMute => {
                if let Some(volume) = &self.volume {
                    volume.toggle_mute();
                }
            }
            Choice::StartMenu => keys::start_menu(),
            Choice::EditConfig => self.edit_config(),
            // SAFETY: Termina el bucle de este hilo.
            Choice::Quit => unsafe { PostQuitMessage(0) },
        }
    }

    fn update_hotkeys(&mut self) {
        // Primero se sueltan los anteriores, que pueden ser los mismos.
        self.hotkey = None;
        self.windows_key = None;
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

    fn wheel(&mut self, hwnd: HWND, delta: i32) {
        self.wheel += delta;
        let notches = self.wheel / WHEEL_DELTA as i32;
        if notches == 0 {
            return;
        }
        self.wheel %= WHEEL_DELTA as i32;
        if let Some(launcher) = self.launcher_at(hwnd) {
            launcher.scroll(-notches * WHEEL_ROWS);
            self.launcher_changed = true;
            return;
        }
        let action = find(&mut self.bars, hwnd).and_then(|bar| bar.hovered().cloned());
        match action {
            Some(Action::Volume) => {
                if let Some(volume) = &self.volume {
                    volume.change(notches * VOLUME_STEP);
                }
            }
            Some(Action::Desktop(_)) => {
                let current = self.state.desktops.current as i32;
                desktops::switch_to((current - notches).max(0) as usize);
            }
            _ => {}
        }
    }

    /// Devuelve si cambió la lista de fijadas.
    fn app_menu(&mut self, bar: HWND, app: &str) -> bool {
        #[derive(Clone, Copy)]
        enum Choice {
            Window(HWND),
            Open,
            Pin,
            Close,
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
            entries.push(Entry::Command(close.into(), Choice::Close));
        }
        match menu::show(bar, entries) {
            Some(Choice::Window(hwnd)) => tasks::activate(hwnd),
            Some(Choice::Open) => launch(app.to_owned()),
            Some(Choice::Close) => handles.into_iter().for_each(tasks::close),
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

    fn bar_menu(&self, bar: HWND) {
        enum Choice {
            Theme(String),
            Edit,
            TaskManager,
            Quit,
        }
        let mut entries = vec![Entry::Title("Tema".into())];
        entries.extend(themes(&self.folder).into_iter().map(|name| {
            let choice = Choice::Theme(name.clone());
            if name == self.config.theme {
                Entry::Checked(name, choice)
            } else {
                Entry::Command(name, choice)
            }
        }));
        entries.extend([
            Entry::Separator,
            Entry::Command("Editar configuración".into(), Choice::Edit),
            Entry::Command("Administrador de tareas".into(), Choice::TaskManager),
            Entry::Separator,
            Entry::Command("Salir de Blazon".into(), Choice::Quit),
        ]);
        if let Some(warning) = self.state.warning() {
            entries.insert(0, Entry::Separator);
            entries.insert(0, Entry::Command(shorten(warning), Choice::Edit));
        }
        match menu::show(bar, entries) {
            Some(Choice::Theme(name)) => self.set_theme(&name),
            Some(Choice::Edit) => self.edit_config(),
            Some(Choice::TaskManager) => launch("taskmgr.exe".into()),
            // SAFETY: Termina el bucle de este hilo.
            Some(Choice::Quit) => unsafe { PostQuitMessage(0) },
            None => {}
        }
    }

    fn set_theme(&self, name: &str) {
        // Al guardarse el archivo, el vigilante aplica el cambio.
        if let Err(error) = choose_theme(&self.folder, name) {
            log(&format!("no se pudo cambiar el tema: {error}"));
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
        let clock = &self.config.clock;
        // SAFETY: Sin parámetros.
        let now = unsafe { GetLocalTime() };
        // Solo se despierta cada segundo si el formato los muestra.
        events::schedule_clock(if clock.time.contains('s') {
            1020 - u32::from(now.wMilliseconds)
        } else {
            until_next_minute(now.wSecond, now.wMilliseconds)
        });
        let (time, date) = (format_time(&clock.time), format_date(&clock.date));
        let time_changed = replace(&mut self.state.time, time);
        let date_changed = replace(&mut self.state.date, date);
        time_changed || date_changed
    }

    fn update_palette(&mut self) -> Result<bool> {
        let palette = self.theme.palette(&self.config.colors);
        let changed = replace(&mut self.state.palette, palette);
        if changed {
            for corners in &self.corners {
                corners.draw(&self.gpu, &self.state)?;
            }
        }
        Ok(changed)
    }

    fn update_volume(&mut self) -> bool {
        let level = self.volume.as_ref().and_then(Volume::level);
        replace(&mut self.state.volume, level)
    }

    fn update_windows(&mut self) -> Result<bool> {
        self.hide_taskbar();
        if !self.state.set_windows(self.tasks.list()) {
            return Ok(false);
        }
        for bar in &mut self.bars {
            let covered = self.state.is_covered(bar.monitor());
            bar.set_covered(&self.gpu, &self.state, covered)?;
        }
        for corners in &mut self.corners {
            corners.set_covered(self.state.is_covered(corners.monitor()))?;
        }
        Ok(true)
    }

    fn reload(&mut self) -> Result<bool> {
        if let Some(pins) = load_pins(&self.folder) {
            self.state.pins = pins;
        }
        match Config::load(&self.folder) {
            Ok(config) => {
                self.state.config_error = None;
                if config != self.config {
                    self.close_launcher();
                    self.config = config;
                    self.update_hotkeys();
                    self.gpu.set_font(&self.config.style.font);
                    self.update_clock();
                    self.update_palette()?;
                    self.apply_config()?;
                }
            }
            Err(error) => {
                let error = format!("{CONFIG_FILE}: {error}");
                log(&error);
                self.state.config_error = Some(error);
            }
        }
        Ok(true)
    }

    fn apply_config(&mut self) -> Result<()> {
        if !self.config.hide_windows_taskbar || self.config.bars.is_empty() {
            taskbar::restore();
        }
        self.rebuild()
    }

    fn hide_taskbar(&self) {
        // Sin barras propias no se deja al usuario sin ninguna.
        if self.config.hide_windows_taskbar
            && !self.config.bars.is_empty()
            && let Err(error) = taskbar::hide()
        {
            log(&format!("no se oculta la barra de Windows: {error}"));
        }
    }

    /// Crea todas las barras de nuevo, según la configuración y los monitores.
    fn rebuild(&mut self) -> Result<()> {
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
        for config in &self.config.bars {
            for (index, &monitor) in self.monitors.iter().enumerate() {
                if config.monitor.includes(index, monitor.is_primary()) {
                    let mut bar = Bar::new(
                        &self.gpu,
                        self.blur.as_ref(),
                        self.instance,
                        config.clone(),
                        config.edge.resolve(Edge::outer(monitor.rect, &screens)),
                        monitor,
                        &self.state,
                    )?;
                    let covered = self.state.is_covered(monitor.handle);
                    bar.set_covered(&self.gpu, &self.state, covered)?;
                    self.bars.push(bar);
                }
            }
        }
        // Las barras ya se ven; lo que sigue espera a Explorer, que tarda.
        self.gpu.present()?;
        self.hide_taskbar();
        for bar in &mut self.bars {
            bar.place(&self.gpu, &self.state)?;
        }
        self.create_corners()?;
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
                bar.opacity(),
            )?;
            corners.draw(&self.gpu, &self.state)?;
            corners.set_covered(self.state.is_covered(monitor.handle))?;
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
        self.launcher = None;
        self.bars.clear();
        self.corners.clear();
        self.gpu = Gpu::new(&self.config.style.font)?;
        self.rebuild()
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        self.launcher = None;
        // Primero se libera el espacio y luego vuelve la barra de Windows.
        self.bars.clear();
        taskbar::restore();
    }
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
    let mut pointer = POINT::default();
    // SAFETY: Estructura local.
    let known = unsafe { GetCursorPos(&mut pointer) }.is_ok();
    known && monitor.rect.contains(pointer.x, pointer.y)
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
    let mut area = monitor.rect;
    let strips = bars
        .iter()
        .filter(|bar| bar.monitor() == monitor.handle)
        .filter_map(Bar::docked_strip);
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

/// Con el formato vacío, la hora regional sin segundos.
fn format_time(format: &str) -> String {
    let custom = HSTRING::from(format);
    let (flags, picture) = if format.is_empty() {
        (TIME_NOSECONDS, PCWSTR::null())
    } else {
        (TIME_FORMAT_FLAGS(0), PCWSTR(custom.as_ptr()))
    };
    let mut buffer = [0u16; 64];
    // SAFETY: Búfer local; los nulos piden el idioma del usuario y la hora actual.
    let length =
        unsafe { GetTimeFormatEx(PCWSTR::null(), flags, None, picture, Some(&mut buffer)) };
    text(&buffer, length)
}

/// Con el formato vacío, ninguna fecha.
fn format_date(format: &str) -> String {
    if format.is_empty() {
        return String::new();
    }
    let mut buffer = [0u16; 128];
    // SAFETY: Igual que en `format_time`.
    let length = unsafe {
        GetDateFormatEx(
            PCWSTR::null(),
            ENUM_DATE_FORMATS_FLAGS(0),
            None,
            &HSTRING::from(format),
            Some(&mut buffer),
            PCWSTR::null(),
        )
    };
    text(&buffer, length)
}

/// `length` incluye el cero final, y es cero si hubo un error.
fn text(buffer: &[u16], length: i32) -> String {
    String::from_utf16_lossy(&buffer[..(length.max(1) - 1) as usize])
}
