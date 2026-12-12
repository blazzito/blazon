//! Lo que muestran las barras en cada momento.

use blazon_core::color::Palette;
use blazon_win::{desktops::Desktops, network::Network, tasks::Window, volume::Level};
use windows::Win32::{Foundation::HWND, Graphics::Gdi::HMONITOR};

pub struct State {
    pub palette: Palette,
    pub time: String,
    pub date: String,
    pub desktops: Desktops,
    pub network: Network,
    pub volume: Option<Level>,
    pub windows: Vec<Window>,
    pub pins: Vec<String>,
    /// Aplicaciones abiertas, en el orden en que aparecieron.
    pub opened: Vec<String>,
    /// Ventanas que piden atención.
    pub flashing: Vec<HWND>,
    pub config_error: Option<String>,
    /// Por qué no funciona el atajo del launcher.
    pub shortcut_error: Option<String>,
}

/// Qué aplicaciones muestra una barra.
#[derive(Clone, Copy, Debug)]
pub struct Scope {
    /// Solo las ventanas de esta pantalla.
    pub monitor: Option<HMONITOR>,
    /// También las fijadas que no están abiertas.
    pub unopened: bool,
}

pub struct Tile<'a> {
    pub app: &'a str,
    pub windows: Vec<&'a Window>,
}

impl State {
    /// Lo que el usuario debe saber sobre su configuración.
    pub fn warning(&self) -> Option<&str> {
        let error = self.config_error.as_ref();
        error.or(self.shortcut_error.as_ref()).map(String::as_str)
    }

    /// Sustituye la lista de ventanas. Devuelve si algo ha cambiado.
    pub fn set_windows(&mut self, windows: Vec<Window>) -> bool {
        if windows == self.windows {
            return false;
        }
        self.opened
            .retain(|app| windows.iter().any(|window| same(&window.app, app)));
        for window in &windows {
            if !self.opened.iter().any(|app| same(app, &window.app)) {
                self.opened.push(window.app.clone());
            }
        }
        self.flashing.retain(|&hwnd| {
            windows
                .iter()
                .any(|window| window.hwnd == hwnd && !window.active)
        });
        self.windows = windows;
        true
    }

    /// Las fijadas primero y después las demás abiertas.
    pub fn tiles(&self, Scope { monitor, unopened }: Scope) -> Vec<Tile<'_>> {
        let pinned = self
            .pins
            .iter()
            .map(|app| Tile {
                app,
                windows: self.windows_of(app, monitor),
            })
            .filter(|tile| unopened || !tile.windows.is_empty());
        let others = self
            .opened
            .iter()
            .filter(|app| !self.is_pinned(app))
            .map(|app| Tile {
                app,
                windows: self.windows_of(app, monitor),
            })
            .filter(|tile| !tile.windows.is_empty());
        pinned.chain(others).collect()
    }

    pub fn windows_of(&self, app: &str, monitor: Option<HMONITOR>) -> Vec<&Window> {
        self.windows
            .iter()
            .filter(|window| same(&window.app, app))
            .filter(|window| monitor.is_none_or(|monitor| window.monitor == monitor))
            .collect()
    }

    pub fn is_pinned(&self, app: &str) -> bool {
        self.pins.iter().any(|pin| same(pin, app))
    }

    pub fn toggle_pin(&mut self, app: &str) {
        if self.is_pinned(app) {
            self.pins.retain(|pin| !same(pin, app));
        } else {
            self.pins.push(app.to_owned());
        }
    }

    /// Si lo primero que se ve en ese monitor lo ocupa entero.
    pub fn is_covered(&self, monitor: HMONITOR) -> bool {
        self.windows
            .iter()
            .find(|window| window.monitor == monitor && !window.minimized)
            .is_some_and(|window| window.fullscreen)
    }
}

/// Las rutas de Windows no distinguen mayúsculas.
fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

#[cfg(test)]
mod tests {
    use blazon_core::color::Rgb;

    use super::*;

    fn window(id: usize, app: &str, monitor: usize) -> Window {
        Window {
            hwnd: HWND(id as _),
            app: app.into(),
            title: String::new(),
            monitor: HMONITOR(monitor as _),
            minimized: false,
            active: false,
            fullscreen: false,
        }
    }

    fn state(pins: &[&str]) -> State {
        State {
            palette: Palette::new(Rgb::default(), false, 0.0),
            time: String::new(),
            date: String::new(),
            desktops: Desktops {
                count: 1,
                current: 0,
            },
            network: Network::Offline,
            volume: None,
            windows: Vec::new(),
            pins: pins.iter().map(|&pin| pin.into()).collect(),
            opened: Vec::new(),
            flashing: Vec::new(),
            config_error: None,
            shortcut_error: None,
        }
    }

    fn apps(state: &State, monitor: Option<usize>) -> Vec<(String, usize)> {
        let tiles = state.tiles(Scope {
            monitor: monitor.map(|id| HMONITOR(id as _)),
            unopened: true,
        });
        tiles
            .iter()
            .map(|tile| (tile.app.to_owned(), tile.windows.len()))
            .collect()
    }

    #[test]
    fn tiles_keep_their_place_when_focus_changes() {
        let mut state = state(&["B"]);
        state.set_windows(vec![window(1, "a", 1), window(2, "c", 1)]);
        let before = apps(&state, None);
        assert_eq!(before, [("B".into(), 0), ("a".into(), 1), ("c".into(), 1)]);
        state.set_windows(vec![window(2, "c", 1), window(1, "a", 1)]);
        assert_eq!(apps(&state, None), before);
    }

    #[test]
    fn pinned_and_open_share_a_tile() {
        let mut state = state(&[r"C:\App.exe"]);
        state.set_windows(vec![
            window(1, r"c:\app.EXE", 1),
            window(2, r"C:\app.exe", 2),
        ]);
        assert_eq!(apps(&state, None), [(r"C:\App.exe".into(), 2)]);
        assert_eq!(apps(&state, Some(2)), [(r"C:\App.exe".into(), 1)]);
        state.toggle_pin(r"c:\app.exe");
        assert!(state.pins.is_empty());
    }

    #[test]
    fn a_secondary_bar_shows_only_what_is_open_there() {
        let mut state = state(&["pin", "closed"]);
        state.set_windows(vec![
            window(1, "a", 1),
            window(2, "pin", 2),
            window(3, "b", 2),
        ]);
        let tiles = state.tiles(Scope {
            monitor: Some(HMONITOR(2 as _)),
            unopened: false,
        });
        let names: Vec<&str> = tiles.iter().map(|tile| tile.app).collect();
        assert_eq!(names, ["pin", "b"]);
    }

    #[test]
    fn only_the_topmost_window_covers_a_monitor() {
        let mut state = state(&[]);
        let mut game = window(1, "game", 1);
        game.fullscreen = true;
        state.set_windows(vec![window(3, "x", 2), game.clone()]);
        assert!(state.is_covered(HMONITOR(1 as _)));
        assert!(!state.is_covered(HMONITOR(2 as _)));
        state.set_windows(vec![window(2, "chat", 1), game]);
        assert!(!state.is_covered(HMONITOR(1 as _)));
    }
}
