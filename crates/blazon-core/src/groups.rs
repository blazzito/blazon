//! Grupos de iconos del escritorio: de qué clase es cada uno y dónde cae.

use std::collections::BTreeSet;

use crate::Rect;

/// Lo que reúne un grupo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Class {
    Apps,
    Games,
    Folders,
    Documents,
    /// Lo que no encaja en los demás, como la Papelera.
    Other,
}

/// Dónde instalan los juegos las tiendas, y cómo son sus accesos directos.
const GAMES: [&str; 12] = [
    "\\steamapps\\common\\",
    "\\epic games\\",
    "\\riot games\\",
    "\\gog games\\",
    "\\gog galaxy\\games\\",
    "\\xboxgames\\",
    "\\ea games\\",
    "\\ubisoft game launcher\\games\\",
    "steam://rungameid/",
    "com.epicgames.launcher://apps/",
    "uplay://launch/",
    "goggalaxy://opengameview/",
];
/// Están en esas carpetas, pero son la tienda.
const STORES: [&str; 2] = ["\\epic games\\launcher\\", "riotclientservices.exe"];
const PROGRAMS: [&str; 8] = ["exe", "bat", "cmd", "msi", "ps1", "com", "msc", "appref-ms"];

/// `target` es el destino de un acceso directo.
pub fn classify(path: &str, folder: bool, target: Option<&str>) -> Class {
    // Papelera, Este equipo y demás.
    if path.starts_with("::") {
        return Class::Other;
    }
    if folder {
        return Class::Folders;
    }
    let what = target.unwrap_or(path).to_lowercase();
    if GAMES.iter().any(|mark| what.contains(mark))
        && !STORES.iter().any(|store| what.contains(store))
    {
        return Class::Games;
    }
    let own = extension(path);
    if what.starts_with("shell:appsfolder\\") || PROGRAMS.contains(&extension(&what).as_str()) {
        return Class::Apps;
    }
    match (own.as_str(), target) {
        // Una página web.
        ("url", _) | ("", _) => Class::Other,
        ("lnk", None) => Class::Apps,
        ("lnk", Some(_)) if extension(&what).is_empty() => Class::Folders,
        _ => Class::Documents,
    }
}

fn extension(path: &str) -> String {
    let file = path.rsplit(['\\', '/']).next().unwrap_or(path);
    let extension = file.rsplit_once('.').map_or("", |(_, extension)| extension);
    extension.to_lowercase()
}

/// Qué entra en un grupo.
pub struct Rule<'a> {
    /// Sin ella, solo lo que se ponga a mano.
    pub class: Option<Class>,
    /// Lo que se ha puesto a mano, por su clave.
    pub items: &'a [String],
}

/// A qué grupo va cada elemento, dado por su clave y su clase: manda lo puesto
/// a mano, luego su clase y, si no hay grupo para ella, «Otros». `None` si
/// tampoco hay «Otros».
pub fn assign(items: &[(&str, Class)], rules: &[Rule]) -> Vec<Option<usize>> {
    let of = |class| rules.iter().position(|rule| rule.class == Some(class));
    items
        .iter()
        .map(|&(key, class)| {
            let chosen = |rule: &Rule| rule.items.iter().any(|item| item == key);
            rules
                .iter()
                .position(chosen)
                .or_else(|| of(class))
                .or_else(|| of(Class::Other))
        })
        .collect()
}

/// Casillas iguales, de izquierda a derecha y de arriba abajo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grid {
    pub columns: i32,
    pub cell: (i32, i32),
    /// Lo que sobra a lo ancho se reparte entre columnas.
    width: i32,
    count: i32,
}

impl Grid {
    pub fn new(width: i32, cell: (i32, i32), count: usize) -> Self {
        Self {
            columns: (width / cell.0.max(1)).max(1),
            cell,
            width,
            count: count as i32,
        }
    }

    pub const fn height(self) -> i32 {
        (self.count + self.columns - 1) / self.columns * self.cell.1
    }

    pub const fn area(self, index: usize) -> Rect {
        let (column, row) = (index as i32 % self.columns, index as i32 / self.columns);
        let left = self.width * column / self.columns;
        let spare = (self.width / self.columns - self.cell.0) / 2;
        Rect {
            left: left + spare,
            top: row * self.cell.1,
            right: left + spare + self.cell.0,
            bottom: (row + 1) * self.cell.1,
        }
    }

    pub fn at(self, x: i32, y: i32) -> Option<usize> {
        (0..self.count as usize).find(|&index| self.area(index).contains(x, y))
    }
}

/// Los iconos elegidos, como en el Explorador.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    chosen: BTreeSet<usize>,
    /// Desde dónde cuenta Mayús.
    from: usize,
}

impl Selection {
    pub fn click(&mut self, index: usize, ctrl: bool, shift: bool) {
        if shift {
            if !ctrl {
                self.chosen.clear();
            }
            self.chosen
                .extend(index.min(self.from)..=index.max(self.from));
            return;
        }
        if !ctrl {
            self.chosen.clear();
        }
        if !self.chosen.insert(index) {
            self.chosen.remove(&index);
        }
        self.from = index;
    }

    pub fn clear(&mut self) -> bool {
        let any = !self.chosen.is_empty();
        self.chosen.clear();
        any
    }

    pub fn has(&self, index: usize) -> bool {
        self.chosen.contains(&index)
    }

    pub fn iter(&self) -> impl Iterator<Item = usize> {
        self.chosen.iter().copied()
    }
}

/// La esquina del primer hueco de `area` donde cabe `size` sin pisar `taken`,
/// por columnas. Si no hay, la de `area`.
pub fn free_place(size: (i32, i32), taken: &[Rect], area: Rect, gap: i32) -> (i32, i32) {
    let mut lefts = vec![area.left + gap];
    lefts.extend(taken.iter().map(|rect| rect.right + gap));
    let mut tops = vec![area.top + gap];
    tops.extend(taken.iter().map(|rect| rect.bottom + gap));
    lefts.sort_unstable();
    tops.sort_unstable();
    for &left in &lefts {
        for &top in &tops {
            let place = Rect {
                left,
                top,
                right: left + size.0,
                bottom: top + size.1,
            };
            if area.covers(place) && !taken.iter().any(|rect| rect.intersects(place)) {
                return (left, top);
            }
        }
    }
    (area.left + gap, area.top + gap)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_has_its_class() {
        let class = |path: &str, target| classify(path, false, target);
        assert_eq!(class("::{645FF040}", None), Class::Other);
        assert_eq!(classify(r"C:\D\Fotos", true, None), Class::Folders);
        assert_eq!(class(r"C:\D\a.lnk", Some(r"C:\P\a.EXE")), Class::Apps);
        assert_eq!(
            class(r"C:\D\a.lnk", Some(r"shell:AppsFolder\X_1!App")),
            Class::Apps
        );
        assert_eq!(class(r"C:\D\a.lnk", None), Class::Apps);
        assert_eq!(class(r"C:\D\a.lnk", Some(r"D:\Trabajo")), Class::Folders);
        assert_eq!(class(r"C:\D\a.lnk", Some(r"D:\b.docx")), Class::Documents);
        assert_eq!(
            class(
                r"C:\D\a.lnk",
                Some(r"D:\SteamLibrary\steamapps\common\A\a.exe")
            ),
            Class::Games
        );
        assert_eq!(
            class(r"C:\D\a.url", Some("steam://rungameid/10")),
            Class::Games
        );
        assert_eq!(
            class(r"C:\D\a.lnk", Some(r"C:\Epic Games\Launcher\x.exe")),
            Class::Apps
        );
        assert_eq!(class(r"C:\D\a.url", Some("https://a.b")), Class::Other);
        assert_eq!(class(r"C:\D.x\informe.pdf", None), Class::Documents);
        assert_eq!(class(r"C:\D.x\sin", None), Class::Other);
    }

    #[test]
    fn what_is_chosen_by_hand_wins() {
        let hand = ["user:a.lnk".to_owned(), "user:gone".to_owned()];
        let rule = |class, items| Rule { class, items };
        let items = [
            ("user:a.lnk", Class::Apps),
            ("user:b.lnk", Class::Apps),
            ("user:c", Class::Folders),
        ];
        let rules = [
            rule(Some(Class::Apps), &[]),
            rule(None, &hand),
            rule(Some(Class::Other), &[]),
        ];
        assert_eq!(assign(&items, &rules), [Some(1), Some(0), Some(2)]);
        assert_eq!(assign(&items, &rules[..2]), [Some(1), Some(0), None]);
        assert_eq!(assign(&items, &[]), [None; 3]);
    }

    #[test]
    fn the_grid_finds_what_it_places() {
        let grid = Grid::new(330, (100, 80), 7);
        assert_eq!((grid.columns, grid.height()), (3, 240));
        for index in 0..7 {
            let area = grid.area(index);
            assert_eq!(grid.at(area.left, area.top), Some(index));
            assert!(area.right <= 330);
        }
        assert_eq!(grid.at(250, 200), None);
        assert_eq!(Grid::new(10, (100, 80), 2).columns, 1);
        assert_eq!(Grid::new(300, (100, 80), 0).height(), 0);
    }

    #[test]
    fn selection_follows_the_keys() {
        let mut selection = Selection::default();
        let list = |selection: &Selection| selection.iter().collect::<Vec<_>>();
        selection.click(2, false, false);
        selection.click(4, false, true);
        assert_eq!(list(&selection), [2, 3, 4]);
        selection.click(3, true, false);
        assert_eq!(list(&selection), [2, 4]);
        selection.click(1, false, true);
        assert_eq!(list(&selection), [1, 2, 3]);
        selection.click(0, false, false);
        assert_eq!(list(&selection), [0]);
        assert!(selection.clear() && !selection.clear());
    }

    #[test]
    fn new_groups_do_not_step_on_others() {
        let area = Rect {
            left: 0,
            top: 40,
            right: 1000,
            bottom: 500,
        };
        let mut taken = Vec::new();
        for _ in 0..4 {
            let (left, top) = free_place((300, 200), &taken, area, 10);
            let place = Rect {
                left,
                top,
                right: left + 300,
                bottom: top + 200,
            };
            assert!(!taken.iter().any(|other: &Rect| other.intersects(place)));
            taken.push(place);
        }
        assert_eq!((taken[1].left, taken[1].top), (10, 260));
        assert_eq!((taken[2].left, taken[2].top), (320, 50));
        assert_eq!(free_place((5000, 10), &[], area, 10), (10, 50));
    }
}
