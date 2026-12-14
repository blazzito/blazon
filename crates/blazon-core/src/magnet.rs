//! Pegar un rectángulo al borde de los que tiene cerca, sin cambiar su tamaño.

use crate::{Rect, is_covered_by};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Contact {
    /// Dónde queda.
    pub place: Rect,
    /// El tramo en el que se tocan: sin ancho o sin alto.
    pub line: Rect,
}

/// `others`, de delante a atrás. Solo cuentan los bordes a la vista que estén a
/// `reach` como mucho. Si además casi coinciden por arriba, por abajo o por un
/// lado, se alinean.
pub fn stick(moving: Rect, others: &[Rect], reach: i32) -> Option<Contact> {
    let across = nearest(moving, others, reach);
    // Lo mismo de arriba abajo, con los ejes cambiados.
    let turned: Vec<Rect> = others.iter().copied().map(turn).collect();
    let down = nearest(turn(moving), &turned, reach);
    let (by, line) = match (across, down) {
        (Some((x, _, line)), Some((y, _, _))) => ((x, y), line),
        (Some((x, align, line)), None) => ((x, align), line),
        (None, Some((y, align, line))) => ((align, y), turn(line)),
        (None, None) => return None,
    };
    let place = Rect {
        left: moving.left + by.0,
        top: moving.top + by.1,
        right: moving.right + by.0,
        bottom: moving.bottom + by.1,
    };
    Some(Contact { place, line })
}

/// Cuánto hay que moverlo de lado para tocar a otro, cuánto hacia arriba o
/// abajo para alinearse con él y dónde se tocan.
fn nearest(moving: Rect, others: &[Rect], reach: i32) -> Option<(i32, i32, Rect)> {
    let mut best: Option<(i32, i32, Rect)> = None;
    for (index, other) in others.iter().enumerate() {
        let (top, bottom) = (moving.top.max(other.top), moving.bottom.min(other.bottom));
        if top >= bottom {
            continue;
        }
        for (edge, own) in [(other.left, moving.right), (other.right, moving.left)] {
            let by = edge - own;
            let closer = best.is_none_or(|(old, ..)| by.abs() < old.abs());
            // Un píxel por dentro del otro: ahí se sabe si lo tapa alguien.
            let inside = edge - i32::from(edge == other.right);
            let seen = Rect {
                left: inside,
                top,
                right: inside + 1,
                bottom,
            };
            if by.abs() > reach || !closer || is_covered_by(seen, &others[..index]) {
                continue;
            }
            let aligned = [other.top - moving.top, other.bottom - moving.bottom];
            let align = aligned
                .into_iter()
                .filter(|by| by.abs() <= reach)
                .min_by_key(|by| by.abs());
            let line = Rect {
                left: edge,
                top,
                right: edge,
                bottom,
            };
            best = Some((by, align.unwrap_or(0), line));
        }
    }
    best
}

const fn turn(area: Rect) -> Rect {
    Rect {
        left: area.top,
        top: area.left,
        right: area.bottom,
        bottom: area.right,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn rect(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        Rect {
            left,
            top,
            right,
            bottom,
        }
    }

    const FIXED: Rect = rect(100, 100, 500, 400);

    #[test]
    fn sticks_side_by_side_and_lines_up() {
        let found = stick(rect(510, 106, 800, 600), &[FIXED], 16).unwrap();
        assert_eq!(found.place, rect(500, 100, 790, 594));
        assert_eq!((found.line.left, found.line.right), (500, 500));
        // También si se ha pasado un poco, y sin alinear lo que está lejos.
        let found = stick(rect(-50, 200, 110, 300), &[FIXED], 16).unwrap();
        assert_eq!(found.place, rect(-60, 200, 100, 300));
    }

    #[test]
    fn sticks_below() {
        let found = stick(rect(95, 409, 300, 700), &[FIXED], 16).unwrap();
        assert_eq!(found.place, rect(100, 400, 305, 691));
        assert_eq!(found.line, rect(100, 400, 300, 400));
    }

    #[test]
    fn far_away_nothing_happens() {
        assert_eq!(stick(rect(530, 100, 800, 400), &[FIXED], 16), None);
        // Cerca, pero en diagonal: no se tocarían.
        assert_eq!(stick(rect(505, 405, 800, 700), &[FIXED], 16), None);
        assert_eq!(stick(rect(200, 200, 300, 300), &[FIXED], 16), None);
    }

    #[test]
    fn hidden_edges_do_not_count() {
        let above = rect(0, 0, 2000, 1000);
        let moving = rect(510, 100, 800, 400);
        assert_eq!(stick(moving, &[above, FIXED], 16), None);
        assert!(stick(moving, &[FIXED, above], 16).is_some());
    }

    #[test]
    fn in_a_corner_it_touches_both() {
        let below = rect(490, 410, 900, 800);
        let found = stick(rect(508, 150, 700, 402), &[FIXED, below], 16).unwrap();
        assert_eq!(found.place, rect(500, 158, 692, 410));
    }
}
