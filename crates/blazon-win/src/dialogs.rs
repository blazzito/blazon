//! Los diálogos de Windows para elegir un archivo.
//!
//! Esperan al usuario: se usan desde un hilo aparte, con COM iniciado.

use std::path::PathBuf;

use windows::{
    Win32::{
        Foundation::HWND,
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree},
        UI::Shell::{
            Common::COMDLG_FILTERSPEC, FOS_FORCEFILESYSTEM, FileOpenDialog, FileSaveDialog,
            IFileDialog, SIGDN_FILESYSPATH,
        },
    },
    core::{HSTRING, PCWSTR, Result, w},
};

/// Qué archivo se busca.
pub struct Filter<'a> {
    /// Cómo se llama esta clase de archivos.
    pub name: &'a str,
    /// Sin el punto.
    pub extension: &'a str,
}

/// `None` si se cancela.
pub fn open(owner: HWND, filter: &Filter) -> Option<PathBuf> {
    // SAFETY: Creación de un objeto COM en este hilo.
    let dialog = unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) };
    ask(&dialog.ok()?, owner, filter, "").ok()
}

/// Dónde guardar, con un nombre propuesto. Windows pregunta si ya existe.
pub fn save(owner: HWND, filter: &Filter, name: &str) -> Option<PathBuf> {
    // SAFETY: Igual que en `open`.
    let dialog = unsafe { CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER) };
    ask(&dialog.ok()?, owner, filter, name).ok()
}

fn ask(dialog: &IFileDialog, owner: HWND, filter: &Filter, name: &str) -> Result<PathBuf> {
    let pattern = HSTRING::from(format!("*.{}", filter.extension));
    let (title, extension) = (HSTRING::from(filter.name), HSTRING::from(filter.extension));
    // SAFETY: Los textos viven hasta el final; la ruta se libera al copiarla.
    unsafe {
        dialog.SetFileTypes(&[
            COMDLG_FILTERSPEC {
                pszName: PCWSTR(title.as_ptr()),
                pszSpec: PCWSTR(pattern.as_ptr()),
            },
            COMDLG_FILTERSPEC {
                pszName: w!("Todos los archivos"),
                pszSpec: w!("*.*"),
            },
        ])?;
        dialog.SetDefaultExtension(&extension)?;
        dialog.SetOptions(dialog.GetOptions()? | FOS_FORCEFILESYSTEM)?;
        if !name.is_empty() {
            dialog.SetFileName(&HSTRING::from(name))?;
        }
        dialog.Show(Some(owner))?;
        let path = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let text = path.to_string();
        CoTaskMemFree(Some(path.as_ptr().cast()));
        Ok(text?.into())
    }
}
