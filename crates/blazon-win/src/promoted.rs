//! Qué iconos de la bandeja ha puesto el usuario siempre a la vista: los que
//! sacó de la flecha en la barra de Windows, o marcó en Configuración.

use windows::{
    Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegCloseKey,
        RegEnumKeyW, RegGetValueW, RegOpenKeyExW,
    },
    core::{GUID, HSTRING, PCWSTR, w},
};

use crate::signal::{Signal, watch_registry};

const KEY: PCWSTR = w!(r"Control Panel\NotifyIconSettings");

/// Un icono a la vista, como lo recuerda Windows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Promoted {
    /// Puede empezar por la identidad de una carpeta conocida, entre llaves.
    program: String,
    id: Option<u32>,
    /// Con llaves.
    guid: Option<String>,
}

impl Promoted {
    /// `guid`, si el icono tiene uno; si no, vale su número.
    pub(crate) fn is(
        &self,
        program: impl FnOnce() -> Option<String>,
        id: u32,
        guid: Option<[u8; 16]>,
    ) -> bool {
        match (guid, &self.guid) {
            (Some(guid), Some(known)) => known.eq_ignore_ascii_case(&braced(guid)),
            (None, None) => {
                self.id == Some(id) && program().is_some_and(|program| self.runs(&program))
            }
            _ => false,
        }
    }

    fn runs(&self, program: &str) -> bool {
        let (known, program) = (self.program.to_lowercase(), program.to_lowercase());
        match known
            .strip_prefix('{')
            .and_then(|rest| rest.split_once('}'))
        {
            Some((_, rest)) => program.ends_with(rest),
            None => program == known,
        }
    }
}

fn braced(bytes: [u8; 16]) -> String {
    let [a, b, c, d, e, f, g, h, rest @ ..] = bytes;
    let guid = GUID::from_values(
        u32::from_le_bytes([a, b, c, d]),
        u16::from_le_bytes([e, f]),
        u16::from_le_bytes([g, h]),
        rest,
    );
    format!("{{{guid:?}}}")
}

/// Avisa cuando el usuario saca o esconde un icono.
pub fn watch(signal: Signal) {
    watch_registry(KEY, signal);
}

pub(crate) fn read() -> Vec<Promoted> {
    let mut found = Vec::new();
    let mut key = HKEY::default();
    // SAFETY: La clave es local y se cierra al terminar.
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, KEY, None, KEY_READ, &mut key).is_err() {
            return found;
        }
        let mut name = [0u16; 256];
        for index in 0.. {
            if RegEnumKeyW(key, index, Some(&mut name)).is_err() {
                break;
            }
            let length = name.iter().position(|&unit| unit == 0);
            let child = HSTRING::from_wide(&name[..length.unwrap_or(0)]);
            if number(key, &child, w!("IsPromoted")) != Some(1) {
                continue;
            }
            found.extend(
                text(key, &child, w!("ExecutablePath")).map(|program| Promoted {
                    program,
                    id: number(key, &child, w!("UID")),
                    guid: text(key, &child, w!("IconGuid")),
                }),
            );
        }
        let _ = RegCloseKey(key);
    }
    found
}

fn number(key: HKEY, child: &HSTRING, value: PCWSTR) -> Option<u32> {
    let mut number = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: El destino es local y `size` lleva su tamaño.
    unsafe {
        let data = Some((&raw mut number).cast());
        RegGetValueW(
            key,
            child,
            value,
            RRF_RT_REG_DWORD,
            None,
            data,
            Some(&mut size),
        )
    }
    .is_ok()
    .then_some(number)
}

fn text(key: HKEY, child: &HSTRING, value: PCWSTR) -> Option<String> {
    let mut buffer = [0u16; 1024];
    let mut size = size_of_val(&buffer) as u32;
    // SAFETY: Igual que en `number`; si no cabe, falla.
    let read = unsafe {
        let data = Some(buffer.as_mut_ptr().cast());
        RegGetValueW(
            key,
            child,
            value,
            RRF_RT_REG_SZ,
            None,
            data,
            Some(&mut size),
        )
    };
    let length = buffer.iter().position(|&unit| unit == 0)?;
    (read.is_ok() && length > 0).then(|| String::from_utf16_lossy(&buffer[..length]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn promoted(program: &str, id: Option<u32>, guid: Option<&str>) -> Promoted {
        Promoted {
            program: program.to_owned(),
            id,
            guid: guid.map(str::to_owned),
        }
    }

    #[test]
    fn by_program_and_number() {
        let path = || Some(r"C:\Apps\Mixer\mixer.exe".to_owned());
        assert!(promoted(r"c:\apps\mixer\Mixer.exe", Some(2), None).is(path, 2, None));
        assert!(!promoted(r"c:\apps\mixer\Mixer.exe", Some(3), None).is(path, 2, None));
        assert!(!promoted(r"D:\otro\mixer.exe", Some(2), None).is(path, 2, None));
        let folder = r"{6D809377-6AF0-444B-8957-A3773F02200E}\Mixer\mixer.exe";
        assert!(promoted(folder, Some(2), None).is(path, 2, None));
    }

    #[test]
    fn by_guid() {
        let bytes = [
            0x78, 0xAE, 0x20, 0x78, 0xE3, 0x23, 0x29, 0x42, 0x82, 0xC1, 0xE4, 0x1C, 0xB6, 0x7D,
            0x5B, 0x9C,
        ];
        let known = "{7820AE78-23E3-4229-82C1-E41CB67D5B9C}";
        assert!(promoted("x", None, Some(known)).is(|| None, 0, Some(bytes)));
        assert!(!promoted("x", None, Some(known)).is(|| None, 0, None));
    }
}
