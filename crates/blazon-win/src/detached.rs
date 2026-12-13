//! Procesos que no dependen de quien los abre.

use std::ffi::c_void;

use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE},
        System::Threading::{
            CreateProcessW, DETACHED_PROCESS, DeleteProcThreadAttributeList,
            EXTENDED_STARTUPINFO_PRESENT, InitializeProcThreadAttributeList,
            LPPROC_THREAD_ATTRIBUTE_LIST, OpenProcess, PROC_THREAD_ATTRIBUTE_PARENT_PROCESS,
            PROCESS_CREATE_PROCESS, PROCESS_INFORMATION, STARTUPINFOEXW, UpdateProcThreadAttribute,
        },
        UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId},
    },
    core::{HSTRING, PWSTR, Result},
};

/// Abre este mismo programa como si lo hubiera abierto Explorer: terminar el
/// árbol de procesos de Blazon no se lo lleva por delante.
pub fn spawn_self(args: &str) -> Result<()> {
    let exe = HSTRING::from(std::env::current_exe()?.as_os_str());
    let line = format!("\"{exe}\" {args}");
    let mut line: Vec<u16> = line.encode_utf16().chain([0]).collect();
    // SAFETY: Los identificadores se cierran aquí, y la lista de atributos y lo
    // que señala viven hasta después de crear el proceso.
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(GetShellWindow(), Some(&mut pid));
        let parent = OpenProcess(PROCESS_CREATE_PROCESS, false, pid)?;
        let mut size = 0;
        // La primera llamada falla siempre: solo dice cuánto ocupa.
        let _ = InitializeProcThreadAttributeList(None, 1, None, &mut size);
        let mut memory = vec![0usize; size.div_ceil(size_of::<usize>())];
        let list = LPPROC_THREAD_ATTRIBUTE_LIST(memory.as_mut_ptr().cast::<c_void>());
        let created = InitializeProcThreadAttributeList(Some(list), 1, None, &mut size)
            .and_then(|()| {
                UpdateProcThreadAttribute(
                    list,
                    0,
                    PROC_THREAD_ATTRIBUTE_PARENT_PROCESS as usize,
                    Some((&raw const parent).cast()),
                    size_of::<HANDLE>(),
                    None,
                    None,
                )
            })
            .and_then(|()| {
                let mut startup = STARTUPINFOEXW::default();
                startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
                startup.lpAttributeList = list;
                let mut process = PROCESS_INFORMATION::default();
                let created = CreateProcessW(
                    &exe,
                    Some(PWSTR(line.as_mut_ptr())),
                    None,
                    None,
                    false,
                    EXTENDED_STARTUPINFO_PRESENT | DETACHED_PROCESS,
                    None,
                    None,
                    &startup.StartupInfo,
                    &mut process,
                );
                DeleteProcThreadAttributeList(list);
                created.map(|()| process)
            });
        let _ = CloseHandle(parent);
        let process = created?;
        let _ = CloseHandle(process.hThread);
        let _ = CloseHandle(process.hProcess);
    }
    Ok(())
}
