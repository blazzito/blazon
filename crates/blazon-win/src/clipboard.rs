//! Texto del portapapeles.

use windows::Win32::{
    Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND},
    System::{
        DataExchange::{
            CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
        },
        Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
        Ole::CF_UNICODETEXT,
    },
};
use windows::core::Result;

pub fn set(owner: HWND, text: &str) -> Result<()> {
    let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
    // SAFETY: La memoria tiene el tamaño del texto; si el portapapeles la
    // acepta pasa a ser suya, y si no, se libera.
    unsafe {
        OpenClipboard(Some(owner))?;
        let copied = (|| {
            EmptyClipboard()?;
            let memory = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2)?;
            let target = GlobalLock(memory).cast::<u16>();
            if target.is_null() {
                let error = windows::core::Error::from_thread();
                let _ = GlobalFree(Some(memory));
                return Err(error);
            }
            target.copy_from_nonoverlapping(units.as_ptr(), units.len());
            let _ = GlobalUnlock(memory);
            SetClipboardData(u32::from(CF_UNICODETEXT.0), Some(HANDLE(memory.0)))
                .map(drop)
                .inspect_err(|_| {
                    let _ = GlobalFree(Some(memory));
                })
        })();
        let _ = CloseClipboard();
        copied
    }
}

pub fn get(owner: HWND) -> Option<String> {
    // SAFETY: La memoria es del portapapeles, que sigue abierto mientras se lee,
    // y no se lee más allá de su tamaño.
    unsafe {
        OpenClipboard(Some(owner)).ok()?;
        let text = GetClipboardData(u32::from(CF_UNICODETEXT.0))
            .ok()
            .and_then(|data| {
                let memory = HGLOBAL(data.0);
                let source = GlobalLock(memory).cast::<u16>();
                if source.is_null() {
                    return None;
                }
                let units = std::slice::from_raw_parts(source, GlobalSize(memory) / 2);
                let length = units.iter().position(|&unit| unit == 0);
                let text = String::from_utf16_lossy(&units[..length.unwrap_or(units.len())]);
                let _ = GlobalUnlock(memory);
                Some(text)
            });
        let _ = CloseClipboard();
        text
    }
}
