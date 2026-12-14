//! Arrastrar archivos entre Blazon y los demás programas.
//!
//! Lo que se suelta en un grupo y viene de fuera lo recibe la carpeta
//! Escritorio, igual que si se soltara en el de Windows: es él quien copia,
//! mueve o pregunta. Lo que ya estaba en el escritorio solo cambia de grupo, y
//! nadie toca el archivo.

use std::cell::{Cell, RefCell};

use windows::{
    Win32::{
        Foundation::{HWND, POINT, POINTL},
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, DVASPECT_CONTENT, FORMATETC,
                IDataObject, TYMED_HGLOBAL,
            },
            Ole::{
                CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE,
                DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl, RegisterDragDrop, ReleaseStgMedium,
                RevokeDragDrop,
            },
            SystemServices::MODIFIERKEYS_FLAGS,
        },
        UI::{
            Input::KeyboardAndMouse::ReleaseCapture,
            Shell::{
                BHID_DataObject, CLSID_DragDropHelper, Common::ITEMIDLIST, DragQueryFileW, HDROP,
                IDropTargetHelper, SHCreateShellItemArrayFromIDLists, SHDoDragDrop,
                SHGetDesktopFolder, SHParseDisplayName,
            },
        },
    },
    core::{HSTRING, Ref, Result, implement},
};

/// Lo que se ha soltado en una ventana.
#[derive(Clone, Debug)]
pub struct Dropped {
    pub window: HWND,
    /// Nombres de archivo. `None` si es lo que arrastraba Blazon.
    pub names: Option<Vec<String>>,
}

thread_local! {
    /// Lo que se arrastra ha salido de aquí.
    static OWN: Cell<bool> = const { Cell::new(false) };
    static DROPPED: RefCell<Vec<Dropped>> = const { RefCell::new(Vec::new()) };
}

/// Saca lo que se ha soltado desde la última vez.
pub fn take() -> Vec<Dropped> {
    DROPPED.take()
}

/// Una ventana donde se pueden soltar cosas, hasta que esto se suelta.
pub struct Door(HWND);

impl Door {
    /// `window` debe ser de este hilo, con OLE iniciado. Tras soltar algo se
    /// llama a `notify`, y espera en [`take`].
    pub fn open(window: HWND, notify: fn()) -> Result<Self> {
        let target: IDropTarget = Target {
            window,
            notify,
            desktop: RefCell::new(None),
            // SAFETY: Objeto COM local. Sin él solo falta la imagen que
            // acompaña al puntero.
            picture: unsafe { CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER) }
                .ok(),
        }
        .into();
        // SAFETY: Lo garantiza quien llama; `Drop` lo retira.
        unsafe { RegisterDragDrop(window, &target)? };
        Ok(Self(window))
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        // SAFETY: La registró `open`.
        unsafe {
            let _ = RevokeDragDrop(self.0);
        }
    }
}

/// Arrastra esos elementos hasta que se suelta el botón. Mientras tanto Windows
/// atiende los mensajes.
pub fn start(window: HWND, paths: &[String]) -> Result<()> {
    let mut ids: Vec<*const ITEMIDLIST> = Vec::new();
    // SAFETY: Los identificadores se liberan al salir; el resto son objetos COM
    // locales.
    unsafe {
        for path in paths {
            let mut id = std::ptr::null_mut();
            if SHParseDisplayName(&HSTRING::from(path.as_str()), None, &mut id, 0, None).is_ok() {
                ids.push(id);
            }
        }
        let array = if ids.is_empty() {
            Err(windows::core::Error::empty())
        } else {
            SHCreateShellItemArrayFromIDLists(&ids)
        };
        for id in ids {
            CoTaskMemFree(Some(id.cast()));
        }
        let data: IDataObject = array?.BindToHandler(None, &BHID_DataObject)?;
        let _ = ReleaseCapture();
        OWN.set(true);
        let allowed = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
        let done = SHDoDragDrop(Some(window), &data, None, allowed);
        OWN.set(false);
        done.map(|_| ())
    }
}

#[implement(IDropTarget)]
struct Target {
    window: HWND,
    notify: fn(),
    /// La carpeta Escritorio, mientras pasa por encima algo de fuera.
    desktop: RefCell<Option<IDropTarget>>,
    picture: Option<IDropTargetHelper>,
}

impl Target {
    fn desktop(&self) -> Option<IDropTarget> {
        self.desktop.borrow().clone()
    }
}

// Los punteros que llegan en estas llamadas los garantiza OLE.
impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        // SAFETY: Objetos COM vivos durante la llamada.
        unsafe {
            if OWN.get() {
                *effect = DROPEFFECT_MOVE;
            } else {
                let desktop: Result<IDropTarget> =
                    SHGetDesktopFolder().and_then(|folder| folder.CreateViewObject(self.window));
                match desktop {
                    Ok(desktop) => {
                        desktop.DragEnter(data.as_ref(), keys, *at, effect)?;
                        *self.desktop.borrow_mut() = Some(desktop);
                    }
                    Err(_) => *effect = DROPEFFECT_NONE,
                }
            }
            if let (Some(picture), Some(data)) = (&self.picture, data.as_ref()) {
                let _ = picture.DragEnter(self.window, data, &point(at), *effect);
            }
        }
        Ok(())
    }

    fn DragOver(
        &self,
        keys: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        // SAFETY: Igual que en `DragEnter`.
        unsafe {
            if OWN.get() {
                *effect = DROPEFFECT_MOVE;
            } else if let Some(desktop) = self.desktop() {
                desktop.DragOver(keys, *at, effect)?;
            } else {
                *effect = DROPEFFECT_NONE;
            }
            if let Some(picture) = &self.picture {
                let _ = picture.DragOver(&point(at), *effect);
            }
        }
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        // SAFETY: Igual que en `DragEnter`.
        unsafe {
            if let Some(picture) = &self.picture {
                let _ = picture.DragLeave();
            }
            let desktop = self.desktop.borrow_mut().take();
            desktop.map_or(Ok(()), |desktop| desktop.DragLeave())
        }
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        // SAFETY: Igual que en `DragEnter`.
        unsafe {
            if let (Some(picture), Some(data)) = (&self.picture, data.as_ref()) {
                let _ = picture.Drop(data, &point(at), *effect);
            }
            let desktop = self.desktop.borrow_mut().take();
            let names = if OWN.get() {
                // Con cualquier otro efecto, el origen podría dar el archivo
                // por movido y borrarlo.
                *effect = DROPEFFECT_NONE;
                None
            } else {
                let names = data.as_ref().and_then(|data| names(data).ok());
                let Some(desktop) = desktop else {
                    *effect = DROPEFFECT_NONE;
                    return Ok(());
                };
                desktop.Drop(data.as_ref(), keys, *at, effect)?;
                Some(names.unwrap_or_default())
            };
            DROPPED.with_borrow_mut(|dropped| {
                dropped.push(Dropped {
                    window: self.window,
                    names,
                });
            });
        }
        (self.notify)();
        Ok(())
    }
}

const fn point(at: &POINTL) -> POINT {
    POINT { x: at.x, y: at.y }
}

/// Los nombres de los archivos que lleva, sin su carpeta.
///
/// # Safety
/// `data` debe estar vivo.
unsafe fn names(data: &IDataObject) -> Result<Vec<String>> {
    let format = FORMATETC {
        cfFormat: CF_HDROP.0,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    };
    // SAFETY: Lo garantiza quien llama; el bloque es de ese formato y se libera
    // aquí.
    unsafe {
        let mut medium = data.GetData(&format)?;
        let files = HDROP(medium.u.hGlobal.0);
        let count = DragQueryFileW(files, u32::MAX, None);
        let mut names = Vec::new();
        for index in 0..count {
            let mut path = vec![0; DragQueryFileW(files, index, None) as usize + 1];
            let length = DragQueryFileW(files, index, Some(&mut path)) as usize;
            let path = String::from_utf16_lossy(&path[..length]);
            let name = path.trim_end_matches('\\').rsplit('\\').next();
            names.extend(name.map(str::to_owned));
        }
        ReleaseStgMedium(&mut medium);
        Ok(names)
    }
}
