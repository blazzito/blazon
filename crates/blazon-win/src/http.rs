//! Descargas por HTTPS, con el cliente que trae Windows.

use std::ffi::c_void;

use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG};
use windows::{
    Win32::Networking::WinHttp::{
        INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
        WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
        WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
        WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
    },
    core::{Error, HSTRING, PCWSTR, Result, w},
};

/// Cada espera, en milisegundos.
const PATIENCE: i32 = 15_000;

struct Handle(*mut c_void);

impl Handle {
    fn new(handle: *mut c_void) -> Result<Self> {
        if handle.is_null() {
            Err(Error::from_thread())
        } else {
            Ok(Self(handle))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: Lo abrió quien lo creó y nadie más lo cierra.
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

/// Lo que hay en esa dirección, que tiene que ser `https`. Espera la respuesta;
/// falla si pasa de `most` bytes.
pub fn get(url: &str, most: usize) -> Result<Vec<u8>> {
    let place = url
        .strip_prefix("https://")
        .ok_or(Error::from_hresult(E_INVALIDARG))?;
    let (host, path) = place.split_at(place.find('/').unwrap_or(place.len()));
    let (host, path) = (HSTRING::from(host), HSTRING::from(path));
    // SAFETY: Cada identificador se usa mientras vive el que lo creó, y los
    // búferes son locales, con su tamaño.
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("Blazon"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, PATIENCE, PATIENCE, PATIENCE, PATIENCE)?;
        let connection = Handle::new(WinHttpConnect(
            session.0,
            &host,
            INTERNET_DEFAULT_HTTPS_PORT,
            0,
        ))?;
        let request = Handle::new(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            &path,
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_OPEN_REQUEST_FLAGS(WINHTTP_FLAG_SECURE.0),
        ))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;
        let (mut status, mut size) = (0u32, size_of::<u32>() as u32);
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut status).cast()),
            &mut size,
            std::ptr::null_mut(),
        )?;
        if status != 200 {
            return Err(Error::new(E_FAIL, format!("el servidor responde {status}")));
        }
        let mut found = Vec::new();
        let mut part = vec![0u8; 64 * 1024];
        loop {
            let mut read = 0;
            WinHttpReadData(
                request.0,
                part.as_mut_ptr().cast(),
                part.len() as u32,
                &mut read,
            )?;
            if read == 0 {
                return Ok(found);
            }
            found.extend_from_slice(&part[..read as usize]);
            if found.len() > most {
                return Err(Error::new(E_FAIL, "es más grande de lo esperado"));
            }
        }
    }
}
