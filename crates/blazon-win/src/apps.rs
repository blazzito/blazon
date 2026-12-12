//! Aplicaciones: nombre, icono, apertura y las fijadas en Windows.
//!
//! Una aplicación se identifica con algo que el shell sabe abrir: la ruta de
//! su `.exe` o `shell:AppsFolder\<AUMID>` si está en el menú Inicio.

use std::{
    env, fs,
    path::{Path, PathBuf},
};

use windows::{
    Win32::{
        Foundation::SIZE,
        Graphics::Gdi::{
            BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC,
            GetDIBits, GetObjectW, ReleaseDC,
        },
        Storage::EnhancedStorage::PKEY_AppUserModel_ID,
        System::Com::{
            CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IPersistFile, STGM_READ,
            StructuredStorage::PropVariantToStringAlloc,
        },
        UI::{
            Shell::{
                BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem,
                IShellItemImageFactory, IShellLinkW, KF_FLAG_DEFAULT,
                PropertiesSystem::IPropertyStore, SHCreateItemFromParsingName,
                SHGetKnownFolderItem, SIGDN, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
                SIIGBF_ICONONLY, ShellExecuteW, ShellLink,
            },
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{HSTRING, Interface, PCWSTR, w},
};

pub const EXPLORER: &str = r"shell:AppsFolder\Microsoft.Windows.Explorer";

/// Icono cuadrado en BGRA con alfa premultiplicado, de arriba abajo.
pub struct Icon {
    pub size: u32,
    pub pixels: Vec<u8>,
}

/// Identidad abrible de un AUMID, si está en el menú Inicio.
pub fn installed(aumid: &str) -> Option<String> {
    let app = format!(r"shell:AppsFolder\{aumid}");
    item(&app).map(|_| app)
}

/// Nombre legible para menús.
pub fn name(app: &str) -> String {
    let display = item(app).and_then(|item| display_name(&item, SIGDN_NORMALDISPLAY));
    let name = display.unwrap_or_else(|| app.rsplit('\\').next().unwrap_or(app).to_owned());
    name.strip_suffix(".exe").unwrap_or(&name).to_owned()
}

/// Lo que aparece en el menú Inicio: nombre e identidad.
pub fn all() -> Vec<(String, String)> {
    // SAFETY: Objetos COM locales.
    let items: Option<IEnumShellItems> = unsafe {
        SHGetKnownFolderItem::<IShellItem>(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)
            .and_then(|folder| folder.BindToHandler(None, &BHID_EnumItems))
            .ok()
    };
    let mut found = Vec::new();
    while let Some(items) = &items {
        let mut next = [None];
        // SAFETY: Entrega como mucho un elemento.
        let done = unsafe { items.Next(&mut next, None) }.is_err();
        let [Some(item)] = next else { break };
        if let (Some(name), Some(aumid)) = (
            display_name(&item, SIGDN_NORMALDISPLAY),
            display_name(&item, SIGDN_PARENTRELATIVEPARSING),
        ) {
            found.push((name, format!(r"shell:AppsFolder\{aumid}")));
        }
        if done {
            break;
        }
    }
    found
}

/// Abre una línea como la de Win+R: un destino y, quizá, argumentos.
pub fn run(line: &str) {
    let line = line.trim();
    let whole = line.contains("://") || Path::new(line).exists();
    let (target, arguments) = match line.strip_prefix('"').and_then(|rest| rest.split_once('"')) {
        Some(quoted) => quoted,
        None if whole => (line, ""),
        None => line.split_once(' ').unwrap_or((line, "")),
    };
    execute(target, arguments, PCWSTR::null());
}

pub fn open_as_admin(target: &str) {
    execute(target, "", w!("runas"));
}

pub fn open(target: &str) {
    execute(target, "", PCWSTR::null());
}

fn execute(target: &str, arguments: &str, verb: PCWSTR) {
    // SAFETY: Las cadenas viven durante la llamada.
    unsafe {
        ShellExecuteW(
            None,
            verb,
            &HSTRING::from(target),
            &HSTRING::from(arguments.trim()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

pub fn icon(app: &str, size: u32) -> Option<Icon> {
    let factory: IShellItemImageFactory = item(app)?.cast().ok()?;
    let wanted = SIZE {
        cx: size as i32,
        cy: size as i32,
    };
    // SAFETY: El mapa de bits y el contexto se liberan en todos los caminos.
    unsafe {
        let bitmap = factory.GetImage(wanted, SIIGBF_ICONONLY).ok()?;
        let mut shape = BITMAP::default();
        GetObjectW(
            bitmap.into(),
            size_of::<BITMAP>() as i32,
            Some((&raw mut shape).cast()),
        );
        let side = shape.bmWidth.min(shape.bmHeight).max(0) as u32;
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: side as i32,
                // Negativa: filas de arriba abajo.
                biHeight: -(side as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; (side * side * 4) as usize];
        let screen = GetDC(None);
        let lines = GetDIBits(
            screen,
            bitmap,
            0,
            side,
            Some(pixels.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, screen);
        let _ = DeleteObject(bitmap.into());
        (side > 0 && lines == side as i32).then_some(Icon { size: side, pixels })
    }
}

/// Aplicaciones de escritorio fijadas en la barra de Windows.
pub fn windows_pins() -> Vec<String> {
    let folder = PathBuf::from(env::var_os("APPDATA").unwrap_or_default())
        .join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar");
    let mut links: Vec<PathBuf> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension().is_some_and(|extension| extension == "lnk"))
        .collect();
    links.sort();
    links.iter().filter_map(|link| link_target(link)).collect()
}

fn display_name(item: &IShellItem, kind: SIGDN) -> Option<String> {
    // SAFETY: La cadena devuelta se copia y se libera aquí.
    unsafe {
        let text = item.GetDisplayName(kind).ok()?;
        let copy = text.to_string().ok();
        CoTaskMemFree(Some(text.0.cast()));
        copy
    }
}

fn link_target(file: &Path) -> Option<String> {
    // SAFETY: Objetos COM locales y un búfer local.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>()
            .ok()?
            .Load(&HSTRING::from(file.as_os_str()), STGM_READ)
            .ok()?;
        if let Some(app) = link
            .cast::<IPropertyStore>()
            .ok()
            .and_then(|store| aumid(&store))
            .and_then(|aumid| installed(&aumid))
        {
            return Some(app);
        }
        let mut buffer = [0u16; 1024];
        link.GetPath(&mut buffer, std::ptr::null_mut(), 0).ok()?;
        let length = buffer.iter().position(|&unit| unit == 0)?;
        let path = String::from_utf16_lossy(&buffer[..length]);
        if path.is_empty() {
            // El Explorador se fija con un enlace sin destino.
            return (file.file_stem()?.to_str()? == "File Explorer").then(|| EXPLORER.to_owned());
        }
        Some(path)
    }
}

pub(crate) fn aumid(store: &IPropertyStore) -> Option<String> {
    // SAFETY: La cadena devuelta se copia y se libera aquí.
    unsafe {
        let value = store.GetValue(&PKEY_AppUserModel_ID).ok()?;
        let text = PropVariantToStringAlloc(&value).ok()?;
        let copy = text.to_string().ok();
        CoTaskMemFree(Some(text.0.cast()));
        copy.filter(|aumid| !aumid.is_empty())
    }
}

fn item(app: &str) -> Option<IShellItem> {
    // SAFETY: La cadena vive durante la llamada.
    unsafe { SHCreateItemFromParsingName(&HSTRING::from(app), None).ok() }
}
