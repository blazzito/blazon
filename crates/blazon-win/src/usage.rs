//! Cuánto se usa cada aplicación, según lleva la cuenta el propio Windows para
//! su menú Inicio. No está documentado: si falla, no hay datos y ya está.

use windows::{
    Win32::{
        Foundation::ERROR_SUCCESS,
        System::Registry::{
            HKEY, HKEY_CURRENT_USER, KEY_READ, RegCloseKey, RegEnumValueW, RegOpenKeyExW,
        },
    },
    core::{PCWSTR, PWSTR, w},
};

/// Programas abiertos; la otra clave cuenta accesos directos.
const KEY: PCWSTR = w!(
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\UserAssist\{CEBFF5CD-ACE2-4F4F-9178-9926F41749EA}\Count"
);
/// Tamaño de cada entrada y posición de lo que se usa.
const SIZE: usize = 72;
const FOCUS_MS: usize = 12;
const LAST: usize = 60;
/// Segundos entre 1601, donde empieza a contar Windows, y 1970.
const EPOCH: u64 = 11_644_473_600;

#[derive(Clone, Debug, PartialEq)]
pub struct Usage {
    /// Como en la carpeta de aplicaciones de Windows.
    pub aumid: String,
    /// Tiempo delante de las demás.
    pub minutes: f32,
    /// Segundos desde 1970.
    pub last: u64,
}

pub fn read() -> Vec<Usage> {
    let mut key = HKEY::default();
    let mut found = Vec::new();
    // SAFETY: La clave se cierra al terminar; los búferes son locales y sus
    // tamaños, los reales.
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, KEY, None, KEY_READ, &mut key) != ERROR_SUCCESS {
            return found;
        }
        for index in 0.. {
            let mut name = [0u16; 1024];
            let mut data = [0u8; SIZE];
            let (mut letters, mut size) = (name.len() as u32, SIZE as u32);
            let error = RegEnumValueW(
                key,
                index,
                Some(PWSTR(name.as_mut_ptr())),
                &mut letters,
                None,
                None,
                Some(data.as_mut_ptr()),
                Some(&mut size),
            );
            if error == windows::Win32::Foundation::ERROR_MORE_DATA {
                continue;
            }
            if error != ERROR_SUCCESS {
                break;
            }
            if size as usize == SIZE {
                let name = String::from_utf16_lossy(&name[..letters as usize]);
                found.extend(parse(&name, &data));
            }
        }
        let _ = RegCloseKey(key);
    }
    found
}

/// `None` si nunca se ha usado.
fn parse(name: &str, data: &[u8; SIZE]) -> Option<Usage> {
    let milliseconds = u32::from_le_bytes(data[FOCUS_MS..FOCUS_MS + 4].try_into().ok()?);
    let ticks = u64::from_le_bytes(data[LAST..LAST + 8].try_into().ok()?);
    Some(Usage {
        aumid: rotated(name),
        minutes: milliseconds as f32 / 60_000.0,
        last: (ticks / 10_000_000).checked_sub(EPOCH)?,
    })
}

/// Windows escribe los nombres con cada letra trece puestos más allá.
fn rotated(text: &str) -> String {
    let turn = |letter: u8, first: u8| char::from((letter - first + 13) % 26 + first);
    text.chars()
        .map(|letter| match letter {
            'a'..='z' => turn(letter as u8, b'a'),
            'A'..='Z' => turn(letter as u8, b'A'),
            _ => letter,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_are_decoded() {
        let mut data = [0u8; SIZE];
        assert_eq!(parse("Oenir", &data), None);
        data[FOCUS_MS..FOCUS_MS + 4].copy_from_slice(&90_000u32.to_le_bytes());
        let ticks = (EPOCH + 5) * 10_000_000;
        data[LAST..LAST + 8].copy_from_slice(&ticks.to_le_bytes());
        let usage = parse("Oenir", &data).unwrap();
        assert_eq!((usage.aumid.as_str(), usage.last), ("Brave", 5));
        assert!((usage.minutes - 1.5).abs() < 0.01);
    }
}
