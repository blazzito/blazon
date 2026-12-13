//! Número de avisos de las aplicaciones de la Tienda, como WhatsApp.
//!
//! Windows no deja consultarlo a otros programas, pero lo guarda en una base de
//! datos local. De ella se leen solo los números, nunca las notificaciones.

use std::{
    collections::HashMap,
    env,
    ffi::{CStr, c_char, c_int, c_void},
    path::PathBuf,
    ptr,
    sync::{
        Arc, Mutex, PoisonError,
        mpsc::{RecvTimeoutError, channel},
    },
    thread,
    time::Duration,
};

use crate::signal::{Signal, on_folder_change};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Badge {
    Count(u32),
    /// Un aviso sin número.
    Dot,
}

type Found = HashMap<String, Badge>;

#[derive(Clone)]
pub struct Badges(Arc<Mutex<Found>>);

impl Badges {
    /// Se leen en otro hilo; `changed` avisa de cada cambio, el primero incluido.
    pub fn watch(changed: Signal) -> Self {
        let badges = Self(Arc::default());
        let shared = badges.clone();
        thread::spawn(move || {
            let (sender, changes) = channel();
            on_folder_change(&folder(), move || sender.send(()).is_ok());
            loop {
                if let Some(found) = read() {
                    let mut current = shared.0.lock().unwrap_or_else(PoisonError::into_inner);
                    if *current != found {
                        *current = found;
                        changed.send();
                    }
                }
                if changes.recv().is_err() {
                    return;
                }
                // Cada aviso escribe varias veces: se espera a que acabe.
                while changes.recv_timeout(SETTLE) != Err(RecvTimeoutError::Timeout) {}
            }
        });
        badges
    }

    /// Por identidad de aplicación (AUMID).
    pub fn get(&self) -> Found {
        let found = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        found.clone()
    }
}

const SETTLE: Duration = Duration::from_millis(250);

const QUERY: &CStr = c"SELECT h.PrimaryId, CAST(n.Payload AS TEXT) FROM Notification n \
    JOIN NotificationHandler h ON h.RecordId = n.HandlerId WHERE n.Type = 'badge'";

const SQLITE_ROW: c_int = 100;
const SQLITE_OPEN_READONLY: c_int = 1;
const BUSY_MS: c_int = 500;

// El SQLite que trae Windows.
#[link(name = "winsqlite3", kind = "raw-dylib")]
unsafe extern "system" {
    fn sqlite3_open_v2(
        file: *const c_char,
        database: *mut *mut c_void,
        flags: c_int,
        vfs: *const c_char,
    ) -> c_int;
    fn sqlite3_busy_timeout(database: *mut c_void, milliseconds: c_int) -> c_int;
    fn sqlite3_prepare_v2(
        database: *mut c_void,
        sql: *const c_char,
        length: c_int,
        statement: *mut *mut c_void,
        tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_step(statement: *mut c_void) -> c_int;
    fn sqlite3_column_text(statement: *mut c_void, column: c_int) -> *const c_char;
    fn sqlite3_finalize(statement: *mut c_void) -> c_int;
    fn sqlite3_close(database: *mut c_void) -> c_int;
}

fn folder() -> PathBuf {
    PathBuf::from(env::var_os("LOCALAPPDATA").unwrap_or_default())
        .join(r"Microsoft\Windows\Notifications")
}

/// `None` si no se pudo leer; se conserva entonces lo anterior.
fn read() -> Option<Found> {
    let file = folder().join("wpndatabase.db");
    let file = std::ffi::CString::new(file.to_str()?).ok()?;
    let mut database = ptr::null_mut();
    let mut statement = ptr::null_mut();
    let mut found = None;
    // SAFETY: Las cadenas viven durante las llamadas. La base y la consulta se
    // cierran siempre, y SQLite admite cerrar las que no llegaron a abrirse.
    unsafe {
        if sqlite3_open_v2(
            file.as_ptr(),
            &mut database,
            SQLITE_OPEN_READONLY,
            ptr::null(),
        ) == 0
        {
            sqlite3_busy_timeout(database, BUSY_MS);
            let ready = sqlite3_prepare_v2(
                database,
                QUERY.as_ptr(),
                -1,
                &mut statement,
                ptr::null_mut(),
            );
            if ready == 0 {
                let mut rows = Found::new();
                while sqlite3_step(statement) == SQLITE_ROW {
                    if let (Some(app), Some(badge)) = (
                        text(statement, 0),
                        text(statement, 1).and_then(|xml| parse(&xml)),
                    ) {
                        rows.insert(app, badge);
                    }
                }
                found = Some(rows);
            }
            sqlite3_finalize(statement);
        }
        sqlite3_close(database);
    }
    found
}

unsafe fn text(statement: *mut c_void, column: c_int) -> Option<String> {
    // SAFETY: El texto vale hasta la siguiente fila, y se copia aquí.
    unsafe {
        let text = sqlite3_column_text(statement, column);
        (!text.is_null()).then(|| CStr::from_ptr(text).to_string_lossy().into_owned())
    }
}

/// `<badge value="3"/>`, o un símbolo como `alert` en lugar del número.
fn parse(xml: &str) -> Option<Badge> {
    let (_, rest) = xml.split_once("value=")?;
    let quote = rest.chars().next().filter(|c| ['"', '\''].contains(c))?;
    let value = rest[1..].split(quote).next()?;
    match value.parse() {
        Ok(0) => None,
        Ok(count) => Some(Badge::Count(count)),
        Err(_) if value == "none" || value.is_empty() => None,
        Err(_) => Some(Badge::Dot),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_numbers_and_symbols() {
        assert_eq!(parse(r#"<badge value="12"/>"#), Some(Badge::Count(12)));
        assert_eq!(
            parse("<badge version='1' value='alert' />"),
            Some(Badge::Dot)
        );
        for empty in [
            "<badge value='0'/>",
            "<badge value=\"none\"/>",
            "<badge/>",
            "value=",
        ] {
            assert_eq!(parse(empty), None, "{empty}");
        }
    }
}
