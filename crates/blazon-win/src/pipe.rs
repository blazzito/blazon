//! Preguntas de otros programas de este usuario, por una canalización con
//! nombre. Quien pregunta espera la respuesta; si se cansa y termina, se avisa.
//!
//! Sin preguntas, el único hilo duerme hasta que llega una.

use std::{
    fs::OpenOptions,
    io::{self, Read, Write},
    os::windows::io::FromRawHandle,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::Duration,
};

use windows::{
    Win32::{
        Foundation::{CloseHandle, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, GetLastError, HANDLE},
        Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX},
        System::{
            Pipes::{
                ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId,
                PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
                PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
            },
            Threading::{
                CreateEventW, INFINITE, OpenProcess, PROCESS_SYNCHRONIZE, SetEvent,
                WaitForMultipleObjects,
            },
        },
    },
    core::{HSTRING, Result},
};

/// Una pregunta más larga no se atiende.
const MAX_LENGTH: u32 = 4 * 1024 * 1024;

pub enum Heard {
    Asked(Caller),
    /// Quien hizo esa pregunta ya no espera.
    Gone(u64),
}

/// Alguien que espera respuesta. Al soltarlo sin contestar, recibe una vacía.
pub struct Caller {
    pub id: u64,
    pub text: String,
    answer: Arc<Answer>,
}

struct Answer {
    text: Mutex<String>,
    ready: isize,
}

impl Caller {
    pub fn answer(self, text: String) {
        *lock(&self.answer.text) = text;
    }
}

impl Drop for Caller {
    fn drop(&mut self) {
        // SAFETY: El suceso vive mientras alguien tenga `answer`.
        unsafe {
            let _ = SetEvent(handle(self.answer.ready));
        }
    }
}

impl Drop for Answer {
    fn drop(&mut self) {
        // SAFETY: Es el último que lo usa.
        unsafe {
            let _ = CloseHandle(handle(self.ready));
        }
    }
}

/// Atiende mientras dure el proceso. `heard` se llama desde otros hilos.
pub fn serve(name: &str, heard: impl Fn(Heard) + Send + Sync + 'static) {
    let name = path(name);
    let heard = Arc::new(heard);
    thread::spawn(move || {
        // Si otro programa ya usa el nombre, no se comparte con él.
        let mut first = true;
        while let Ok(pipe) = wait_for_caller(&name, first) {
            first = false;
            let heard = Arc::clone(&heard);
            thread::spawn(move || attend(pipe, &*heard));
        }
    });
}

/// Pregunta y espera. Falla enseguida si no hay nadie escuchando.
pub fn call(name: &str, text: &[u8]) -> io::Result<Vec<u8>> {
    let path = path(name);
    let mut tries = 0;
    let mut pipe = loop {
        match OpenOptions::new().read(true).write(true).open(&path) {
            // Está atendiendo a otro en este instante.
            Err(error) if error.raw_os_error() == Some(ERROR_PIPE_BUSY.0 as i32) && tries < 20 => {
                tries += 1;
                thread::sleep(Duration::from_millis(50));
            }
            opened => break opened?,
        }
    };
    pipe.write_all(&(text.len() as u32).to_le_bytes())?;
    pipe.write_all(text)?;
    let mut answer = Vec::new();
    match pipe.read_to_end(&mut answer) {
        // Así acaba una canalización.
        Err(error) if error.kind() != io::ErrorKind::BrokenPipe => Err(error),
        _ => Ok(answer),
    }
}

fn path(name: &str) -> String {
    format!(r"\\.\pipe\{name}")
}

fn wait_for_caller(path: &str, first: bool) -> Result<isize> {
    let mut access = PIPE_ACCESS_DUPLEX;
    if first {
        access |= FILE_FLAG_FIRST_PIPE_INSTANCE;
    }
    // SAFETY: Con los permisos de serie, solo este usuario puede escribir. El
    // identificador pasa a quien llama.
    unsafe {
        let pipe = CreateNamedPipeW(
            &HSTRING::from(path),
            access,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            4096,
            4096,
            0,
            None,
        );
        if pipe.is_invalid() {
            return Err(windows::core::Error::from_thread());
        }
        if ConnectNamedPipe(pipe, None).is_err() && GetLastError() != ERROR_PIPE_CONNECTED {
            // Quien llamaba ya se ha ido: se sigue, y la lectura fallará.
        }
        Ok(pipe.0 as isize)
    }
}

fn attend(pipe: isize, heard: &dyn Fn(Heard)) {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    // SAFETY: El identificador es de este hilo, que lo cierra al soltar `file`.
    let mut file = unsafe { std::fs::File::from_raw_handle(pipe as _) };
    let Some(text) = read(&mut file) else { return };
    // SAFETY: Los identificadores son locales y se cierran aquí.
    unsafe {
        let mut process = 0;
        if GetNamedPipeClientProcessId(handle(pipe), &mut process).is_err() {
            return;
        }
        let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, process) else {
            return;
        };
        if let Ok(ready) = CreateEventW(None, true, false, None) {
            let answer = Arc::new(Answer {
                text: Mutex::default(),
                ready: ready.0 as isize,
            });
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            heard(Heard::Asked(Caller {
                id,
                text,
                answer: Arc::clone(&answer),
            }));
            let which = WaitForMultipleObjects(&[ready, process], false, INFINITE);
            if which.0 == 0 {
                let _ = file.write_all(lock(&answer.text).as_bytes());
                let _ = file.flush();
            } else {
                heard(Heard::Gone(id));
            }
        }
        let _ = CloseHandle(process);
    }
}

fn read(file: &mut std::fs::File) -> Option<String> {
    let mut length = [0; 4];
    file.read_exact(&mut length).ok()?;
    let length = Some(u32::from_le_bytes(length)).filter(|&length| length <= MAX_LENGTH)?;
    let mut bytes = vec![0; length as usize];
    file.read_exact(&mut bytes).ok()?;
    String::from_utf8(bytes).ok()
}

fn handle(raw: isize) -> HANDLE {
    HANDLE(raw as _)
}

fn lock(text: &Mutex<String>) -> std::sync::MutexGuard<'_, String> {
    text.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_and_says_nothing_if_dropped() {
        let name = format!("Blazon.Prueba.{}", std::process::id());
        serve(&name, |heard| {
            if let Heard::Asked(caller) = heard
                && caller.text != "calla"
            {
                let text = format!("{} y cuarto", caller.text);
                caller.answer(text);
            }
        });
        let ask = |text: &str| {
            for _ in 0..50 {
                if let Ok(answer) = call(&name, text.as_bytes()) {
                    return String::from_utf8(answer).unwrap();
                }
                thread::sleep(Duration::from_millis(20));
            }
            panic!("nadie contesta")
        };
        assert_eq!(ask("las tres"), "las tres y cuarto");
        assert_eq!(ask("calla"), "");
        assert_eq!(ask("las dos"), "las dos y cuarto");
        assert!(call("Blazon.Nadie", b"hola").is_err());
    }
}
