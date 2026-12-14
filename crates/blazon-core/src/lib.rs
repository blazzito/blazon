//! Lógica de Blazon que no depende de Windows.

pub mod calc;
pub mod calendar;
pub mod color;
pub mod groups;
pub mod input;
pub mod layout;
pub mod magnet;
pub mod search;
pub mod tiles;
pub mod tilt;

/// Rectángulo en píxeles físicos, con origen en el monitor principal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub const fn width(self) -> i32 {
        self.right - self.left
    }

    pub const fn height(self) -> i32 {
        self.bottom - self.top
    }

    pub const fn contains(self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    /// Del mismo tamaño y en el centro de `area`, sin salirse de ella.
    pub fn centered_in(self, area: Self) -> Self {
        let (width, height) = (
            self.width().min(area.width()),
            self.height().min(area.height()),
        );
        let left = area.left + (area.width() - width) / 2;
        let top = area.top + (area.height() - height) / 2;
        Self {
            left,
            top,
            right: left + width,
            bottom: top + height,
        }
    }

    /// Lo mismo, medido desde su propia esquina.
    pub const fn at_origin(self) -> Self {
        Self {
            left: 0,
            top: 0,
            right: self.width(),
            bottom: self.height(),
        }
    }

    /// Algo de ese tamaño en su centro, encogido si no cabe y sin deformarlo.
    pub fn fitted(self, width: i32, height: i32) -> Self {
        let (width, height) = (width.max(1), height.max(1));
        let ratio = (self.width() as f32 / width as f32)
            .min(self.height() as f32 / height as f32)
            .min(1.0);
        let side = |length: i32| ((length as f32 * ratio).round() as i32).max(1);
        Self {
            left: 0,
            top: 0,
            right: side(width),
            bottom: side(height),
        }
        .centered_in(self)
    }

    /// Si a `old` solo se le ha arrastrado un borde o una esquina: los
    /// contrarios siguen en su sitio.
    pub const fn is_resized_from(self, old: Self) -> bool {
        let across = self.left == old.left || self.right == old.right;
        let down = self.top == old.top || self.bottom == old.bottom;
        let same = self.width() == old.width() && self.height() == old.height();
        across && down && !same
    }

    /// Si este rectángulo tapa por completo a `other`.
    pub const fn covers(self, other: Self) -> bool {
        self.left <= other.left
            && self.top <= other.top
            && self.right >= other.right
            && self.bottom >= other.bottom
    }

    /// Si comparten algún punto.
    pub const fn intersects(self, other: Self) -> bool {
        self.left < other.right
            && other.left < self.right
            && self.top < other.bottom
            && other.top < self.bottom
    }

    pub fn intersection(self, other: Self) -> Self {
        Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        }
    }

    pub const fn inset_vertical(self, by: i32) -> Self {
        Self {
            top: self.top + by,
            bottom: self.bottom - by,
            ..self
        }
    }

    pub const fn inset(self, by: i32) -> Self {
        Self {
            left: self.left + by,
            top: self.top + by,
            right: self.right - by,
            bottom: self.bottom - by,
        }
    }
}

/// Si una ventana ocupa la pantalla entera. `work` es lo que queda libre en
/// ella, y `maximized`, si lo está y conserva su barra de título.
pub const fn is_fullscreen(window: Rect, screen: Rect, work: Rect, maximized: bool) -> bool {
    // Algunos juegos piden el tamaño de la pantalla para una ventana con marco:
    // Windows la recorta y se queda a unos píxeles del borde de abajo.
    const SLACK: i32 = 16;
    if maximized {
        // Si nadie reserva espacio, todas las maximizadas la cubren. Si se
        // reserva, solo lo hace quien no lo respeta.
        let reserved = !work.covers(screen);
        return reserved && window.covers(screen);
    }
    let window = Rect {
        bottom: window.bottom + SLACK,
        ..window
    };
    window.covers(screen)
}

/// Cuánto hay que bajar una ventana para que su título, que es por donde se
/// coge, no quede debajo de la barra de arriba. `free` es lo que dejan las
/// barras en su monitor.
pub const fn hidden_title(window: Rect, free: Rect) -> Option<i32> {
    let here = window.left < free.right && free.left < window.right && window.bottom > free.top;
    if here && window.top < free.top {
        Some(free.top - window.top)
    } else {
        None
    }
}

/// Dónde queda en `free` una ventana que se maximizó en toda la pantalla: lo
/// que sobresalía por cada lado sigue sobresaliendo.
pub fn refitted(window: Rect, screen: Rect, free: Rect) -> Rect {
    Rect {
        left: free.left - (screen.left - window.left).max(0),
        top: free.top - (screen.top - window.top).max(0),
        right: free.right + (window.right - screen.right).max(0),
        bottom: free.bottom + (window.bottom - screen.bottom).max(0),
    }
}

/// Si entre todos tapan `area` por completo.
pub fn is_covered_by(area: Rect, covers: &[Rect]) -> bool {
    let Some((first, rest)) = covers.split_first() else {
        return false;
    };
    if !first.intersects(area) {
        return is_covered_by(area, rest);
    }
    // Lo que sobresale del primero, en cuatro franjas, deben taparlo los demás.
    let (top, bottom) = (area.top.max(first.top), area.bottom.min(first.bottom));
    let above = Rect {
        bottom: top,
        ..area
    };
    let below = Rect {
        top: bottom,
        ..area
    };
    let middle = Rect {
        top,
        bottom,
        ..area
    };
    let left = Rect {
        right: first.left,
        ..middle
    };
    let right = Rect {
        left: first.right,
        ..middle
    };
    [above, below, left, right]
        .into_iter()
        .filter(|part| part.width() > 0 && part.height() > 0)
        .all(|part| is_covered_by(part, rest))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Left,
    Top,
    Right,
    Bottom,
}

impl Edge {
    pub const fn is_vertical(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }

    /// El lado de `monitor` que da al exterior del conjunto: el derecho si solo
    /// tiene vecinos a la izquierda, y si no, el izquierdo.
    pub fn outer(monitor: Rect, all: &[Rect]) -> Self {
        let beside = |other: &&Rect| other.top < monitor.bottom && other.bottom > monitor.top;
        let mut neighbors = all.iter().filter(beside);
        let on_left = neighbors.clone().any(|other| other.right <= monitor.left);
        let on_right = neighbors.any(|other| other.left >= monitor.right);
        if on_left && !on_right {
            Self::Right
        } else {
            Self::Left
        }
    }

    pub const fn opposite(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Top => Self::Bottom,
            Self::Right => Self::Left,
            Self::Bottom => Self::Top,
        }
    }

    /// Franja de `thickness` píxeles pegada a este borde, dentro de `area`.
    pub const fn strip(self, area: Rect, thickness: i32) -> Rect {
        let mut strip = area;
        match self {
            Self::Left => strip.right = area.left + thickness,
            Self::Top => strip.bottom = area.top + thickness,
            Self::Right => strip.left = area.right - thickness,
            Self::Bottom => strip.top = area.bottom - thickness,
        }
        strip
    }
}

/// Convierte píxeles lógicos a físicos.
pub fn scale(logical: i32, dpi: u32) -> i32 {
    (f64::from(logical) * f64::from(dpi) / 96.0).round() as i32
}

/// Milisegundos que faltan para que cambie el minuto. El margen evita
/// despertar justo antes del cambio y tener que hacerlo dos veces.
pub fn until_next_minute(second: u16, millisecond: u16) -> u32 {
    const MARGIN: u32 = 20;
    let elapsed = u32::from(second) * 1000 + u32::from(millisecond);
    60_000u32.saturating_sub(elapsed) + MARGIN
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND_MONITOR: Rect = Rect {
        left: 3440,
        top: 0,
        right: 6880,
        bottom: 1440,
    };

    #[test]
    fn centers_without_leaving_the_area() {
        let window = Rect {
            left: -50,
            top: 900,
            right: 950,
            bottom: 1500,
        };
        let centered = window.centered_in(SECOND_MONITOR);
        assert_eq!((centered.left, centered.top), (4660, 420));
        assert_eq!((centered.width(), centered.height()), (1000, 600));
        let huge = Rect {
            right: 9000,
            bottom: 5000,
            ..window
        };
        assert_eq!(huge.centered_in(SECOND_MONITOR), SECOND_MONITOR);
    }

    #[test]
    fn tells_a_resize_from_a_move() {
        let rect = |left, top, right, bottom| Rect {
            left,
            top,
            right,
            bottom,
        };
        let old = rect(100, 100, 500, 400);
        assert!(rect(100, 20, 500, 400).is_resized_from(old));
        assert!(rect(60, 20, 500, 400).is_resized_from(old));
        // Movida, también si al cogerla recupera otro tamaño.
        assert!(!rect(100, 20, 500, 320).is_resized_from(old));
        assert!(!rect(30, 10, 330, 210).is_resized_from(old));
        assert!(!old.is_resized_from(old));
    }

    #[test]
    fn previews_keep_their_shape() {
        let area = Rect {
            left: 10,
            top: 10,
            right: 210,
            bottom: 110,
        };
        let wide = area.fitted(3440, 1440);
        assert_eq!((wide.width(), wide.height()), (200, 84));
        assert_eq!((wide.left, wide.top), (10, 18));
        let tall = area.fitted(500, 1000);
        assert_eq!((tall.width(), tall.height()), (50, 100));
        // Lo pequeño no se agranda.
        let small = area.fitted(48, 48);
        assert_eq!((small.width(), small.height()), (48, 48));
    }

    #[test]
    fn finds_titles_under_the_bar() {
        let rect = |left, top, right, bottom| Rect {
            left,
            top,
            right,
            bottom,
        };
        let free = rect(0, 32, 3440, 1440);
        assert_eq!(hidden_title(rect(0, 0, 1166, 760), free), Some(32));
        assert_eq!(hidden_title(rect(0, 20, 1166, 760), free), Some(12));
        assert_eq!(hidden_title(rect(0, 32, 1166, 760), free), None);
        // En otro monitor, o entera por encima.
        assert_eq!(hidden_title(rect(3440, 0, 4000, 700), free), None);
        assert_eq!(hidden_title(rect(0, -700, 900, -20), free), None);
    }

    #[test]
    fn tells_fullscreen_windows() {
        let rect = |left, top, right, bottom| Rect {
            left,
            top,
            right,
            bottom,
        };
        let screen = rect(0, 0, 3440, 1440);
        let work = rect(0, 32, 3440, 1440);
        assert!(is_fullscreen(screen, screen, work, false));
        // Minecraft, con una ventana normal de 3440x1440 que Windows recorta.
        let game = rect(-8, -22, 3448, 1438);
        assert!(is_fullscreen(game, screen, work, false));
        // Maximizada y respetando la barra.
        let maximized = rect(-8, 24, 3448, 1448);
        assert!(!is_fullscreen(maximized, screen, work, true));
        // Maximizada por debajo de la barra, o sin barra que respetar.
        let rude = rect(-8, -8, 3448, 1448);
        assert!(is_fullscreen(rude, screen, work, true));
        assert!(!is_fullscreen(rude, screen, screen, true));
        // Grande, pero no entera.
        assert!(!is_fullscreen(rect(0, 32, 3440, 1440), screen, work, false));
        assert!(!is_fullscreen(rect(0, 0, 3440, 1400), screen, work, false));

        // Maximizada cuando no había sitio reservado.
        let fitted = refitted(rect(-8, -8, 3448, 1448), screen, work);
        assert_eq!(fitted, rect(-8, 24, 3448, 1448));
        assert!(!is_fullscreen(fitted, screen, work, true));
    }

    #[test]
    fn several_windows_can_cover_together() {
        let rect = |left, top, right, bottom| Rect {
            left,
            top,
            right,
            bottom,
        };
        let area = rect(10, 10, 110, 110);
        let halves = [rect(0, 0, 60, 200), rect(60, 5, 120, 110)];
        assert!(is_covered_by(area, &halves));
        assert!(!is_covered_by(area, &halves[..1]));
        assert!(!is_covered_by(area, &[]));
        let hole = [rect(0, 0, 60, 200), rect(60, 11, 120, 110)];
        assert!(!is_covered_by(area, &hole));
        let island = [rect(50, 50, 60, 60)];
        assert!(!is_covered_by(area, &island));
    }

    #[test]
    fn strips_hug_their_edge() {
        let top = Edge::Top.strip(SECOND_MONITOR, 40);
        assert_eq!((top.left, top.top), (3440, 0));
        assert_eq!((top.width(), top.height()), (3440, 40));
        let bottom = Edge::Bottom.strip(SECOND_MONITOR, 40);
        assert_eq!((bottom.top, bottom.bottom), (1400, 1440));
        let left = Edge::Left.strip(SECOND_MONITOR, 40);
        assert_eq!((left.left, left.right), (3440, 3480));
        let right = Edge::Right.strip(SECOND_MONITOR, 40);
        assert_eq!((right.left, right.right), (6840, 6880));
    }

    #[test]
    fn outer_edges_avoid_the_seam() {
        let at = |left, top| Rect {
            left,
            top,
            right: left + 100,
            bottom: top + 100,
        };
        let row = [at(0, 0), at(100, 20), at(-100, 0)];
        assert_eq!(Edge::outer(row[0], &row[..2]), Edge::Left);
        assert_eq!(Edge::outer(row[1], &row[..2]), Edge::Right);
        assert_eq!(Edge::outer(row[2], &row), Edge::Left);
        // Sin vecinos a los lados no hay unión que evitar.
        let column = [at(0, 0), at(0, 100)];
        assert_eq!(Edge::outer(column[1], &column), Edge::Left);
        assert_eq!(Edge::outer(column[0], &column[..1]), Edge::Left);
    }

    #[test]
    fn scales_with_dpi() {
        assert_eq!(scale(40, 96), 40);
        assert_eq!(scale(40, 144), 60);
    }

    #[test]
    fn wakes_just_after_the_minute() {
        assert_eq!(until_next_minute(0, 0), 60_020);
        assert_eq!(until_next_minute(59, 999), 21);
    }
}
