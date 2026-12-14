//! Widgets del escritorio y su modo edición.
//!
//! Nada los despierta salvo el reloj, lo que se reproduce y, si hay uno de
//! sistema a la vista, una consulta cada cinco segundos. Lo que tapan otras
//! ventanas no se dibuja ni se consulta.

pub mod face;
mod widget;

use std::path::{Path, PathBuf};

use anyhow::Result;
use blazon_config::{Widget as Config, WidgetKind, WidgetStyle, load_widgets, save_widgets};
use blazon_core::Rect;
use blazon_win::{
    media::Media,
    monitors::Monitor,
    system::{Meter, Usage},
};
use windows::Win32::{
    Foundation::{HINSTANCE, HWND},
    UI::Input::KeyboardAndMouse::VK_ESCAPE,
};

use crate::{
    blur::Blur,
    events::{self, Key, Source},
    log,
    panel::content::Command,
    render::Gpu,
    state::State,
    window,
    worker::{Reply, Request, Worker},
};
use widget::Widget;

const SAMPLE_MS: u32 = 5000;
/// Tras dejar de escribir, se guarda la nota.
const SAVE_MS: u32 = 1500;
/// Separación al colocar uno nuevo, en píxeles lógicos.
const SPACING: i32 = 24;

/// Puntos que debe moverse el procesador para enseñarlo.
const NOTABLE: u32 = 3;

/// Datos que comparten los widgets.
#[derive(Default)]
pub struct Shared {
    pub time: String,
    pub media: Option<Media>,
    pub usage: Usage,
}

pub struct Widgets {
    list: Vec<Widget>,
    /// Lo que hay en el archivo.
    saved: Vec<Config>,
    /// El archivo no se entiende: no se escribe encima.
    broken: bool,
    folder: PathBuf,
    shared: Shared,
    meter: Meter,
    /// Solo si hay alguno multimedia.
    worker: Option<Worker>,
    editing: bool,
    /// El que se arrastra y dónde se cogió.
    dragging: Option<(HWND, i32, i32)>,
}

impl Widgets {
    /// Falta [`Widgets::build`] para que se vean.
    pub fn new(folder: &Path) -> Self {
        let mut widgets = Self {
            list: Vec::new(),
            saved: Vec::new(),
            broken: false,
            folder: folder.to_owned(),
            shared: Shared::default(),
            meter: Meter::default(),
            worker: None,
            editing: false,
            dragging: None,
        };
        widgets.reload();
        widgets
    }

    /// Lee el archivo. Devuelve si hay que volver a crearlos.
    pub fn reload(&mut self) -> bool {
        match load_widgets(&self.folder) {
            Ok(configs) => {
                self.broken = false;
                let changed = configs != self.saved;
                self.saved = configs;
                changed
            }
            Err(error) => {
                if !self.broken {
                    log(&error);
                }
                self.broken = true;
                false
            }
        }
    }

    /// Los crea de nuevo, según lo guardado.
    pub fn build(
        &mut self,
        gpu: &Gpu,
        blur: Option<&Blur>,
        instance: HINSTANCE,
        style: &WidgetStyle,
        monitors: &[Monitor],
    ) -> Result<()> {
        self.clear();
        for config in &self.saved {
            // Si falta su monitor, se ve en el último hasta que vuelva.
            let index = config.monitor.clamp(1, monitors.len().max(1)) - 1;
            let Some(&monitor) = monitors.get(index) else {
                continue;
            };
            let widget = Widget::new(gpu, blur, instance, style.clone(), config.clone(), monitor)?;
            self.list.push(widget);
        }
        if self.editing {
            self.raise()?;
        }
        self.follow_media();
        Ok(())
    }

    /// Cambia su aspecto sin crear de nuevo las ventanas.
    pub fn restyle(&mut self, style: &WidgetStyle) {
        for widget in &mut self.list {
            widget.restyle(style);
        }
    }

    pub fn clear(&mut self) {
        self.keep_text();
        self.list.clear();
        self.dragging = None;
    }

    /// Solo se escucha a los reproductores si hay dónde enseñarlo.
    fn follow_media(&mut self) {
        let wanted = self
            .list
            .iter()
            .any(|widget| widget.config.kind == WidgetKind::Media);
        if !wanted {
            self.worker = None;
            self.shared.media = None;
        } else if self.worker.is_none() {
            let mut worker = Worker::new(Source::Widgets);
            worker.refresh(Request::Media);
            self.worker = Some(worker);
        }
    }

    /// Dibuja los que hayan cambiado y se vean.
    pub fn refresh(&mut self, gpu: &Gpu, state: &State) -> Result<()> {
        self.shared.time.clone_from(&state.time);
        for widget in &mut self.list {
            widget.refresh(gpu, &self.shared, state, self.editing)?;
        }
        if self.editing {
            return Ok(());
        }
        self.spread()
    }

    /// Otro tema puede hacerlos más grandes: los que se pisarían bajan hasta
    /// donde caben. Si no caben, se quedan donde estaban.
    fn spread(&mut self) -> Result<()> {
        let mut order: Vec<usize> = (0..self.list.len()).collect();
        order.sort_by_key(|&index| self.list[index].wanted().top);
        let mut placed: Vec<Rect> = Vec::new();
        for index in order {
            let widget = &mut self.list[index];
            let body = widget.body(widget.wanted());
            let shift = clear_of(&placed, body, widget.monitor().rect.bottom);
            widget.shift_to(shift)?;
            placed.push(widget.body(widget.rect()));
        }
        Ok(())
    }

    /// Han cambiado las ventanas: puede haber algo que ya no esté tapado.
    pub fn windows_changed(&mut self) {
        if !self.editing {
            self.list.iter().for_each(Widget::settle);
        }
        let mut wake = false;
        for widget in &mut self.list {
            if widget.config.kind == WidgetKind::System && !widget.sampling && !widget.is_covered()
            {
                widget.sampling = true;
                events::schedule_tick(widget.hwnd(), SAMPLE_MS);
                wake = true;
            }
        }
        if wake {
            self.shared.usage = self.meter.read();
        }
    }

    pub fn receive(&mut self) {
        let replies = self.worker.as_mut().map(Worker::receive);
        for reply in replies.into_iter().flatten() {
            if let Reply::Media(media) = reply {
                self.shared.media = media;
            }
        }
    }

    pub fn has(&self, hwnd: HWND) -> bool {
        self.list.iter().any(|widget| widget.hwnd() == hwnd)
    }

    fn find(&mut self, hwnd: HWND) -> Option<&mut Widget> {
        self.list.iter_mut().find(|widget| widget.hwnd() == hwnd)
    }

    pub fn tick(&mut self, hwnd: HWND) {
        let Some(widget) = self.find(hwnd) else {
            return;
        };
        if widget.config.kind == WidgetKind::System {
            if widget.is_covered() {
                widget.sampling = false;
                events::stop_tick(hwnd);
            } else {
                let before = self.shared.usage.cpu;
                self.shared.usage = self.meter.read();
                // Sube y baja un poco sin parar: no merece un redibujado.
                if self.shared.usage.cpu.abs_diff(before) < NOTABLE {
                    self.shared.usage.cpu = before;
                }
            }
        } else {
            events::stop_tick(hwnd);
            self.keep_text();
        }
    }

    pub const fn is_editing(&self) -> bool {
        self.editing
    }

    /// En edición están por encima de todo, para poder cogerlos.
    pub fn edit(&mut self, editing: bool) -> Result<()> {
        if editing == self.editing {
            return Ok(());
        }
        self.keep_text();
        self.editing = editing;
        self.dragging = None;
        if editing {
            for widget in &mut self.list {
                widget.stop_writing();
            }
            return self.raise();
        }
        for widget in &self.list {
            widget.lower()?;
        }
        self.save();
        Ok(())
    }

    fn raise(&self) -> Result<()> {
        self.list.iter().try_for_each(Widget::raise)
    }

    pub fn rects(&self) -> Vec<Rect> {
        self.list.iter().map(Widget::rect).collect()
    }

    /// Apunta uno nuevo en un hueco de `area`; falta volver a crearlos.
    pub fn add(&mut self, kind: WidgetKind, number: usize, monitor: Monitor, area: Rect) {
        let taken: Vec<Rect> = self.list.iter().map(Widget::rect).collect();
        let (x, y) = free_spot(&taken, area, blazon_core::scale(SPACING, monitor.dpi));
        let logical = |physical: i32| physical * 96 / monitor.dpi as i32;
        self.sync();
        self.saved.push(Config {
            kind,
            monitor: number,
            x: logical(x - monitor.rect.left),
            y: logical(y - monitor.rect.top),
            zoom: 1.0,
            design: 0,
            text: String::new(),
        });
        self.write();
    }

    /// Nombre de monitor y sitio de uno, para abrir algo a su lado.
    pub fn place_of(&self, hwnd: HWND) -> Option<(Monitor, Rect)> {
        let widget = self.list.iter().find(|widget| widget.hwnd() == hwnd)?;
        Some((widget.monitor(), widget.rect()))
    }

    pub fn has_text(&self, hwnd: HWND) -> bool {
        let widget = self.list.iter().find(|widget| widget.hwnd() == hwnd);
        widget.is_some_and(|widget| !widget.config.text.trim().is_empty())
    }

    pub fn remove(&mut self, hwnd: HWND) {
        self.keep_text();
        self.list.retain(|widget| widget.hwnd() != hwnd);
        self.follow_media();
        self.save();
    }

    pub fn has_designs(&self, hwnd: HWND) -> bool {
        let widget = self.list.iter().find(|widget| widget.hwnd() == hwnd);
        widget.is_some_and(|widget| widget.config.kind.designs() > 1)
    }

    /// Pasa al siguiente diseño.
    pub fn change_design(&mut self, hwnd: HWND) {
        if let Some(widget) = self.find(hwnd) {
            widget.change_design();
            self.save();
        }
    }

    pub fn pointer(
        &mut self,
        hwnd: HWND,
        at: Option<(i32, i32)>,
        monitors: &[Monitor],
    ) -> Result<()> {
        if let Some((dragged, x, y)) = self.dragging {
            let (left, top) = window::cursor();
            if let Some(widget) = self.find(dragged) {
                widget.drag_to(left - x, top - y, monitors)?;
            }
        } else if !self.editing
            && let Some(widget) = self.find(hwnd)
        {
            widget.pointer(at);
        }
        Ok(())
    }

    pub fn press(&mut self, hwnd: HWND, x: i32, y: i32) {
        let editing = self.editing;
        if let Some(widget) = self.find(hwnd)
            && editing
            && !widget.closes_at(x, y)
        {
            self.dragging = Some((hwnd, x, y));
        }
    }

    /// Devuelve si hay que quitarlo.
    pub fn click(&mut self, gpu: &Gpu, hwnd: HWND, x: i32, y: i32) -> bool {
        if self.dragging.take().is_some() {
            self.save();
            return false;
        }
        let editing = self.editing;
        let Some(widget) = self.find(hwnd) else {
            return false;
        };
        if editing {
            return widget.closes_at(x, y);
        }
        if let Some(Command::Media(command)) = widget.click(gpu, x, y)
            && let Some(worker) = &mut self.worker
        {
            worker.media(Request::MediaCommand(command));
        }
        false
    }

    /// En edición, la rueda cambia el tamaño. Si no, pasa entre las aplicaciones
    /// que reproducen algo.
    pub fn wheel(&mut self, hwnd: HWND, notches: i32) {
        if self.editing
            && let Some(widget) = self.find(hwnd)
        {
            widget.resize(notches);
            self.save();
        } else if !self.editing
            && self
                .find(hwnd)
                .is_some_and(|widget| widget.config.kind == WidgetKind::Media)
            && let Some(worker) = &mut self.worker
        {
            worker.media(Request::MediaTurn(-notches));
        }
    }

    pub fn text(&mut self, letter: char) {
        if let Some(widget) = self.list.iter_mut().find(|widget| widget.is_writing()) {
            widget.text(letter);
            events::schedule_tick(widget.hwnd(), SAVE_MS);
        }
    }

    pub fn key(&mut self, gpu: &Gpu, key: Key) {
        let Some(widget) = self.list.iter_mut().find(|widget| widget.is_writing()) else {
            return;
        };
        if key.code == VK_ESCAPE.0 {
            let hwnd = widget.hwnd();
            self.dismiss(hwnd);
        } else {
            widget.key(gpu, key);
            events::schedule_tick(widget.hwnd(), SAVE_MS);
        }
    }

    /// Ha perdido el foco: deja de escribirse en él.
    pub fn dismiss(&mut self, hwnd: HWND) {
        self.keep_text();
        if let Some(widget) = self.find(hwnd) {
            widget.stop_writing();
        }
    }

    /// Guarda lo que se esté escribiendo.
    pub fn keep_text(&mut self) {
        let mut changed = false;
        for widget in &mut self.list {
            changed |= widget.keep_text();
        }
        if changed {
            self.save();
        }
    }

    fn sync(&mut self) -> bool {
        let configs: Vec<Config> = self
            .list
            .iter()
            .map(|widget| widget.config.clone())
            .collect();
        let changed = configs != self.saved;
        self.saved = configs;
        changed
    }

    fn save(&mut self) {
        if self.sync() {
            self.write();
        }
    }

    fn write(&self) {
        if self.broken {
            log("widgets.toml tiene un error: no se guardan los cambios");
        } else if let Err(error) = save_widgets(&self.folder, &self.saved) {
            log(&format!("no se pudieron guardar los widgets: {error}"));
        }
    }
}

/// Cuánto tiene que bajar `rect` para no pisar a ninguno, sin pasar de `bottom`.
fn clear_of(placed: &[Rect], rect: Rect, bottom: i32) -> i32 {
    let mut moved = rect;
    while let Some(other) = placed.iter().find(|other| other.intersects(moved)) {
        let height = moved.height();
        moved.top = other.bottom;
        moved.bottom = moved.top + height;
        if moved.bottom > bottom {
            return 0;
        }
    }
    moved.top - rect.top
}

/// Primer sitio libre, por columnas desde la derecha. Si no hay ninguno, la
/// esquina.
fn free_spot(taken: &[Rect], area: Rect, spacing: i32) -> (i32, i32) {
    // Aún no se sabe cuánto ocupará: se busca sitio para uno corriente.
    let (width, height) = (spacing * 14, spacing * 10);
    let mut left = area.right - spacing - width;
    while left >= area.left + spacing {
        let mut top = area.top + spacing;
        while top + height <= area.bottom {
            let spot = Rect {
                left: left - spacing / 2,
                top: top - spacing / 2,
                right: left + width,
                bottom: top + height,
            };
            if !taken.iter().any(|other| other.intersects(spot)) {
                return (left, top);
            }
            top += spacing;
        }
        left -= width + spacing;
    }
    (area.left + spacing, area.top + spacing)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widgets_that_grow_make_room() {
        let rect = |top: i32, bottom: i32| Rect {
            left: 0,
            top,
            right: 100,
            bottom,
        };
        let placed = [rect(0, 120), rect(120, 200)];
        assert_eq!(clear_of(&placed, rect(100, 150), 1000), 100);
        assert_eq!(clear_of(&placed, rect(200, 250), 1000), 0);
        assert_eq!(clear_of(&placed, rect(100, 150), 220), 0);
    }

    #[test]
    fn new_widgets_do_not_pile_up() {
        let area = Rect {
            left: 50,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let mut taken: Vec<Rect> = Vec::new();
        for _ in 0..8 {
            let (left, top) = free_spot(&taken, area, 24);
            let rect = Rect {
                left,
                top,
                right: left + 336,
                bottom: top + 240,
            };
            assert!(area.covers(rect));
            assert!(!taken.iter().any(|other| other.intersects(rect)));
            taken.push(rect);
        }
    }
}
