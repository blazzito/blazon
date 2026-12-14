//! Ventanas acopladas: un rectángulo repartido entre ellas, sin huecos.
//!
//! Las divisiones se guardan por su posición y no por su proporción: al mover
//! una, las demás se quedan en su sitio.

use crate::{Edge, Rect};

/// Una ventana y lo menos que puede medir, de ancho y de alto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tile {
    pub id: isize,
    pub least: (i32, i32),
}

impl Tile {
    const fn least(self, beside: bool) -> i32 {
        if beside { self.least.0 } else { self.least.1 }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Node {
    One(Tile),
    Split {
        /// Una al lado de la otra; si no, una sobre la otra.
        beside: bool,
        at: i32,
        parts: Box<[Node; 2]>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tiles {
    area: Rect,
    root: Node,
}

/// Lo que le tocaría a `new` en ese lado de `area`, que ocupa `old`. `None` si
/// no caben las dos.
pub fn half(area: Rect, old: Tile, new: Tile, edge: Edge) -> Option<Rect> {
    let (at, beside) = cut(area, old, new, edge)?;
    let [first, second] = halves(area, beside, at);
    Some(if is_near(edge) { first } else { second })
}

/// Por dónde se divide.
fn cut(area: Rect, old: Tile, new: Tile, edge: Edge) -> Option<(i32, bool)> {
    let beside = edge.is_vertical();
    let (start, end) = ends(area, beside);
    let (first, second) = if is_near(edge) {
        (new, old)
    } else {
        (old, new)
    };
    let (low, high) = (start + first.least(beside), end - second.least(beside));
    (low <= high).then(|| (((start + end) / 2).clamp(low, high), beside))
}

impl Tiles {
    /// Una sola, que ocupa todo.
    pub const fn new(area: Rect, tile: Tile) -> Self {
        Self {
            area,
            root: Node::One(tile),
        }
    }

    /// Cada ventana y su sitio.
    pub fn places(&self) -> Vec<(isize, Rect)> {
        let mut places = Vec::new();
        self.root.collect(self.area, &mut places);
        places
    }

    pub fn place(&self, id: isize) -> Option<Rect> {
        let mut places = self.places().into_iter();
        places.find(|(other, _)| *other == id).map(|(_, area)| area)
    }

    /// Pone `new` a un lado de `target`, en el sitio de esta. Devuelve si cabe.
    pub fn dock(&mut self, target: isize, new: Tile, edge: Edge) -> bool {
        self.root.dock(self.area, target, new, edge)
    }

    /// La quita, y lo que había al otro lado de su división ocupa el hueco. No
    /// hace nada si es la única.
    pub fn remove(&mut self, id: isize) {
        if let Some(root) = self.root.without(self.area, id) {
            self.root = root;
        }
    }

    /// Lleva un borde de esa ventana hasta `to`, sin pasar de lo que pueden
    /// encoger las demás. Si da al exterior, cambia todo el conjunto.
    pub fn pull(&mut self, id: isize, edge: Edge, to: i32) {
        if self.root.pull(self.area, id, edge, to) != Some(false) {
            return;
        }
        let beside = edge.is_vertical();
        let (start, end) = ends(self.area, beside);
        let side = match edge {
            Edge::Left => &mut self.area.left,
            Edge::Top => &mut self.area.top,
            Edge::Right => &mut self.area.right,
            Edge::Bottom => &mut self.area.bottom,
        };
        *side = if is_near(edge) {
            to.min(self.root.latest_start(end, beside))
        } else {
            to.max(self.root.earliest_end(start, beside))
        };
    }
}

impl Node {
    fn collect(&self, area: Rect, places: &mut Vec<(isize, Rect)>) {
        match self {
            Self::One(tile) => places.push((tile.id, area)),
            Self::Split { beside, at, parts } => {
                for (part, area) in parts.iter().zip(halves(area, *beside, *at)) {
                    part.collect(area, places);
                }
            }
        }
    }

    fn dock(&mut self, area: Rect, target: isize, new: Tile, edge: Edge) -> bool {
        match self {
            Self::One(old) if old.id == target => {
                let Some((at, beside)) = cut(area, *old, new, edge) else {
                    return false;
                };
                let (old, new) = (Self::One(*old), Self::One(new));
                let parts = if is_near(edge) {
                    [new, old]
                } else {
                    [old, new]
                };
                *self = Self::Split {
                    beside,
                    at,
                    parts: parts.into(),
                };
                true
            }
            Self::One(_) => false,
            Self::Split { beside, at, parts } => {
                let areas = halves(area, *beside, *at);
                let mut both = parts.iter_mut().zip(areas);
                both.any(|(part, area)| part.dock(area, target, new, edge))
            }
        }
    }

    /// Lo que queda al quitar `id`, repartido en `area`.
    fn without(&self, area: Rect, id: isize) -> Option<Self> {
        match self {
            Self::One(tile) => (tile.id != id).then(|| self.clone()),
            Self::Split { beside, at, parts } => {
                let areas = halves(area, *beside, *at);
                let first = parts[0].without(areas[0], id);
                let second = parts[1].without(areas[1], id);
                match (first, second) {
                    (Some(first), Some(second)) => Some(Self::Split {
                        beside: *beside,
                        at: *at,
                        parts: [first, second].into(),
                    }),
                    (Some(mut rest), None) => {
                        rest.stretch(areas[0], area);
                        Some(rest)
                    }
                    (None, Some(mut rest)) => {
                        rest.stretch(areas[1], area);
                        Some(rest)
                    }
                    (None, None) => None,
                }
            }
        }
    }

    /// Pasa de ocupar `from` a ocupar `to`, con las mismas proporciones.
    fn stretch(&mut self, from: Rect, to: Rect) {
        let Self::Split { beside, at, parts } = self else {
            return;
        };
        let old = halves(from, *beside, *at);
        let ((start, end), (new_start, new_end)) = (ends(from, *beside), ends(to, *beside));
        *at = new_start + (*at - start) * (new_end - new_start) / (end - start).max(1);
        let new = halves(to, *beside, *at);
        for (part, (old, new)) in parts.iter_mut().zip(old.into_iter().zip(new)) {
            part.stretch(old, new);
        }
    }

    /// `None` si la ventana no está aquí; si está, si el borde era de una
    /// división de aquí dentro.
    fn pull(&mut self, area: Rect, id: isize, edge: Edge, to: i32) -> Option<bool> {
        let Self::Split { beside, at, parts } = self else {
            return matches!(self, Self::One(tile) if tile.id == id).then_some(false);
        };
        let areas = halves(area, *beside, *at);
        for index in 0..2 {
            match parts[index].pull(areas[index], id, edge, to) {
                None => {}
                Some(true) => return Some(true),
                Some(false) => {
                    let facing = is_near(edge) == (index == 1);
                    if *beside != edge.is_vertical() || !facing {
                        return Some(false);
                    }
                    let (start, end) = ends(area, *beside);
                    let low = parts[0].earliest_end(start, *beside);
                    let high = parts[1].latest_start(end, *beside);
                    *at = to.min(high).max(low);
                    return Some(true);
                }
            }
        }
        None
    }

    /// Dónde puede acabar como pronto, si empieza en `start` y sus divisiones
    /// no se mueven.
    fn earliest_end(&self, start: i32, along: bool) -> i32 {
        match self {
            Self::One(tile) => start + tile.least(along),
            Self::Split { beside, at, parts } if *beside == along => {
                parts[1].earliest_end(*at, along)
            }
            Self::Split { parts, .. } => {
                let [first, second] = &**parts;
                let ends = [first, second].map(|part| part.earliest_end(start, along));
                ends[0].max(ends[1])
            }
        }
    }

    /// Dónde puede empezar como tarde, si acaba en `end`.
    fn latest_start(&self, end: i32, along: bool) -> i32 {
        match self {
            Self::One(tile) => end - tile.least(along),
            Self::Split { beside, at, parts } if *beside == along => {
                parts[0].latest_start(*at, along)
            }
            Self::Split { parts, .. } => {
                let [first, second] = &**parts;
                let starts = [first, second].map(|part| part.latest_start(end, along));
                starts[0].min(starts[1])
            }
        }
    }
}

/// A la izquierda o arriba.
const fn is_near(edge: Edge) -> bool {
    matches!(edge, Edge::Left | Edge::Top)
}

const fn ends(area: Rect, beside: bool) -> (i32, i32) {
    if beside {
        (area.left, area.right)
    } else {
        (area.top, area.bottom)
    }
}

const fn halves(area: Rect, beside: bool, at: i32) -> [Rect; 2] {
    if beside {
        [Rect { right: at, ..area }, Rect { left: at, ..area }]
    } else {
        [Rect { bottom: at, ..area }, Rect { top: at, ..area }]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = rect(0, 0, 1000, 600);

    const fn rect(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        Rect {
            left,
            top,
            right,
            bottom,
        }
    }

    const fn tile(id: isize) -> Tile {
        Tile {
            id,
            least: (100, 50),
        }
    }

    /// 1 a la izquierda; 2 arriba y 3 abajo, a la derecha.
    fn three() -> Tiles {
        let mut tiles = Tiles::new(AREA, tile(1));
        assert!(tiles.dock(1, tile(2), Edge::Right));
        assert!(tiles.dock(2, tile(3), Edge::Bottom));
        tiles
    }

    #[test]
    fn share_the_space_of_the_one_below() {
        let tiles = three();
        assert_eq!(
            tiles.places(),
            [
                (1, rect(0, 0, 500, 600)),
                (2, rect(500, 0, 1000, 300)),
                (3, rect(500, 300, 1000, 600)),
            ]
        );
        let preview = half(AREA, tile(1), tile(2), Edge::Top);
        assert_eq!(preview, Some(rect(0, 0, 1000, 300)));
    }

    #[test]
    fn a_big_one_gets_what_it_needs() {
        let big = Tile {
            id: 2,
            least: (700, 50),
        };
        let place = half(AREA, tile(1), big, Edge::Left);
        assert_eq!(place, Some(rect(0, 0, 700, 600)));
        let huge = Tile {
            least: (950, 50),
            ..big
        };
        assert_eq!(half(AREA, tile(1), huge, Edge::Left), None);
        assert!(!Tiles::new(AREA, tile(1)).dock(1, huge, Edge::Left));
    }

    #[test]
    fn the_rest_take_the_space_of_the_one_that_leaves() {
        let mut tiles = three();
        tiles.remove(3);
        assert_eq!(tiles.place(2), Some(rect(500, 0, 1000, 600)));
        let mut tiles = three();
        tiles.remove(1);
        assert_eq!(
            tiles.places(),
            [(2, rect(0, 0, 1000, 300)), (3, rect(0, 300, 1000, 600))]
        );
        tiles.remove(2);
        tiles.remove(3);
        assert_eq!(tiles.places(), [(3, AREA)]);
    }

    #[test]
    fn the_shared_edge_moves_both() {
        let mut tiles = three();
        // Desde cualquiera de las de la derecha se mueve la división común.
        tiles.pull(3, Edge::Left, 300);
        assert_eq!(tiles.place(1), Some(rect(0, 0, 300, 600)));
        assert_eq!(tiles.place(2), Some(rect(300, 0, 1000, 300)));
        tiles.pull(1, Edge::Right, 5000);
        assert_eq!(tiles.place(1), Some(rect(0, 0, 900, 600)));
        tiles.pull(2, Edge::Bottom, 10);
        assert_eq!(tiles.place(3), Some(rect(900, 50, 1000, 600)));
    }

    #[test]
    fn an_outer_edge_moves_the_whole_but_not_its_divisions() {
        let mut tiles = three();
        tiles.pull(2, Edge::Right, 1200);
        assert_eq!(tiles.place(1), Some(rect(0, 0, 500, 600)));
        assert_eq!(tiles.place(3), Some(rect(500, 300, 1200, 600)));
        tiles.pull(2, Edge::Right, 0);
        assert_eq!(tiles.place(3), Some(rect(500, 300, 600, 600)));
        tiles.pull(1, Edge::Top, 400);
        assert_eq!(tiles.place(2), Some(rect(500, 250, 600, 300)));
    }
}
