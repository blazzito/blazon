//! Menús contextuales: los de Windows, con los colores y la letra del tema.

use std::{cell::RefCell, mem::size_of};

use blazon_core::color::{Palette, Rgb};
use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE},
        Graphics::Gdi::{
            CLEARTYPE_QUALITY, CreateFontW, CreateSolidBrush, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE,
            DT_VCENTER, DeleteObject, DrawTextW, FW_NORMAL, FillRect, FrameRect, GetDC,
            GetTextExtentPoint32W, GetWindowDC, HBRUSH, HDC, HFONT, HGDIOBJ, ReleaseDC,
            SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
        },
        System::{
            LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW},
            Threading::GetCurrentThreadId,
        },
        UI::{
            Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_SELECTED},
            HiDpi::GetDpiForWindow,
            WindowsAndMessaging::{
                AppendMenuW, CreatePopupMenu, DestroyMenu, FindWindowExW, GetCursorPos,
                GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId, HMENU, MENUINFO,
                MF_OWNERDRAW, MF_SEPARATOR, MIM_BACKGROUND, SetForegroundWindow, SetMenuInfo,
                TPM_NOANIMATION, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
                WM_DRAWITEM, WM_MEASUREITEM,
            },
        },
    },
    core::{HSTRING, PCSTR, PCWSTR, w},
};

// Medidas en píxeles lógicos.
const ROW: i32 = 32;
const RULE: i32 = 11;
const LEFT: i32 = 40;
const RIGHT: i32 = 36;
const FONT: i32 = 14;

pub enum Entry<T> {
    Command(String, T),
    /// Como una orden, con marca de "este es el actual".
    Checked(String, T),
    Separator,
}

/// Aspecto de los menús, que depende del tema.
#[derive(Default)]
struct Look {
    background: Rgb,
    text: Rgb,
    accent: Rgb,
    font: String,
}

/// Una fila del menú abierto. Windows solo guarda su posición.
struct Row {
    text: Vec<u16>,
    checked: bool,
    separator: bool,
}

/// El menú abierto y lo necesario para dibujarlo.
#[derive(Default)]
struct Open {
    rows: Vec<Row>,
    dpi: i32,
    text: HFONT,
    symbols: HFONT,
}

thread_local! {
    static LOOK: RefCell<Look> = RefCell::default();
    static OPEN: RefCell<Open> = RefCell::default();
}

pub fn set_look(palette: &Palette, font: &str) {
    LOOK.set(Look {
        background: palette.background,
        text: palette.text,
        accent: palette.accent,
        font: font.into(),
    });
    prefer_dark(palette.background.lightness() < 0.5);
}

/// Muestra el menú junto al puntero y devuelve lo elegido. Windows atiende
/// los mensajes mientras tanto; los eventos quedan en cola hasta que se cierra.
pub fn show<T>(owner: HWND, entries: Vec<Entry<T>>) -> Option<T> {
    // SAFETY: El menú y lo que usa se crean y se destruyen aquí, y `owner` es
    // de este hilo.
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        let dpi = GetDpiForWindow(owner).max(96) as i32;
        let background = LOOK.with_borrow(|look| CreateSolidBrush(color(look.background)));
        let info = MENUINFO {
            cbSize: size_of::<MENUINFO>() as u32,
            fMask: MIM_BACKGROUND,
            hbrBack: background,
            ..Default::default()
        };
        let _ = SetMenuInfo(menu, &info);
        let (rows, values) = fill(menu, entries);
        OPEN.set(LOOK.with_borrow(|look| Open {
            rows,
            dpi,
            text: font(&look.font, dpi),
            symbols: font("Segoe Fluent Icons", dpi),
        }));
        let mut pointer = POINT::default();
        let _ = GetCursorPos(&mut pointer);
        // Sin estar en primer plano, el menú no se cerraría al pulsar fuera.
        let previous = GetForegroundWindow();
        let _ = SetForegroundWindow(owner);
        // Con el fundido de apertura, Windows 11 (visto en la 26300.10251) deja
        // el menú en blanco y solo pinta la fila bajo el puntero. En los
        // submenús no se puede quitar: por eso no los hay.
        let chosen = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NOANIMATION | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            pointer.x,
            pointer.y,
            None,
            owner,
            None,
        );
        // Si se pulsó otra ventana, ya es ella la activa.
        if GetForegroundWindow() == owner {
            let _ = SetForegroundWindow(previous);
        }
        let _ = DestroyMenu(menu);
        let open = OPEN.take();
        for object in [
            HGDIOBJ::from(open.text),
            open.symbols.into(),
            background.into(),
        ] {
            let _ = DeleteObject(object);
        }
        values.into_iter().nth((chosen.0 as usize).checked_sub(1)?)
    }
}

/// Las órdenes se numeran desde 1 según su posición entre los valores.
unsafe fn fill<T>(menu: HMENU, entries: Vec<Entry<T>>) -> (Vec<Row>, Vec<T>) {
    let (mut rows, mut values) = (Vec::new(), Vec::new());
    for entry in entries {
        let (text, checked, value) = match entry {
            Entry::Command(text, value) => (text, false, Some(value)),
            Entry::Checked(text, value) => (text, true, Some(value)),
            Entry::Separator => (String::new(), false, None),
        };
        let separator = value.is_none();
        values.extend(value);
        let (flags, id) = if separator {
            (MF_OWNERDRAW | MF_SEPARATOR, 0)
        } else {
            (MF_OWNERDRAW, values.len())
        };
        // SAFETY: Con MF_OWNERDRAW, el último valor no es un texto: Windows
        // lo devuelve tal cual al dibujar.
        unsafe {
            let _ = AppendMenuW(menu, flags, id, PCWSTR(rows.len() as *const u16));
        }
        rows.push(Row {
            text: text.encode_utf16().collect(),
            checked,
            separator,
        });
    }
    (rows, values)
}

/// Lo que Windows pregunta a la ventana dueña mientras el menú está abierto.
pub fn message(message: u32, lparam: LPARAM) -> Option<LRESULT> {
    match message {
        // SAFETY: Windows entrega un puntero válido a esta estructura.
        WM_MEASUREITEM => measure(unsafe { &mut *(lparam.0 as *mut MEASUREITEMSTRUCT) }),
        // SAFETY: Igual.
        WM_DRAWITEM => draw(unsafe { &*(lparam.0 as *const DRAWITEMSTRUCT) }),
        _ => return None,
    }
    Some(LRESULT(1))
}

fn measure(item: &mut MEASUREITEMSTRUCT) {
    OPEN.with_borrow(|open| {
        let Some(row) = open.rows.get(item.itemData) else {
            return;
        };
        let px = |logical: i32| (logical * open.dpi / 96) as u32;
        if row.separator {
            item.itemHeight = px(RULE);
            return;
        }
        let mut size = SIZE::default();
        // SAFETY: El contexto se devuelve al terminar.
        unsafe {
            let dc = GetDC(None);
            let old = SelectObject(dc, open.text.into());
            let _ = GetTextExtentPoint32W(dc, &row.text, &mut size);
            SelectObject(dc, old);
            ReleaseDC(None, dc);
        }
        item.itemHeight = px(ROW);
        item.itemWidth = size.cx as u32 + px(LEFT + RIGHT);
    });
}

fn draw(item: &DRAWITEMSTRUCT) {
    OPEN.with_borrow(|open| {
        LOOK.with_borrow(|look| {
            let Some(row) = open.rows.get(item.itemData) else {
                return;
            };
            let px = |logical: i32| logical * open.dpi / 96;
            let (dc, area) = (item.hDC, item.rcItem);
            if item.itemData == 0 {
                outline(look.background.mix(look.accent, 0.6));
            }
            paint(dc, area, look.background);
            if row.separator {
                let middle = (area.top + area.bottom) / 2;
                let line = RECT {
                    left: area.left + px(12),
                    top: middle,
                    right: area.right - px(12),
                    bottom: middle + 1,
                };
                paint(dc, line, look.background.mix(look.accent, 0.4));
                return;
            }
            let selected = item.itemState.0 & ODS_SELECTED.0 != 0;
            if selected {
                let inside = RECT {
                    left: area.left + px(4),
                    top: area.top + px(1),
                    right: area.right - px(4),
                    bottom: area.bottom - px(1),
                };
                paint(dc, inside, look.background.mix(look.accent, 0.22));
                let mark = RECT {
                    right: inside.left + px(3),
                    ..inside
                };
                paint(dc, mark, look.accent);
            }
            let text = RECT {
                left: area.left + px(LEFT),
                ..area
            };
            write(dc, open.text, &row.text, text, look.text);
            if row.checked {
                let check = RECT {
                    left: area.left + px(14),
                    ..area
                };
                write(dc, open.symbols, &[0xE73E], check, look.accent);
            }
        });
    });
}

/// El marco de Windows es siempre gris: se repinta encima.
fn outline(ink: Rgb) {
    // SAFETY: Solo se pinta en el menú abierto por este hilo, y el contexto y
    // el pincel se devuelven al terminar.
    unsafe {
        let mut menu = None;
        while let Ok(found) = FindWindowExW(None, menu, w!("#32768"), None) {
            menu = Some(found);
            if GetWindowThreadProcessId(found, None) != GetCurrentThreadId() {
                continue;
            }
            let mut area = RECT::default();
            let _ = GetWindowRect(found, &mut area);
            let whole = RECT {
                left: 0,
                top: 0,
                right: area.right - area.left,
                bottom: area.bottom - area.top,
            };
            let dc = GetWindowDC(Some(found));
            let brush = CreateSolidBrush(color(ink));
            FrameRect(dc, &whole, brush);
            let _ = DeleteObject(brush.into());
            ReleaseDC(Some(found), dc);
        }
    }
}

fn paint(dc: HDC, area: RECT, fill: Rgb) {
    // SAFETY: El pincel se borra tras usarlo.
    unsafe {
        let brush: HBRUSH = CreateSolidBrush(color(fill));
        FillRect(dc, &area, brush);
        let _ = DeleteObject(brush.into());
    }
}

fn write(dc: HDC, font: HFONT, text: &[u16], mut area: RECT, ink: Rgb) {
    let mut text = text.to_vec();
    // SAFETY: El contexto queda con la letra que tenía.
    unsafe {
        let old = SelectObject(dc, font.into());
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, color(ink));
        let format = DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX;
        DrawTextW(dc, &mut text, &mut area, format);
        SelectObject(dc, old);
    }
}

fn font(family: &str, dpi: i32) -> HFONT {
    // SAFETY: El nombre vive durante la llamada; se borra al cerrar el menú.
    unsafe {
        CreateFontW(
            -FONT * dpi / 96,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            Default::default(),
            Default::default(),
            Default::default(),
            CLEARTYPE_QUALITY,
            0,
            &HSTRING::from(family),
        )
    }
}

/// Borde y sombra del menú, claros u oscuros. Windows no ofrece una forma
/// documentada de pedirlo; si algún día falta, solo cambia el borde.
fn prefer_dark(dark: bool) {
    const SET_PREFERRED_APP_MODE: usize = 135;
    const FLUSH_MENU_THEMES: usize = 136;
    // SAFETY: Son las firmas que usa el propio Explorador desde Windows 10.
    unsafe {
        let library =
            GetModuleHandleW(w!("uxtheme.dll")).or_else(|_| LoadLibraryW(w!("uxtheme.dll")));
        let Ok(library) = library else { return };
        let find = |ordinal: usize| GetProcAddress(library, PCSTR(ordinal as *const u8));
        if let (Some(prefer), Some(flush)) = (find(SET_PREFERRED_APP_MODE), find(FLUSH_MENU_THEMES))
        {
            let prefer: extern "system" fn(i32) -> i32 = std::mem::transmute(prefer);
            let flush: extern "system" fn() = std::mem::transmute(flush);
            prefer(if dark { 2 } else { 3 });
            flush();
        }
    }
}

fn color(Rgb { r, g, b }: Rgb) -> COLORREF {
    let byte = |channel: f32| (channel.clamp(0.0, 1.0) * 255.0).round() as u32;
    COLORREF(byte(b) << 16 | byte(g) << 8 | byte(r))
}
