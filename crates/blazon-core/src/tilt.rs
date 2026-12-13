//! Perspectiva de un panel girado sobre su eje vertical.

/// Un rectángulo visto de lado: su borde cercano conserva el alto y el lejano
/// se encoge. El ancho no cambia, así que cabe en el mismo sitio.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tilt {
    pub width: f32,
    pub height: f32,
    /// Cuánto más lejos queda el borde lejano: con 0 se ve de frente.
    pub depth: f32,
    /// El borde cercano es el derecho.
    pub right: bool,
}

impl Tilt {
    /// Matriz de 4×4 por filas, para vectores fila.
    pub fn matrix(self) -> [[f32; 4]; 4] {
        let Self { width, height, .. } = self;
        let slope = self.depth / width;
        // La distancia crece desde el borde cercano: 1 en él, 1 + depth en el
        // otro. Todo se divide por ella.
        let (x, slope, start) = if self.right {
            (1.0, -slope, 1.0 + self.depth)
        } else {
            (1.0 + self.depth, slope, 1.0)
        };
        [
            [x, height / 2.0 * slope, 0.0, slope],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, height / 2.0 * (start - 1.0), 0.0, start],
        ]
    }

    /// De un punto de lo que se ve al del panel sin girar.
    pub fn flatten(self, (x, y): (f32, f32)) -> (f32, f32) {
        let mirror = |x: f32| if self.right { self.width - x } else { x };
        let seen = mirror(x);
        let slope = self.depth / self.width;
        let flat = seen / (1.0 + self.depth - slope * seen);
        let distance = 1.0 + slope * flat;
        let middle = self.height / 2.0;
        (mirror(flat), middle + (y - middle) * distance)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(tilt: Tilt, (x, y): (f32, f32)) -> (f32, f32) {
        let m = tilt.matrix();
        let part = |column: usize| x * m[0][column] + y * m[1][column] + m[3][column];
        (part(0) / part(3), part(1) / part(3))
    }

    fn assert_near(a: (f32, f32), b: (f32, f32)) {
        assert!(
            (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01,
            "{a:?} {b:?}"
        );
    }

    #[test]
    fn what_is_seen_leads_back_to_the_panel() {
        for right in [false, true] {
            let tilt = Tilt {
                width: 320.0,
                height: 200.0,
                depth: 0.25,
                right,
            };
            for at in [(0.0, 0.0), (320.0, 200.0), (77.0, 150.0), (300.0, 10.0)] {
                assert_near(tilt.flatten(project(tilt, at)), at);
            }
        }
    }

    #[test]
    fn only_the_far_edge_shrinks() {
        let mut tilt = Tilt {
            width: 100.0,
            height: 100.0,
            depth: 0.25,
            right: false,
        };
        assert_near(project(tilt, (0.0, 0.0)), (0.0, 0.0));
        assert_near(project(tilt, (100.0, 0.0)), (100.0, 10.0));
        tilt.right = true;
        assert_near(project(tilt, (100.0, 0.0)), (100.0, 0.0));
        assert_near(project(tilt, (0.0, 100.0)), (0.0, 90.0));
    }
}
