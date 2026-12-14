//! Servicios de Windows que usa Blazon.

pub mod appbar;
pub mod appearance;
pub mod apps;
pub mod badges;
pub mod clipboard;
pub mod desktop;
pub mod desktop_icons;
pub mod desktop_moves;
pub mod desktops;
pub mod detached;
pub mod dialogs;
pub mod docking;
pub mod drag;
pub mod frames;
pub mod hotkey;
pub mod http;
pub mod keys;
pub mod media;
pub mod mixer;
pub mod monitors;
pub mod network;
pub mod pipe;
pub mod promoted;
pub mod session;
pub mod shell_items;
pub mod signal;
pub mod startup;
pub mod system;
pub mod taskbar;
pub mod tasks;
pub mod thumbnails;
pub mod tray;
pub mod usage;
pub mod volume;
pub mod wireless;

use std::path::PathBuf;

use blazon_core::Rect;
use windows::Win32::Foundation::RECT;

/// Carpeta de datos propios de este equipo: registro y estado a restaurar.
pub fn data_folder() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("Blazon")
}

const fn from_win(r: RECT) -> Rect {
    Rect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

const fn to_win(r: Rect) -> RECT {
    RECT {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}
