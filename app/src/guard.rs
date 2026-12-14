//! Guardián: un segundo `blazon.exe`, mínimo, que espera a que termine el
//! shell, sea como sea, y devuelve a Windows lo que Blazon había tomado. Si el
//! shell se queda colgado, lo termina él.

use std::{os::windows::process::CommandExt, process::Command};

use anyhow::Result;
use blazon_win::{appbar, desktop_icons, detached, frames, taskbar};
use windows::Win32::{
    Foundation::{CloseHandle, WAIT_TIMEOUT},
    System::Threading::{
        CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS, OpenProcess, PROCESS_SYNCHRONIZE,
        PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
    },
    UI::WindowsAndMessaging::{FindWindowW, IsHungAppWindow},
};

use crate::{CONTROLLER_CLASS, log};

pub const FLAG: &str = "--guard";
const CHECK_MS: u32 = 10_000;
const HUNG_CHECKS: u32 = 3;

pub fn spawn() -> Result<()> {
    let args = format!("{FLAG} {}", std::process::id());
    if let Err(error) = detached::spawn_self(&args) {
        // Sin Explorer a quien colgárselo, al menos como hijo.
        log(&format!("guardián sin desligar: {error}"));
        Command::new(std::env::current_exe()?)
            .args(args.split(' '))
            .creation_flags(DETACHED_PROCESS.0 | CREATE_NEW_PROCESS_GROUP.0)
            .spawn()?;
    }
    Ok(())
}

pub fn run(pid: u32) {
    // SAFETY: El identificador se cierra aquí mismo. Si el shell ya terminó,
    // no se puede abrir y se pasa directamente a restaurar.
    unsafe {
        if let Ok(shell) = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, false, pid) {
            let mut hung = 0;
            while WaitForSingleObject(shell, CHECK_MS) == WAIT_TIMEOUT {
                hung = if is_hung() { hung + 1 } else { 0 };
                if hung == HUNG_CHECKS {
                    log("el shell no responde: se termina");
                    let _ = TerminateProcess(shell, 1);
                }
            }
            let _ = CloseHandle(shell);
        }
    }
    restore();
}

/// Libera el espacio reservado y devuelve a Windows la barra, las ventanas y los
/// iconos del escritorio.
pub fn restore() {
    appbar::purge_dead();
    frames::restore_all();
    desktop_icons::restore();
    taskbar::restore();
}

fn is_hung() -> bool {
    // SAFETY: Consultas de solo lectura.
    unsafe {
        FindWindowW(CONTROLLER_CLASS, None)
            .is_ok_and(|controller| IsHungAppWindow(controller).as_bool())
    }
}
