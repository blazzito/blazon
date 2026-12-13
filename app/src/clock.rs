//! Hora y fechas con el idioma y los formatos de Windows.

use blazon_core::calendar::Date;
use windows::{
    Win32::{
        Foundation::SYSTEMTIME,
        Globalization::{
            DATE_LONGDATE, ENUM_DATE_FORMATS_FLAGS, GetDateFormatEx, GetLocaleInfoEx,
            GetTimeFormatEx, LOCALE_IFIRSTDAYOFWEEK, TIME_FORMAT_FLAGS, TIME_NOSECONDS,
        },
        System::SystemInformation::GetLocalTime,
    },
    core::{HSTRING, PCWSTR},
};

pub fn now() -> SYSTEMTIME {
    // SAFETY: Sin parámetros.
    unsafe { GetLocalTime() }
}

pub fn today() -> Date {
    let now = now();
    Date {
        year: now.wYear.into(),
        month: now.wMonth.into(),
        day: now.wDay.into(),
    }
}

/// Con el formato vacío, la hora regional sin segundos.
pub fn format_time(format: &str) -> String {
    let custom = HSTRING::from(format);
    let (flags, picture) = if format.is_empty() {
        (TIME_NOSECONDS, PCWSTR::null())
    } else {
        (TIME_FORMAT_FLAGS(0), PCWSTR(custom.as_ptr()))
    };
    let mut buffer = [0u16; 64];
    // SAFETY: Búfer local; los nulos piden el idioma del usuario y la hora actual.
    let length =
        unsafe { GetTimeFormatEx(PCWSTR::null(), flags, None, picture, Some(&mut buffer)) };
    text(&buffer, length)
}

/// Con el formato vacío, nada.
pub fn format_date(format: &str, date: Date) -> String {
    if format.is_empty() {
        return String::new();
    }
    let date = SYSTEMTIME {
        wYear: date.year as u16,
        wMonth: date.month as u16,
        wDay: date.day as u16,
        ..Default::default()
    };
    let mut buffer = [0u16; 128];
    // SAFETY: Igual que en `format_time`.
    let length = unsafe {
        GetDateFormatEx(
            PCWSTR::null(),
            ENUM_DATE_FORMATS_FLAGS(0),
            Some(&date),
            &HSTRING::from(format),
            Some(&mut buffer),
            PCWSTR::null(),
        )
    };
    text(&buffer, length)
}

/// Fecha completa de hoy, como la escribe Windows.
pub fn long_date() -> String {
    let mut buffer = [0u16; 128];
    // SAFETY: Igual que en `format_time`.
    let length = unsafe {
        GetDateFormatEx(
            PCWSTR::null(),
            DATE_LONGDATE,
            None,
            PCWSTR::null(),
            Some(&mut buffer),
            PCWSTR::null(),
        )
    };
    text(&buffer, length)
}

/// Primer día de la semana: 0 es lunes.
pub fn first_weekday() -> u32 {
    let mut buffer = [0u16; 4];
    // SAFETY: Búfer local.
    let length =
        unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_IFIRSTDAYOFWEEK, Some(&mut buffer)) };
    text(&buffer, length).parse().unwrap_or(0)
}

/// `length` incluye el cero final, y es cero si hubo un error.
fn text(buffer: &[u16], length: i32) -> String {
    String::from_utf16_lossy(&buffer[..(length.max(1) - 1) as usize])
}
