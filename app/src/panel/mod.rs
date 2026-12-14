//! Paneles que abren los módulos de la barra: sonido, conexiones, calendario y
//! bandeja. Como el launcher, solo existen mientras están abiertos.

pub mod content;
pub mod controls;
mod designs;
pub mod view;

use anyhow::Result;
use blazon_config::Launcher as Style;
use blazon_core::{Edge, Rect, scale};
use blazon_win::{
    desktops,
    mixer::{self, Mixer},
    monitors::Monitor,
    system::Meter,
    thumbnails::Thumbnail,
    tray::TrayIcon,
    wireless,
};
use windows::{
    Graphics::SizeInt32,
    Win32::{
        Foundation::{HINSTANCE, HWND},
        UI::{
            Input::KeyboardAndMouse::{
                VIRTUAL_KEY, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SPACE, VK_TAB,
                VK_UP,
            },
            WindowsAndMessaging::{GetForegroundWindow, SetForegroundWindow},
        },
    },
};

pub use content::{Command, Kind, Target};
use content::{Data, cards};
use view::{Frame, HitAction, Layout};

use crate::{
    PANEL_CLASS,
    blur::{Backdrop, Blur},
    events::{self, Key, Source},
    render::{Canvas, Gpu},
    state::State,
    surface,
    window::Window,
    worker::{Reply, Request, Worker},
};

/// Separación de la barra y de los bordes del monitor, en píxeles lógicos.
const MARGIN: i32 = 8;
const REFRESH_MS: u32 = 1000;
/// Buscar redes y dispositivos cuesta más: se hace cada tantos refrescos.
const WIRELESS_EVERY: u32 = 4;
const KEY_STEP: i32 = 2;

/// Junto a qué se abre: el elemento pulsado de una barra.
#[derive(Clone, Copy, Debug)]
pub struct Anchor {
    /// Borde de la barra, y sitio de la barra y del elemento en la pantalla.
    pub edge: Edge,
    pub bar: Rect,
    pub item: Rect,
    pub monitor: Monitor,
}

/// Qué ha pasado con un clic o una tecla.
pub enum Outcome {
    Stay,
    Close,
    Run(Command),
    Tray(TrayIcon),
}

/// Qué ventana, y en qué escritorio de la lista.
type Scene = (usize, HWND);

pub struct Panel {
    // Se sueltan en este orden: superficie, desenfoque y ventana.
    canvas: Canvas,
    backdrop: Option<Backdrop>,
    /// Lo que se ve en cada escritorio, del fondo a la ventana activa.
    thumbnails: Vec<(Scene, Thumbnail)>,
    window: Window,
    kind: Kind,
    style: Style,
    anchor: Anchor,
    /// Ventana activa antes de abrirlo.
    previous: HWND,
    data: Data,
    layout: Layout,
    rect: Rect,
    scroll: i32,
    hover: Option<usize>,
    /// Control que se está arrastrando.
    dragging: Option<(Target, Rect)>,
    mixer: Mixer,
    meter: Meter,
    worker: Option<Worker>,
    ticks: u32,
}

impl Panel {
    pub fn open(
        gpu: &Gpu,
        blur: Option<&Blur>,
        instance: HINSTANCE,
        style: Style,
        kind: Kind,
        anchor: Anchor,
        state: &State,
    ) -> Result<Self> {
        // SAFETY: Consulta de solo lectura.
        let previous = unsafe { GetForegroundWindow() };
        let window = Window::focusable(instance, PANEL_CLASS, anchor.item)?;
        let backdrop = blur
            .filter(|_| style.blur && style.opacity < 1.0)
            .and_then(|blur| blur.attach(window.hwnd()).ok());
        let mut panel = Self {
            canvas: gpu.canvas(window.hwnd(), (1, 1))?,
            backdrop,
            thumbnails: Vec::new(),
            window,
            kind,
            style,
            anchor,
            previous,
            data: Data::default(),
            layout: Layout::new(Vec::new(), 0, anchor.monitor.dpi, Frame::default()),
            rect: Rect::default(),
            scroll: 0,
            hover: None,
            dragging: None,
            mixer: Mixer::default(),
            meter: Meter::default(),
            worker: matches!(kind, Kind::Sound | Kind::Connections)
                .then(|| Worker::new(Source::Panel)),
            ticks: 0,
        };
        match &mut panel.worker {
            // Primero lo que Windows ya sabe; lo que encuentre llega después.
            Some(worker) if kind == Kind::Connections => {
                worker.run(wireless::scan, Request::Wireless);
            }
            Some(worker) => worker.refresh(Request::Media),
            None => {}
        }
        panel.tick();
        panel.draw(gpu, state)?;
        gpu.present()?;
        panel.window.focus();
        if !matches!(kind, Kind::Tray | Kind::Widgets) {
            events::schedule_tick(panel.hwnd(), REFRESH_MS);
        }
        Ok(panel)
    }

    pub fn hwnd(&self) -> HWND {
        self.window.hwnd()
    }

    pub const fn monitor(&self) -> Monitor {
        self.anchor.monitor
    }

    pub const fn kind(&self) -> Kind {
        self.kind
    }

    /// Al cerrarse no devolverá el foco: la ventana anterior puede estar en el
    /// escritorio que se deja, y Windows volvería a él.
    pub fn forget_previous(&mut self) {
        self.previous = HWND::default();
    }

    /// Devuelve el foco a quien lo tenía, si nadie lo ha tomado ya.
    pub fn close(self) {
        // SAFETY: Si la ventana anterior ya no existe, no hace nada.
        unsafe {
            if !self.previous.is_invalid() && GetForegroundWindow() == self.hwnd() {
                let _ = SetForegroundWindow(self.previous);
            }
        }
    }

    /// Vuelve a consultar lo que puede haber cambiado.
    pub fn tick(&mut self) {
        match self.kind {
            Kind::Sound => {
                // Lo que se arrastra no debe saltar.
                if self.dragging.is_none() {
                    self.read_mixer();
                }
            }
            Kind::Connections => {
                if let Some(worker) = &mut self.worker
                    && self.ticks.is_multiple_of(WIRELESS_EVERY)
                {
                    worker.refresh(Request::Wireless);
                }
            }
            Kind::Calendar => self.data.usage = self.meter.read(),
            Kind::Desktops => {
                self.data.spaces = desktops::spaces();
                self.data.screen = desktops::screen();
            }
            Kind::Tray | Kind::Widgets => {}
        }
        self.ticks += 1;
    }

    /// Recoge lo que haya consultado el otro hilo.
    pub fn receive(&mut self) {
        let replies = self.worker.as_mut().map(Worker::receive);
        for reply in replies.into_iter().flatten() {
            match reply {
                Reply::Media(media) => self.data.media = media,
                Reply::Wireless(wireless) => self.data.wireless = Some(wireless),
            }
        }
    }

    fn read_mixer(&mut self) {
        self.mixer = Mixer::read();
        self.data.apps = self.mixer.apps();
        self.data.outputs = mixer::outputs();
    }

    /// Hace lo que no depende del resto del shell.
    pub fn run(&mut self, command: Command) {
        match command {
            Command::Level(Target::App(app), percent) => {
                self.mixer.set(&app, percent);
                self.data.apps = self.mixer.apps();
            }
            Command::Mute(Target::App(app)) => {
                self.mixer.toggle_mute(&app);
                self.data.apps = self.mixer.apps();
            }
            Command::Output(id) => {
                if let Err(error) = mixer::choose_output(&id) {
                    crate::log(&format!("no se pudo cambiar la salida: {error}"));
                }
                self.read_mixer();
            }
            Command::Month(0) => self.data.month = 0,
            Command::Month(months) => self.data.month += months,
            Command::Media(command) => {
                self.in_media(Request::MediaCommand(command));
            }
            Command::Wifi(on) => {
                // Se enseña ya; si Windows no lo hace, la consulta lo corrige.
                if let Some(wifi) = self.data.wireless.as_mut().and_then(|w| w.wifi.as_mut()) {
                    wifi.on = on;
                    wifi.networks.clear();
                }
                self.in_worker(move || wireless::set_wifi(on), Request::Wireless);
            }
            Command::Bluetooth(on) => {
                let wireless = self.data.wireless.as_mut();
                if let Some(bluetooth) = wireless.and_then(|w| w.bluetooth.as_mut()) {
                    bluetooth.on = on;
                    bluetooth.devices.clear();
                }
                self.in_worker(move || wireless::set_bluetooth(on), Request::Wireless);
            }
            Command::Connect(profile) => {
                self.in_worker(move || wireless::connect(&profile), Request::Wireless);
            }
            Command::Disconnect => self.in_worker(wireless::disconnect, Request::Wireless),
            // De esto se encarga el shell.
            Command::Level(Target::Master | Target::Knob(_), _)
            | Command::Mute(Target::Master | Target::Knob(_))
            | Command::Open(_)
            | Command::Notifications
            | Command::AddWidget(_)
            | Command::Desktop(_)
            | Command::NewDesktop
            | Command::RemoveDesktop(_)
            | Command::Act(_)
            | Command::Done => {}
        }
    }

    fn in_worker(&mut self, work: impl FnOnce() + Send + 'static, then: Request) {
        if let Some(worker) = &mut self.worker {
            worker.run(work, then);
        }
    }

    /// Empieza a arrastrar un control si lo hay en ese punto.
    pub fn press(&mut self, x: i32, y: i32) -> Outcome {
        self.hover = self.hit_at(x, y);
        let hit = self.hover.map(|index| &self.layout.hits[index].action);
        let Some(HitAction::Slide { target, rail, .. }) = hit else {
            return Outcome::Stay;
        };
        self.dragging = Some((target.clone(), *rail));
        self.drag(x)
    }

    /// `None` si no hay nada que cambiar ni dibujar.
    pub fn pointer(&mut self, at: Option<(i32, i32)>) -> Option<Outcome> {
        if self.dragging.is_some() {
            return at.map(|(x, _)| self.drag(x));
        }
        let hover = at.and_then(|(x, y)| self.hit_at(x, y));
        let changed = hover != self.hover;
        self.hover = hover;
        changed.then_some(Outcome::Stay)
    }

    fn drag(&self, x: i32) -> Outcome {
        let Some((target, rail)) = &self.dragging else {
            return Outcome::Stay;
        };
        let percent = (x - rail.left) * 100 / rail.width().max(1);
        Outcome::Run(Command::Level(target.clone(), percent.clamp(0, 100) as u32))
    }

    /// Al soltar el botón izquierdo.
    pub fn click(&mut self, x: i32, y: i32) -> Outcome {
        if self.dragging.take().is_some() {
            return Outcome::Stay;
        }
        self.hover = self.hit_at(x, y);
        self.accept()
    }

    /// Icono de la bandeja en ese punto, para los demás botones.
    pub fn tray_at(&self, x: i32, y: i32) -> Option<&TrayIcon> {
        match &self.layout.hits[self.hit_at(x, y)?].action {
            HitAction::Tray(icon) => Some(icon),
            _ => None,
        }
    }

    pub fn key(&mut self, key: Key) -> Outcome {
        match VIRTUAL_KEY(key.code) {
            VK_ESCAPE => return Outcome::Close,
            VK_DOWN => self.step(1),
            VK_UP => self.step(-1),
            VK_TAB => self.step(if key.shift { -1 } else { 1 }),
            VK_LEFT => return self.nudge(-KEY_STEP, -1),
            VK_RIGHT => return self.nudge(KEY_STEP, 1),
            VK_RETURN | VK_SPACE => return self.accept(),
            _ => {}
        }
        Outcome::Stay
    }

    /// La rueda mueve el control que tiene debajo, pasa a otra aplicación que
    /// reproduzca algo o, si no, mueve la lista.
    pub fn wheel(&mut self, notches: i32, step: i32) -> Outcome {
        let over = self.hover.map(|index| &self.layout.hits[index].action);
        if matches!(over, Some(HitAction::Slide { .. })) {
            return self.nudge(notches * step, 0);
        }
        if matches!(over, Some(HitAction::Run(Command::Media(_)))) {
            self.in_media(Request::MediaTurn(-notches));
            return Outcome::Stay;
        }
        self.scroll -= notches * self.px(48);
        Outcome::Stay
    }

    fn in_media(&mut self, order: Request) {
        if let Some(worker) = &mut self.worker {
            worker.media(order);
        }
    }

    fn accept(&self) -> Outcome {
        match self.hover.map(|index| &self.layout.hits[index].action) {
            Some(HitAction::Run(command)) => Outcome::Run(command.clone()),
            Some(HitAction::Tray(icon)) => Outcome::Tray(icon.clone()),
            Some(HitAction::Slide { .. } | HitAction::Write | HitAction::Edit(_)) | None => {
                Outcome::Stay
            }
        }
    }

    /// Cambia el control elegido; si no lo hay, se mueve por las zonas.
    fn nudge(&mut self, delta: i32, step: isize) -> Outcome {
        match self.hover.map(|index| &self.layout.hits[index].action) {
            Some(HitAction::Slide {
                target, percent, ..
            }) => {
                let percent = (*percent as i32 + delta).clamp(0, 100);
                Outcome::Run(Command::Level(target.clone(), percent as u32))
            }
            _ => {
                self.step(step);
                Outcome::Stay
            }
        }
    }

    fn step(&mut self, by: isize) {
        let count = self.layout.hits.len() as isize;
        if count == 0 || by == 0 {
            return;
        }
        let next = match self.hover {
            Some(index) => (index as isize + by).rem_euclid(count),
            None if by > 0 => 0,
            None => count - 1,
        } as usize;
        self.hover = Some(next);
        // Que quede a la vista.
        let area = self.layout.hits[next].area;
        let room = self.px(MARGIN);
        self.scroll = self
            .scroll
            .min(area.top - room)
            .max(area.bottom + room - self.rect.height());
    }

    fn hit_at(&self, x: i32, y: i32) -> Option<usize> {
        let y = y + self.scroll;
        self.layout
            .hits
            .iter()
            .position(|hit| hit.area.contains(x, y))
    }

    /// Recompone el contenido, ajusta la ventana y dibuja.
    pub fn draw(&mut self, gpu: &Gpu, state: &State) -> Result<()> {
        self.data.level = state.volume;
        if self.kind == Kind::Tray {
            // Los demás ya están en la barra.
            let hidden = state.tray.iter().filter(|icon| !icon.promoted);
            self.data.tray = hidden.cloned().collect();
        }
        let width = self.px(view::width(self.kind));
        let cards = cards(self.kind, &self.data);
        self.layout = Layout::new(cards, width, self.anchor.monitor.dpi, Frame::default());
        self.hover = self.hover.filter(|&index| index < self.layout.hits.len());
        self.place(gpu, width)?;
        let hidden = self.layout.height - self.rect.height();
        self.scroll = self.scroll.clamp(0, hidden.max(0));
        self.show_thumbnails();

        let opacity = if self.style.blur && self.backdrop.is_none() {
            1.0
        } else {
            self.style.opacity
        };
        let radius = self.px(self.style.radius) as f32;
        let scale = self.anchor.monitor.dpi as f32 / 96.0;
        gpu.draw(&self.canvas, scale, |painter| {
            let whole = Rect {
                left: 0,
                top: 0,
                right: self.rect.width(),
                bottom: self.rect.height(),
            };
            surface::floating(
                painter,
                whole,
                radius,
                opacity,
                &state.palette,
                &state.style,
            )?;
            painter.clipped(whole.inset(self.px(1)), || {
                self.layout
                    .draw(gpu, painter, state.skin(), self.scroll, self.hover)
            })
        })
    }

    /// Coloca las miniaturas de las ventanas en la vista previa de su escritorio.
    fn show_thumbnails(&mut self) {
        if self.kind != Kind::Desktops {
            return;
        }
        let screen = self.data.screen;
        let mut scenes: Vec<(Scene, Rect)> = Vec::new();
        for (index, space) in self.data.spaces.iter().enumerate() {
            scenes.push(((index, desktops::wallpaper()), screen));
            let placed = space.windows.iter().rev();
            scenes.extend(placed.filter_map(|&(hwnd, place)| Some(((index, hwnd), place?))));
        }
        // El orden en que se crean es el orden en que se tapan.
        let known = self.thumbnails.iter().map(|(scene, _)| *scene);
        if !known.eq(scenes.iter().map(|(scene, _)| *scene)) {
            let owner = self.window.hwnd();
            let made = scenes.iter().filter_map(|&(scene, _)| {
                let thumbnail = Thumbnail::new(owner, scene.1)?;
                Some((scene, thumbnail))
            });
            self.thumbnails = made.collect();
        }
        let whole = Rect {
            left: 0,
            top: 0,
            right: self.rect.width(),
            bottom: self.rect.height(),
        }
        .inset(self.px(1));
        let previews: Vec<Rect> = self.layout.previews().collect();
        for (scene, thumbnail) in &self.thumbnails {
            let place = scenes.iter().find(|(other, _)| other == scene);
            let (Some(&(_, place)), Some(&preview)) = (place, previews.get(scene.0)) else {
                continue;
            };
            let preview = Rect {
                top: preview.top - self.scroll,
                bottom: preview.bottom - self.scroll,
                ..preview
            };
            let x = |x| preview.left + (x - screen.left) * preview.width() / screen.width().max(1);
            let y = |y| preview.top + (y - screen.top) * preview.height() / screen.height().max(1);
            let area = Rect {
                left: x(place.left),
                top: y(place.top),
                right: x(place.right),
                bottom: y(place.bottom),
            };
            let limits = Rect {
                top: preview.top.max(whole.top),
                bottom: preview.bottom.min(whole.bottom),
                ..preview
            };
            thumbnail.show(area, limits);
        }
    }

    /// Junto a la barra y centrado en el elemento, sin salirse del monitor.
    fn place(&mut self, gpu: &Gpu, width: i32) -> Result<()> {
        let Anchor {
            edge,
            bar,
            item,
            monitor,
        } = self.anchor;
        let margin = self.px(MARGIN);
        let free = monitor.rect.inset(margin);
        let room = if edge.is_vertical() {
            free.height()
        } else {
            free.height() - bar.height()
        };
        let height = self.layout.height.min(room);
        let left = match edge {
            Edge::Left => bar.right + margin,
            Edge::Right => bar.left - margin - width,
            _ => item.left + (item.width() - width) / 2,
        }
        .clamp(free.left, free.right - width);
        let top = match edge {
            Edge::Top => bar.bottom + margin,
            Edge::Bottom => bar.top - margin - height,
            _ => (item.top + (item.height() - height) / 2).clamp(free.top, free.bottom - height),
        };
        let rect = Rect {
            left,
            top,
            right: left + width,
            bottom: top + height,
        };
        if rect != self.rect {
            self.rect = rect;
            self.window.set_rect(rect)?;
            gpu.resize(&mut self.canvas, (width, height))?;
            if let Some(backdrop) = &self.backdrop {
                let size = SizeInt32 {
                    Width: width,
                    Height: height,
                };
                backdrop.resize(size, self.px(self.style.radius))?;
            }
        }
        Ok(())
    }

    fn px(&self, logical: i32) -> i32 {
        scale(logical, self.anchor.monitor.dpi)
    }
}
