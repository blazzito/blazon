//! Grupos de iconos del escritorio. Mientras están, los iconos de Windows se
//! ocultan; los archivos no se mueven de su carpeta.
//!
//! Solo los despierta un cambio en el escritorio o el ratón.

mod finder;
mod group;

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::Result;
use blazon_config::{Group as Config, Groups as Saved, WidgetStyle, load_groups, save_groups};
use blazon_core::{
    Rect,
    groups::{Class, Rule, assign, classify, free_place},
    scale,
    search::sort_key,
};
use blazon_win::{
    desktop_icons, drag,
    monitors::Monitor,
    shell_items::{Item, Shelf, key_of},
};
use windows::Win32::{
    Foundation::{HINSTANCE, HWND},
    UI::Input::KeyboardAndMouse::{
        GetDoubleClickTime, GetKeyState, VIRTUAL_KEY, VK_CONTROL, VK_LBUTTON, VK_SHIFT,
    },
    UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXDRAG, SM_CYDRAG},
};

use crate::{
    blur::Blur,
    events::{self, Button, Key, Source},
    log,
    render::Gpu,
    state::State,
    window,
};
use group::{Group, Spot};

/// Separación al colocarlos, en píxeles lógicos.
const SPACING: i32 = 16;
/// Lo que baja cada muesca de la rueda, en píxeles lógicos.
const WHEEL_STEP: i32 = 46;

const OTHER: &str = "Otros";
const CLASSES: [(Class, &str); 5] = [
    (Class::Apps, "Aplicaciones"),
    (Class::Games, "Juegos"),
    (Class::Folders, "Carpetas"),
    (Class::Documents, "Documentos"),
    (Class::Other, OTHER),
];

/// Lo que hace falta para crear sus ventanas.
pub struct Ground<'a> {
    pub gpu: &'a Gpu,
    pub blur: Option<&'a Blur>,
    pub instance: HINSTANCE,
    pub style: &'a WidgetStyle,
    pub monitors: &'a [Monitor],
    /// Lo que dejan libre las barras en el primer monitor.
    pub free: Rect,
    /// Dónde están los widgets.
    pub taken: &'a [Rect],
}

#[derive(Clone, Copy)]
enum Grab {
    /// Dónde se cogió, respecto a la esquina.
    Move(i32, i32),
    /// Lo mismo, respecto a la de abajo.
    Stretch(i32, i32),
}

pub struct Groups {
    list: Vec<Group>,
    /// Lo que hay en el archivo.
    saved: Saved,
    /// Tiene cambios que aún no están en el archivo.
    unsaved: bool,
    /// El archivo no se entiende: no se escribe encima.
    broken: bool,
    folder: PathBuf,
    /// Solo mientras están activados.
    shelf: Option<Shelf>,
    items: Vec<(Item, Class)>,
    /// Icono pulsado y dónde: se arrastra en cuanto se mueve.
    held: Option<(HWND, usize, i32, i32)>,
    /// Claves de los iconos que se arrastran.
    dragged: Vec<String>,
    /// El grupo que se arrastra, y si se ha movido desde que se pulsó.
    dragging: Option<(HWND, Grab)>,
    moved: bool,
    /// Último clic, para reconocer el doble.
    last: Option<(HWND, Spot, Instant)>,
}

/// Lo que tiene que hacer el shell tras un clic.
pub enum Outcome {
    Done,
    /// Enseñar el menú del propio grupo.
    Menu,
}

impl Groups {
    /// Falta [`Groups::build`] para que se vean.
    pub fn new(folder: &Path) -> Self {
        let mut groups = Self {
            list: Vec::new(),
            saved: Saved::default(),
            unsaved: false,
            broken: false,
            folder: folder.to_owned(),
            shelf: None,
            items: Vec::new(),
            held: None,
            dragging: None,
            moved: false,
            dragged: Vec::new(),
            last: None,
        };
        groups.reload();
        groups
    }

    /// Lee el archivo. Devuelve si hay que volver a crearlos.
    pub fn reload(&mut self) -> bool {
        match load_groups(&self.folder) {
            Ok(saved) => {
                self.broken = false;
                let changed = saved != self.saved;
                self.saved = saved;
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

    pub const fn is_enabled(&self) -> bool {
        self.saved.enabled
    }

    /// Falta volver a crearlos.
    pub fn enable(&mut self, enabled: bool) {
        self.saved.enabled = enabled;
        self.write();
    }

    /// Los crea, según lo guardado, y conserva los que ya estaban bien. Los
    /// iconos de Windows no se ocultan hasta que los grupos se ven.
    pub fn build(&mut self, ground: &Ground) -> Result<()> {
        let mut old = std::mem::take(&mut self.list);
        self.dragging = None;
        self.held = None;
        self.last = None;
        if !self.saved.enabled {
            self.shelf = None;
            self.items.clear();
            desktop_icons::restore();
            return Ok(());
        }
        if self.shelf.is_none() {
            self.shelf = Shelf::follow(events::signal(Source::Desktop));
        }
        let missing = self.missing();
        let added = !missing.is_empty();
        for (class, name, count) in missing {
            let mut taken: Vec<Rect> = old.iter().map(Group::whole_rect).collect();
            let placed = self.saved.groups.iter();
            taken.extend(placed.map(|config| group::whole_place(config, ground.monitors)));
            let config = place(Some(class), name, count, &taken, ground);
            self.saved.groups.push(config);
        }
        let sorted = self.sorted();
        for (config, items) in self.saved.groups.iter().zip(sorted) {
            // Uno automático sin nada solo estorbaría.
            if config.class.is_some() && items.is_empty() {
                continue;
            }
            let known = old.iter().position(|group| group.config == *config);
            let mut group = if let Some(index) = known {
                old.remove(index)
            } else {
                // Si falta su monitor, se ve en el último hasta que vuelva.
                let index = config.monitor.clamp(1, ground.monitors.len().max(1)) - 1;
                let Some(&monitor) = ground.monitors.get(index) else {
                    continue;
                };
                let group = Group::new(
                    ground.gpu,
                    ground.blur,
                    ground.instance,
                    ground.style.clone(),
                    config.clone(),
                    monitor,
                )?;
                group.settle();
                group
            };
            group.set_items(items);
            self.list.push(group);
        }
        if added {
            self.write();
        }
        Ok(())
    }

    /// Las clases que aún no tienen grupo y lo necesitan, con cuántos iconos.
    fn missing(&self) -> Vec<(Class, &'static str, usize)> {
        let has = |class| self.saved.groups.iter().any(|it| it.class == Some(class));
        let count = |class| self.items.iter().filter(|(_, it)| *it == class).count();
        let mut missing: Vec<_> = CLASSES
            .iter()
            .filter(|(class, _)| !has(*class) && !self.saved.removed.contains(class))
            .map(|&(class, name)| (class, name, count(class)))
            .filter(|&(_, _, count)| count > 0)
            .collect();
        // Lo de los grupos quitados va a «Otros».
        let homeless = self
            .items
            .iter()
            .filter(|(_, class)| self.saved.removed.contains(class) && !has(*class))
            .count();
        let listed = missing.iter().any(|(class, ..)| *class == Class::Other);
        if homeless > 0 && !has(Class::Other) && !listed {
            missing.push((Class::Other, OTHER, homeless));
        }
        missing
    }

    /// Lo que va en cada grupo guardado, por orden alfabético.
    fn sorted(&self) -> Vec<Vec<Item>> {
        let keys: Vec<(&str, Class)> = self
            .items
            .iter()
            .map(|(item, class)| (item.key.as_str(), *class))
            .collect();
        let rules: Vec<Rule> = self
            .saved
            .groups
            .iter()
            .map(|config| Rule {
                class: config.class,
                items: &config.items,
            })
            .collect();
        let mut sorted = vec![Vec::new(); rules.len()];
        for ((item, _), group) in self.items.iter().zip(assign(&keys, &rules)) {
            if let Some(group) = group {
                sorted[group].push(item.clone());
            }
        }
        sorted
    }

    /// Reparte otra vez lo que hay. Devuelve si hay que volver a crearlos,
    /// porque aparece o desaparece alguno.
    fn sort(&mut self) -> bool {
        self.adopt();
        if !self.missing().is_empty() {
            return true;
        }
        let wanted: Vec<(&Config, Vec<Item>)> = self
            .saved
            .groups
            .iter()
            .zip(self.sorted())
            .filter(|(config, items)| config.class.is_none() || !items.is_empty())
            .collect();
        let same = wanted.len() == self.list.len()
            && wanted
                .iter()
                .zip(&self.list)
                .all(|((config, _), group)| **config == group.config);
        if same {
            for (group, (_, items)) in self.list.iter_mut().zip(wanted) {
                group.set_items(items);
            }
        }
        !same
    }

    pub fn clear(&mut self) {
        self.list.clear();
        self.dragging = None;
        self.held = None;
        self.last = None;
    }

    pub fn restyle(&mut self, style: &WidgetStyle) {
        for group in &mut self.list {
            group.restyle(style);
        }
    }

    /// Hay que dibujarlos otra vez, por ejemplo con otros colores.
    pub fn touch(&mut self) {
        self.list.iter_mut().for_each(Group::touch);
    }

    /// Dibuja los que hayan cambiado y se vean.
    pub fn refresh(&mut self, gpu: &Gpu, state: &State) -> Result<()> {
        self.list
            .iter_mut()
            .try_for_each(|group| group.refresh(gpu, state))
    }

    pub fn windows_changed(&self) {
        self.list.iter().for_each(Group::settle);
    }

    /// Explorer ha vuelto a empezar, y enseña otra vez sus iconos.
    pub fn explorer_restarted(&self) {
        if let Some(shelf) = &self.shelf {
            shelf.refresh();
        }
    }

    /// Recoge lo que hay en el escritorio. Devuelve si hay que volver a crear
    /// las ventanas, porque aparece o desaparece algún grupo.
    pub fn receive(&mut self, gpu: &Gpu) -> bool {
        let Some(contents) = self.shelf.as_ref().and_then(Shelf::receive) else {
            return false;
        };
        if contents.bin {
            for item in &contents.items {
                if item.path.starts_with("::") {
                    gpu.forget_icon(&item.path);
                }
            }
            self.touch();
        }
        let classes = contents.items.into_iter().map(|item| {
            let class = classify(&item.path, item.folder, item.target.as_deref());
            (item, class)
        });
        self.items = classes.collect();
        self.items
            .sort_by_cached_key(|(item, _)| sort_key(&item.name));
        self.sort()
    }

    /// Recoge lo que se ha soltado en un grupo. Devuelve lo mismo que
    /// [`Groups::receive`].
    pub fn dropped(&mut self) -> bool {
        let mut again = false;
        for dropped in drag::take() {
            let keys = match dropped.names {
                None => std::mem::take(&mut self.dragged),
                // Aún no han llegado: se apunta dónde irán.
                Some(names) => names.iter().map(|name| key_of(name)).collect(),
            };
            again |= self.put(dropped.window, &keys);
        }
        again
    }

    /// Lleva esos elementos al grupo de esa ventana.
    fn put(&mut self, hwnd: HWND, keys: &[String]) -> bool {
        self.adopt();
        let Some(index) = self.index(hwnd) else {
            return false;
        };
        for config in &mut self.saved.groups {
            config.items.retain(|item| !keys.contains(item));
        }
        self.saved.groups[index].items.extend_from_slice(keys);
        self.write();
        // Solo cambia lo que tienen: no hace falta crear otras ventanas.
        for group in &mut self.list {
            let open = &mut group.config;
            let mut known = self.saved.groups.iter();
            if let Some(config) = known.find(|config| is_same(config, open)) {
                open.items.clone_from(&config.items);
            }
        }
        self.sort()
    }

    /// Posición en lo guardado del grupo de esa ventana.
    fn index(&self, hwnd: HWND) -> Option<usize> {
        let open = self.list.iter().find(|group| group.hwnd() == hwnd)?;
        let mut saved = self.saved.groups.iter();
        saved.position(|config| is_same(config, &open.config))
    }

    /// Uno vacío junto al de esa ventana. Falta volver a crearlos.
    pub fn add(&mut self, hwnd: HWND) {
        self.adopt();
        let Some(near) = self.index(hwnd) else {
            return;
        };
        let near = &self.saved.groups[near];
        let (width, height) = group::natural(0);
        let mut number = 1;
        let name = loop {
            let name = match number {
                1 => "Nuevo grupo".to_owned(),
                _ => format!("Nuevo grupo {number}"),
            };
            if self.saved.groups.iter().all(|config| config.name != name) {
                break name;
            }
            number += 1;
        };
        let config = Config {
            class: None,
            name,
            monitor: near.monitor,
            x: near.x + near.width + SPACING,
            y: near.y,
            width,
            height,
            collapsed: false,
            items: Vec::new(),
        };
        self.saved.groups.push(config);
        self.write();
    }

    /// Empieza a escribir el nombre del último.
    pub fn name_last(&mut self) {
        if let Some(group) = self.list.last_mut() {
            group.start_naming();
        }
    }

    pub fn rename(&mut self, hwnd: HWND) {
        if let Some(group) = self.find(hwnd) {
            group.start_naming();
        }
    }

    /// «Otros» recoge lo que no tiene sitio: no se puede quitar.
    pub fn can_remove(&self, hwnd: HWND) -> bool {
        let mut open = self.list.iter();
        open.any(|group| group.hwnd() == hwnd && group.config.class != Some(Class::Other))
    }

    /// Lo que tenía pasa a donde le toque. Falta volver a crearlos.
    pub fn remove(&mut self, hwnd: HWND) {
        self.adopt();
        let Some(index) = self.index(hwnd) else {
            return;
        };
        let config = self.saved.groups.remove(index);
        self.saved.removed.extend(config.class);
        self.write();
    }

    /// Solo los automáticos, como la primera vez. Falta volver a crearlos.
    pub fn reset(&mut self) {
        self.saved.groups.clear();
        self.saved.removed.clear();
        self.write();
    }

    /// Con los grupos ya a la vista, sobran los iconos de Windows.
    pub fn hide_windows_icons(&self) {
        if !self.list.is_empty()
            && let Err(error) = desktop_icons::hide()
        {
            log(&format!("no se ocultan los iconos de Windows: {error}"));
        }
    }

    pub fn has(&self, hwnd: HWND) -> bool {
        self.list.iter().any(|group| group.hwnd() == hwnd)
    }

    fn find(&mut self, hwnd: HWND) -> Option<&mut Group> {
        self.list.iter_mut().find(|group| group.hwnd() == hwnd)
    }

    pub fn pointer(
        &mut self,
        gpu: &Gpu,
        hwnd: HWND,
        at: Option<(i32, i32)>,
        monitors: &[Monitor],
    ) -> Result<()> {
        let Some((grabbed, grab)) = self.dragging else {
            if self.pulled(hwnd, at) {
                self.drag_out(hwnd);
            } else if let Some(group) = self.find(hwnd) {
                group.pointer(at);
            }
            return Ok(());
        };
        let (x, y) = window::cursor();
        self.moved = true;
        let Some(group) = self.find(grabbed) else {
            return Ok(());
        };
        match grab {
            Grab::Move(left, top) => group.move_to(gpu, (x - left, y - top), monitors),
            Grab::Stretch(right, bottom) => group.stretch_to(gpu, x - right, y - bottom),
        }
    }

    /// Se ha tirado lo bastante del icono pulsado como para arrastrarlo.
    fn pulled(&self, hwnd: HWND, at: Option<(i32, i32)>) -> bool {
        let (Some((from, _, x, y)), Some(at)) = (self.held, at) else {
            return false;
        };
        // SAFETY: Solo lee ajustes.
        let slack = unsafe { (GetSystemMetrics(SM_CXDRAG), GetSystemMetrics(SM_CYDRAG)) };
        let far = (at.0 - x).abs() > slack.0 || (at.1 - y).abs() > slack.1;
        from == hwnd && far && held(VK_LBUTTON)
    }

    /// Arrastra lo elegido hasta que se suelte, dentro o fuera de Blazon.
    fn drag_out(&mut self, hwnd: HWND) {
        let Some((_, index, ..)) = self.held.take() else {
            return;
        };
        self.last = None;
        let Some(group) = self.find(hwnd) else {
            return;
        };
        if !group.selection.has(index) {
            group.selection.click(index, false, false);
            group.touch();
        }
        let paths = group.chosen();
        self.dragged = group.chosen_keys();
        if let Err(error) = drag::start(hwnd, &paths) {
            log(&format!("no se pudo arrastrar: {error}"));
        }
    }

    pub fn press(&mut self, hwnd: HWND, x: i32, y: i32) {
        self.held = None;
        let Some(group) = self.find(hwnd) else {
            return;
        };
        let rect = group.rect();
        let grab = match group.spot(x, y) {
            Spot::Header => Grab::Move(x, y),
            Spot::Grip => Grab::Stretch(x - rect.width(), y - rect.height()),
            Spot::Item(index) => {
                self.held = Some((hwnd, index, x, y));
                return;
            }
            _ => return,
        };
        self.dragging = Some((hwnd, grab));
        self.moved = false;
    }

    pub fn click(
        &mut self,
        gpu: &Gpu,
        hwnd: HWND,
        button: Button,
        (x, y): (i32, i32),
    ) -> Result<Outcome> {
        self.held = None;
        if self.dragging.take().is_some() && self.moved {
            self.save();
            return Ok(Outcome::Done);
        }
        for group in &mut self.list {
            if group.hwnd() != hwnd {
                group.clear_selection();
            }
        }
        let (ctrl, shift) = (held(VK_CONTROL), held(VK_SHIFT));
        let Some(group) = self.list.iter_mut().find(|group| group.hwnd() == hwnd) else {
            return Ok(Outcome::Done);
        };
        let spot = group.spot(x, y);
        let double = button == Button::Left && is_double(&mut self.last, hwnd, spot);
        match (button, spot) {
            (Button::Left, Spot::Item(_)) if double && !ctrl && !shift => {
                if let Some(shelf) = &self.shelf {
                    shelf.open(group.chosen());
                }
            }
            (Button::Left, Spot::Item(index)) => {
                group.selection.click(index, ctrl, shift);
                group.touch();
            }
            (Button::Left, Spot::Find) => group.toggle_search(gpu)?,
            (Button::Left, Spot::Fold) => {
                group.fold(gpu)?;
                self.save();
            }
            (Button::Left, Spot::Header) if double => {
                group.fold(gpu)?;
                self.save();
            }
            (Button::Left, _) => group.clear_selection(),
            (Button::Right, Spot::Item(index)) => {
                if !group.selection.has(index) {
                    group.selection.click(index, false, false);
                    group.touch();
                }
                if let Some(shelf) = &self.shelf {
                    shelf.menu(group.chosen(), window::cursor(), shift);
                }
            }
            (Button::Right, _) => return Ok(Outcome::Menu),
            (Button::Middle, _) => {}
        }
        Ok(Outcome::Done)
    }

    /// Se está escribiendo en alguno, y el teclado es suyo.
    pub fn is_writing(&self) -> bool {
        self.list.iter().any(Group::is_writing)
    }

    pub fn text(&mut self, letter: char) {
        if let Some(group) = self.list.iter_mut().find(|group| group.is_writing()) {
            group.text(letter);
        }
    }

    pub fn key(&mut self, key: Key) {
        if let Some(group) = self.list.iter_mut().find(|group| group.is_writing()) {
            let paths = group.key(key);
            if let (Some(shelf), false) = (&self.shelf, paths.is_empty()) {
                shelf.open(paths);
                group.stop_search();
            }
            // Puede haber cambiado su nombre.
            if !group.is_writing() {
                self.save();
            }
        }
    }

    /// Ha perdido el foco: deja de escribirse en él.
    pub fn dismiss(&mut self, hwnd: HWND) {
        if let Some(group) = self.find(hwnd) {
            group.stop_search();
            self.save();
        }
    }

    pub fn wheel(&mut self, hwnd: HWND, notches: i32) {
        if let Some(group) = self.find(hwnd) {
            group.scroll_by(-notches * WHEEL_STEP);
        }
    }

    pub fn fold(&mut self, gpu: &Gpu, hwnd: HWND) -> Result<()> {
        if let Some(group) = self.find(hwnd) {
            group.fold(gpu)?;
            self.save();
        }
        Ok(())
    }

    pub fn is_folded(&self, hwnd: HWND) -> bool {
        self.list
            .iter()
            .any(|group| group.hwnd() == hwnd && group.config.collapsed)
    }

    fn save(&mut self) {
        self.adopt();
        if self.unsaved {
            self.write();
        }
    }

    /// Pasa a lo guardado lo que ha cambiado en las ventanas.
    fn adopt(&mut self) {
        for group in &mut self.list {
            // Los propios se distinguen por su nombre: no puede repetirse.
            let renamed = group.config.name != group.name;
            let mut saved = self.saved.groups.iter();
            if renamed && saved.any(|other| other.name == group.config.name) {
                group.config.name.clone_from(&group.name);
                group.touch();
            }
            let mut known = self.saved.groups.iter_mut();
            if let Some(known) = known.find(|known| group.is_of(known))
                && *known != group.config
            {
                known.clone_from(&group.config);
                self.unsaved = true;
            }
            group.name.clone_from(&group.config.name);
        }
    }

    fn write(&mut self) {
        self.unsaved = false;
        if self.broken {
            return;
        }
        if let Err(error) = save_groups(&self.folder, &self.saved) {
            log(&format!("no se pudieron guardar los grupos: {error}"));
        }
    }
}

/// Si este clic es el segundo en el mismo sitio. El tercero vuelve a empezar.
fn is_double(last: &mut Option<(HWND, Spot, Instant)>, hwnd: HWND, spot: Spot) -> bool {
    // SAFETY: Solo lee un ajuste.
    let pause = Duration::from_millis(u64::from(unsafe { GetDoubleClickTime() }));
    let double = last.is_some_and(|(window, old, when)| {
        (window, old) == (hwnd, spot) && when.elapsed() <= pause
    });
    *last = (!double).then(|| (hwnd, spot, Instant::now()));
    double
}

/// Uno nuevo, en un hueco del primer monitor.
fn place(
    class: Option<Class>,
    name: &str,
    count: usize,
    taken: &[Rect],
    ground: &Ground,
) -> Config {
    let (dpi, corner) = ground
        .monitors
        .first()
        .map_or((96, Rect::default()), |monitor| (monitor.dpi, monitor.rect));
    let (width, height) = group::natural(count);
    let taken = [taken, ground.taken].concat();
    let (left, top) = free_place(
        (scale(width, dpi), scale(height, dpi)),
        &taken,
        ground.free,
        scale(SPACING, dpi),
    );
    let logical = |physical: i32| physical * 96 / dpi as i32;
    Config {
        class,
        name: name.to_owned(),
        monitor: 1,
        x: logical(left - corner.left),
        y: logical(top - corner.top),
        width,
        height,
        collapsed: false,
        items: Vec::new(),
    }
}

/// Si son el mismo grupo: el automático de su clase, o el propio de ese nombre.
fn is_same(one: &Config, other: &Config) -> bool {
    one.class == other.class && (one.class.is_some() || one.name == other.name)
}

fn held(key: VIRTUAL_KEY) -> bool {
    // SAFETY: Estado del teclado para este hilo.
    unsafe { GetKeyState(i32::from(key.0)) < 0 }
}
