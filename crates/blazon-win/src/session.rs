//! Bloquear, cerrar sesión, suspender, reiniciar y apagar.
//!
//! Ninguna acción fuerza el cierre: las aplicaciones con cambios sin guardar
//! pueden detenerla, igual que desde el menú Inicio.

use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, LUID},
        Security::{
            AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW,
            SE_PRIVILEGE_ENABLED, SE_SHUTDOWN_NAME, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES,
            TOKEN_QUERY,
        },
        System::{
            Power::SetSuspendState,
            Shutdown::{
                EWX_LOGOFF, EWX_POWEROFF, EWX_REBOOT, EXIT_WINDOWS_FLAGS, ExitWindowsEx,
                LockWorkStation, SHTDN_REASON_FLAG_PLANNED,
            },
            Threading::{GetCurrentProcess, OpenProcessToken},
        },
    },
    core::{PCWSTR, Result},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionAction {
    Lock,
    SignOut,
    Sleep,
    Restart,
    ShutDown,
}

impl SessionAction {
    pub fn run(self) -> Result<()> {
        // SAFETY: Llamadas sin punteros.
        unsafe {
            match self {
                Self::Lock => LockWorkStation(),
                Self::SignOut => exit(EWX_LOGOFF),
                Self::Sleep => {
                    allow_shutdown()?;
                    if SetSuspendState(false, false, false) {
                        Ok(())
                    } else {
                        Err(windows::core::Error::from_thread())
                    }
                }
                Self::Restart => {
                    allow_shutdown()?;
                    exit(EWX_REBOOT)
                }
                Self::ShutDown => {
                    allow_shutdown()?;
                    exit(EWX_POWEROFF)
                }
            }
        }
    }
}

fn exit(how: EXIT_WINDOWS_FLAGS) -> Result<()> {
    // SAFETY: Llamada sin punteros.
    unsafe { ExitWindowsEx(how, SHTDN_REASON_FLAG_PLANNED) }
}

/// El permiso existe en cualquier sesión, pero viene desactivado.
fn allow_shutdown() -> Result<()> {
    let mut token = HANDLE::default();
    let mut id = LUID::default();
    // SAFETY: Estructuras locales; el token se cierra al terminar.
    unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        )?;
        let adjusted =
            LookupPrivilegeValueW(PCWSTR::null(), SE_SHUTDOWN_NAME, &mut id).and_then(|()| {
                let privileges = TOKEN_PRIVILEGES {
                    PrivilegeCount: 1,
                    Privileges: [LUID_AND_ATTRIBUTES {
                        Luid: id,
                        Attributes: SE_PRIVILEGE_ENABLED,
                    }],
                };
                AdjustTokenPrivileges(token, false, Some(&privileges), 0, None, None)
            });
        let _ = CloseHandle(token);
        adjusted
    }
}
