//! Acople de ventanas, al arrastrarlas. Cerca del borde de otra, se pega a él.
//! Con Mayúsculas, sobre un lado de otra, se reparten el sitio de esta.
//!
//! Solo actúa cuando el usuario mueve una ventana, y al soltarla: mientras la
//! mueve la coloca su programa, y tirarían los dos. Junto al borde de la
//! pantalla no hace nada, que ahí acopla Windows.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use anyhow::Result;
use blazon_core::{
    Edge, Rect, magnet, scale,
    tiles::{self, Tile, Tiles},
};
use blazon_win::{
    docking::{self, Standing, is_shift_down, measure, place, put},
    monitors::Monitor,
};
use windows::Win32::Foundation::{HINSTANCE, HWND};

use crate::{
    INDICATOR_CLASS, events,
    render::{Canvas, Gpu},
    state::State,
    window::{self, Window},
};

/// La parte de cada lado en la que se acopla, y lo más que mide.
const BAND: f32 = 0.35;
const BAND_MAX: i32 = 500;
/// Junto al borde de la pantalla acopla Windows.
const SCREEN_EDGE: i32 = 24;
/// A esta distancia se pega a otra ventana, y lo que mide la línea que lo dice.
const REACH: i32 = 16;
const LINE: i32 = 4;
/// Lo que hay que mover una ventana acoplada para sacarla.
const LOOSE: i32 = 24;
/// Entre un ajuste y el siguiente mientras se mueve el borde común.
const PACE: Duration = Duration::from_millis(16);
/// Lo que se da a los programas para colocarse antes de comprobarlo.
const SETTLE_MS: u32 = 250;
/// Lo que puede apartarse una ventana de su sitio: algunas miden por letras.
const TOLERANCE: i32 = 48;
const RADIUS: i32 = 10;
const EDGES: [Edge; 4] = [Edge::Left, Edge::Top, Edge::Right, Edge::Bottom];

/// Lo que pasará al soltarla.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Aim {
    plan: Plan,
    /// Lo que se enseña.
    mark: Rect,
    dpi: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Plan {
    /// Se reparte con `target` su sitio, que es `area`.
    Share {
        target: Tile,
        edge: Edge,
        area: Rect,
    },
    /// Se queda ahí, pegada a otra.
    Stick(Rect),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Unknown,
    Moving,
    Resizing,
}

/// La ventana que tiene cogida el usuario.
struct Held {
    hwnd: HWND,
    start: Rect,
    action: Action,
    /// Lo que se sabe de ella, en cuanto hace falta.
    tile: Option<Option<Tile>>,
    /// Lo mismo, de la última por la que ha pasado.
    below: Option<(HWND, Option<Tile>)>,
    /// Los bordes que ha movido.
    pulled: [bool; 4],
    /// Estaba acoplada y se ha sacado.
    loosened: bool,
    last: Instant,
}

/// Dónde quedará la ventana.
struct Guide {
    // Se sueltan en este orden.
    canvas: Canvas,
    window: Window,
    shown: Option<Aim>,
}

#[derive(Default)]
pub struct Docking {
    groups: Vec<Tiles>,
    /// El tamaño de antes de acoplarlas.
    sizes: HashMap<isize, (i32, i32)>,
    held: Option<Held>,
    guide: Option<Guide>,
    /// Comprobaciones que faltan tras recolocarlas.
    checks: u8,
}

impl Docking {
    pub fn has(&self, hwnd: HWND) -> bool {
        let guide = self.guide.as_ref();
        guide.is_some_and(|guide| guide.window.hwnd() == hwnd)
    }

    /// Se olvidan; cada ventana se queda donde está.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn grab(&mut self, hwnd: HWND, enabled: bool) {
        self.held = None;
        if !enabled && self.group_of(id(hwnd)).is_none() {
            return;
        }
        self.held = place(hwnd).map(|start| Held {
            hwnd,
            start,
            action: Action::Unknown,
            tile: None,
            below: None,
            pulled: [false; 4],
            loosened: false,
            last: Instant::now(),
        });
    }

    /// La está moviendo o estirando. `free`: el puntero no está en una barra.
    pub fn carry(
        &mut self,
        gpu: &Gpu,
        instance: HINSTANCE,
        state: &State,
        monitors: &[Monitor],
        free: bool,
    ) -> Result<()> {
        let Some(held) = &mut self.held else {
            return Ok(());
        };
        let Some(now) = place(held.hwnd) else {
            return Ok(());
        };
        if held.action == Action::Unknown && now != held.start {
            held.action = if now.is_resized_from(held.start) {
                Action::Resizing
            } else {
                Action::Moving
            };
        }
        match held.action {
            Action::Unknown => Ok(()),
            Action::Resizing => {
                self.stretch(now, false);
                Ok(())
            }
            Action::Moving => {
                self.loosen(gpu, instance, now)?;
                let aim = if !free {
                    None
                } else if is_shift_down() {
                    self.share(state, monitors)
                } else {
                    self.touch(state, monitors, now)
                };
                self.point(gpu, instance, state, aim)
            }
        }
    }

    /// La suelta.
    pub fn release(&mut self, gpu: &Gpu, instance: HINSTANCE) -> Result<()> {
        let aim = self.guide.as_ref().and_then(|guide| guide.shown);
        self.hide();
        let now = self.held.as_ref().and_then(|held| place(held.hwnd));
        if let (Some(Action::Resizing), Some(now)) =
            (self.held.as_ref().map(|held| held.action), now)
        {
            self.stretch(now, true);
            self.held = None;
            return self.check_later(gpu, instance);
        }
        let Some(held) = self.held.take() else {
            return Ok(());
        };
        if held.action != Action::Moving {
            return Ok(());
        }
        let Some(aim) = aim else {
            if held.loosened {
                self.give_size_back(&held, now);
            } else if self.group_of(id(held.hwnd)).is_some() {
                // Apenas se ha movido: vuelve a su sitio.
                self.arrange(None, None);
            }
            return Ok(());
        };
        let (target, edge, area) = match aim.plan {
            Plan::Share { target, edge, area } => (target, edge, area),
            Plan::Stick(place) => {
                put(held.hwnd, place);
                return Ok(());
            }
        };
        let Some(Some(tile)) = held.tile else {
            return Ok(());
        };
        let index = self.group_of(target.id).unwrap_or_else(|| {
            self.groups.push(Tiles::new(area, target));
            self.groups.len() - 1
        });
        if self.groups[index].dock(target.id, tile, edge) {
            let size = (held.start.width(), held.start.height());
            // Si ya estaba acoplada, vale el de antes.
            self.sizes.entry(tile.id).or_insert(size);
            self.arrange(None, Some(target.id));
            self.check_later(gpu, instance)?;
        }
        self.tidy();
        Ok(())
    }

    /// Toca comprobar que cada ventana está en su sitio. También corrige a
    /// FancyZones, que con Mayúsculas la pone a la vez en una de sus zonas.
    pub fn tick(&mut self) {
        if let Some(guide) = &self.guide {
            events::stop_tick(guide.window.hwnd());
        }
        if self.checks == 0 {
            return;
        }
        self.checks -= 1;
        if self.checks == 0 {
            // Las que no se han dejado colocar, fuera.
            self.reconcile();
            self.guide = None;
        } else if let Some(guide) = &self.guide {
            self.arrange(None, None);
            events::schedule_tick(guide.window.hwnd(), SETTLE_MS);
        }
    }

    /// Alguna ventana se ha cerrado, se ha minimizado o la ha movido otro.
    pub fn windows_changed(&mut self) {
        if self.held.is_none() && self.checks == 0 {
            self.reconcile();
        }
    }

    fn reconcile(&mut self) {
        let mut changed = false;
        for group in &mut self.groups {
            let standings: Vec<_> = group
                .places()
                .into_iter()
                .map(|(id, area)| (id, area, docking::standing(handle(id))))
                .collect();
            if standings
                .iter()
                .all(|(.., standing)| *standing == Standing::Elsewhere)
            {
                continue;
            }
            for (id, area, standing) in standings {
                let stays = match standing {
                    Standing::Here => place(handle(id)).is_some_and(|now| is_near(now, area)),
                    Standing::Zoomed => true,
                    Standing::Elsewhere | Standing::Gone => false,
                };
                if !stays {
                    group.remove(id);
                    self.sizes.remove(&id);
                    changed = true;
                }
            }
        }
        if changed {
            self.arrange(None, None);
            self.tidy();
        }
    }

    /// Una ventana sola ya no está acoplada.
    fn tidy(&mut self) {
        self.groups.retain(|group| group.places().len() > 1);
        let groups = &self.groups;
        self.sizes
            .retain(|id, _| groups.iter().any(|group| group.place(*id).is_some()));
    }

    fn group_of(&self, id: isize) -> Option<usize> {
        let mut groups = self.groups.iter();
        groups.position(|group| group.place(id).is_some())
    }

    /// Cada una a su sitio, menos `except`. Las maximizadas se dejan, salvo
    /// `restore`.
    fn arrange(&self, except: Option<isize>, restore: Option<isize>) {
        for (id, area) in self.groups.iter().flat_map(Tiles::places) {
            let standing = docking::standing(handle(id));
            let useful = standing == Standing::Here || restore == Some(id);
            if useful && except != Some(id) {
                put(handle(id), area);
            }
        }
    }

    /// Las demás siguen al borde que mueve el usuario.
    fn stretch(&mut self, now: Rect, last: bool) {
        let Some(held) = &mut self.held else { return };
        if !last && held.last.elapsed() < PACE {
            return;
        }
        held.last = Instant::now();
        let id = id(held.hwnd);
        let mut groups = self.groups.iter_mut();
        let Some(group) = groups.find(|group| group.place(id).is_some()) else {
            return;
        };
        for (edge, pulled) in EDGES.into_iter().zip(&mut held.pulled) {
            *pulled |= side(now, edge) != side(held.start, edge);
            if *pulled {
                group.pull(id, edge, side(now, edge));
            }
        }
        self.arrange((!last).then_some(id), None);
    }

    /// Si estaba acoplada y se aleja, deja su sitio a las demás.
    fn loosen(&mut self, gpu: &Gpu, instance: HINSTANCE, now: Rect) -> Result<()> {
        let Some(held) = &mut self.held else {
            return Ok(());
        };
        let id = id(held.hwnd);
        let far = (now.left - held.start.left)
            .abs()
            .max((now.top - held.start.top).abs())
            > LOOSE;
        let mut groups = self.groups.iter_mut();
        let Some(group) = groups.find(|group| far && group.place(id).is_some()) else {
            return Ok(());
        };
        group.remove(id);
        held.loosened = true;
        self.arrange(None, None);
        // El tamaño de antes aún hace falta.
        let size = self.sizes.get(&id).copied();
        self.tidy();
        self.sizes.extend(size.map(|size| (id, size)));
        self.ensure_guide(gpu, instance).map(|_| ())
    }

    /// Como era antes de acoplarla, con el puntero en el mismo punto de su
    /// barra de título. Si ya la ha cambiado Windows, se deja.
    fn give_size_back(&mut self, held: &Held, now: Option<Rect>) {
        let Some((width, height)) = self.sizes.remove(&id(held.hwnd)) else {
            return;
        };
        let Some(now) = now else { return };
        let same = now.width() == held.start.width() && now.height() == held.start.height();
        if !same || docking::standing(held.hwnd) != Standing::Here {
            return;
        }
        let x = window::cursor().0.clamp(now.left, now.right);
        let left = x - (x - now.left) * width / now.width().max(1);
        let place = Rect {
            left,
            right: left + width,
            bottom: now.top + height,
            ..now
        };
        put(held.hwnd, place);
    }

    /// Sobre qué lado de qué ventana está el puntero.
    fn share(&mut self, state: &State, monitors: &[Monitor]) -> Option<Aim> {
        let held = self.held.as_mut()?;
        let (x, y) = window::cursor();
        let dpi = screen(monitors, (x, y))?.dpi;
        let mut windows = state.windows.iter();
        let (below, frame) = windows.find_map(|window| {
            let useful = window.hwnd != held.hwnd && !window.minimized;
            let frame = place(window.hwnd).filter(|frame| useful && frame.contains(x, y))?;
            Some((window, frame))
        })?;
        if below.fullscreen {
            return None;
        }
        let edge = nearest(frame, (x, y), scale(BAND_MAX, dpi))?;
        let tile = (*held.tile.get_or_insert_with(|| measure(held.hwnd)))?;
        let target = match held.below {
            Some((hwnd, tile)) if hwnd == below.hwnd => tile,
            _ => {
                let tile = measure(below.hwnd);
                held.below = Some((below.hwnd, tile));
                tile
            }
        }?;
        let mut groups = self.groups.iter();
        let area = groups.find_map(|group| group.place(target.id));
        let area = area.unwrap_or(frame);
        let place = tiles::half(area, target, tile, edge)?;
        Some(Aim {
            plan: Plan::Share { target, edge, area },
            mark: place.inset(scale(6, dpi)),
            dpi,
        })
    }

    /// A qué borde se pegaría si se soltara ahora.
    fn touch(&self, state: &State, monitors: &[Monitor], now: Rect) -> Option<Aim> {
        let held = self.held.as_ref()?;
        // Al sacarla de un acople recupera su tamaño: no se sabe dónde caerá.
        if held.loosened || self.group_of(id(held.hwnd)).is_some() {
            return None;
        }
        let dpi = screen(monitors, window::cursor())?.dpi;
        let windows = state.windows.iter();
        let others: Vec<Rect> = windows
            .filter(|window| window.hwnd != held.hwnd && !window.minimized)
            .filter_map(|window| place(window.hwnd))
            .collect();
        let found = magnet::stick(now, &others, scale(REACH, dpi))?;
        let half = scale(LINE, dpi) / 2;
        let mark = if found.line.width() == 0 {
            Rect {
                left: found.line.left - half,
                right: found.line.right + half,
                ..found.line
            }
        } else {
            found.line.inset_vertical(-half)
        };
        Some(Aim {
            plan: Plan::Stick(found.place),
            mark,
            dpi,
        })
    }

    fn point(
        &mut self,
        gpu: &Gpu,
        instance: HINSTANCE,
        state: &State,
        aim: Option<Aim>,
    ) -> Result<()> {
        let Some(aim) = aim else {
            self.hide();
            return Ok(());
        };
        let guide = self.ensure_guide(gpu, instance)?;
        let shown = guide.shown.replace(aim);
        // Al pegarse, la línea es la misma aunque la ventana se mueva.
        if shown.is_some_and(|old| old.mark == aim.mark) {
            return Ok(());
        }
        guide.show(gpu, state, aim)
    }

    fn ensure_guide(&mut self, gpu: &Gpu, instance: HINSTANCE) -> Result<&mut Guide> {
        let guide = match self.guide.take() {
            Some(guide) => guide,
            None => {
                let rect = Rect {
                    left: 0,
                    top: 0,
                    right: 1,
                    bottom: 1,
                };
                let window = Window::ornament(instance, INDICATOR_CLASS, rect)?;
                Guide {
                    canvas: gpu.canvas(window.hwnd(), (1, 1))?,
                    window,
                    shown: None,
                }
            }
        };
        Ok(self.guide.insert(guide))
    }

    fn hide(&mut self) {
        if let Some(guide) = &mut self.guide
            && guide.shown.take().is_some()
        {
            guide.window.hide();
        }
    }

    fn check_later(&mut self, gpu: &Gpu, instance: HINSTANCE) -> Result<()> {
        self.checks = 2;
        let guide = self.ensure_guide(gpu, instance)?;
        events::schedule_tick(guide.window.hwnd(), SETTLE_MS);
        Ok(())
    }
}

impl Guide {
    fn show(&mut self, gpu: &Gpu, state: &State, aim: Aim) -> Result<()> {
        let mark = aim.mark;
        let size = (mark.width(), mark.height());
        self.window.set_rect(mark)?;
        gpu.resize(&mut self.canvas, size)?;
        let whole = Rect {
            left: 0,
            top: 0,
            right: size.0,
            bottom: size.1,
        };
        let (palette, style) = (&state.palette, &state.style);
        let end = palette.second.unwrap_or(palette.accent);
        gpu.draw(&self.canvas, aim.dpi as f32 / 96.0, |painter| {
            if let Plan::Stick(_) = aim.plan {
                let radius = size.0.min(size.1) as f32 / 2.0;
                return painter.fill(whole, radius, palette.accent, 1.0);
            }
            let radius = if style.brackets {
                0.0
            } else {
                scale(RADIUS, aim.dpi) as f32
            };
            let stops = [(0.0, palette.accent, 0.30), (1.0, end, 0.30)];
            painter.gradient_along(whole, radius, &stops)?;
            painter.outline_fading(whole, radius, (palette.accent, end), (1.0, 1.0))
        })?;
        self.window.show();
        Ok(())
    }
}

/// El monitor del puntero, si no está junto a su borde.
fn screen(monitors: &[Monitor], (x, y): (i32, i32)) -> Option<Monitor> {
    let mut monitors = monitors.iter();
    let monitor = *monitors.find(|monitor| monitor.rect.contains(x, y))?;
    let inside = monitor.rect.inset(scale(SCREEN_EDGE, monitor.dpi));
    inside.contains(x, y).then_some(monitor)
}

/// El lado más cercano al puntero, si está junto a alguno.
fn nearest(area: Rect, (x, y): (i32, i32), most: i32) -> Option<Edge> {
    let band = |length: i32| ((length as f32 * BAND) as i32).min(most).max(1) as f32;
    let (across, down) = (band(area.width()), band(area.height()));
    let depth = |edge| match edge {
        Edge::Left => (x - area.left) as f32 / across,
        Edge::Right => (area.right - x) as f32 / across,
        Edge::Top => (y - area.top) as f32 / down,
        Edge::Bottom => (area.bottom - y) as f32 / down,
    };
    let edge = EDGES
        .into_iter()
        .min_by(|a, b| depth(*a).total_cmp(&depth(*b)))?;
    (depth(edge) < 1.0).then_some(edge)
}

fn is_near(now: Rect, wanted: Rect) -> bool {
    EDGES
        .into_iter()
        .all(|edge| (side(now, edge) - side(wanted, edge)).abs() <= TOLERANCE)
}

const fn side(area: Rect, edge: Edge) -> i32 {
    match edge {
        Edge::Left => area.left,
        Edge::Top => area.top,
        Edge::Right => area.right,
        Edge::Bottom => area.bottom,
    }
}

fn id(hwnd: HWND) -> isize {
    hwnd.0 as isize
}

fn handle(id: isize) -> HWND {
    HWND(id as _)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_near_a_side() {
        let area = Rect {
            left: 0,
            top: 0,
            right: 2000,
            bottom: 1000,
        };
        assert_eq!(nearest(area, (1000, 500), 200), None);
        assert_eq!(nearest(area, (100, 500), 200), Some(Edge::Left));
        assert_eq!(nearest(area, (250, 500), 200), None);
        assert_eq!(nearest(area, (1000, 20), 200), Some(Edge::Top));
        assert_eq!(nearest(area, (1990, 900), 200), Some(Edge::Right));
    }
}
