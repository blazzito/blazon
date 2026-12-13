//! Aspecto elegido en Windows: fondo de pantalla, acento y modo claro.

use std::path::{Path, PathBuf};

use blazon_core::color::Rgb;
use windows::{
    Win32::{
        Foundation::GENERIC_READ,
        Graphics::Imaging::{
            CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGR, GUID_WICPixelFormat32bppPBGRA,
            IWICBitmapSource, IWICImagingFactory, WICBitmapDitherTypeNone,
            WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
            WICDecodeMetadataCacheOnDemand, WICRect,
        },
        System::{
            Com::{CLSCTX_ALL, CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IStream},
            Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
        },
        UI::Shell::{DesktopWallpaper, IDesktopWallpaper},
    },
    core::{GUID, HSTRING, Interface, PCWSTR, PWSTR, Result, w},
};

use crate::{apps::Icon, signal::Signal};

const PERSONALIZE: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
/// Lado de la miniatura de la que se saca el color.
const SAMPLE: u32 = 64;

pub enum Wallpaper {
    Image(PathBuf),
    Color(Rgb),
}

/// Modo claro para la barra y el menú Inicio.
pub fn is_light() -> bool {
    number(PERSONALIZE, w!("SystemUsesLightTheme")).unwrap_or(0) != 0
}

/// "Efectos de transparencia", en Personalización > Colores.
pub fn has_transparency() -> bool {
    number(PERSONALIZE, w!("EnableTransparency")).unwrap_or(1) != 0
}

pub fn accent() -> Rgb {
    let value = number(w!(r"Software\Microsoft\Windows\DWM"), w!("AccentColor"));
    // Azul predeterminado de Windows.
    from_bgr(value.unwrap_or(0x00D4_7800))
}

/// Fondo del monitor principal.
pub fn wallpaper() -> Option<Wallpaper> {
    // SAFETY: COM está iniciado en este hilo; las cadenas se liberan al copiarlas.
    unsafe {
        let desktop: IDesktopWallpaper =
            CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL).ok()?;
        let monitor = desktop.GetMonitorDevicePathAt(0).ok()?;
        let path = desktop
            .GetWallpaper(PCWSTR(monitor.0))
            .map(|path| take(path));
        CoTaskMemFree(Some(monitor.0.cast()));
        match path {
            Ok(path) if !path.is_empty() => Some(Wallpaper::Image(path.into())),
            _ => Some(Wallpaper::Color(from_bgr(
                desktop.GetBackgroundColor().ok()?.0,
            ))),
        }
    }
}

/// Miniatura de una imagen, deformada: solo interesan sus colores.
pub fn sample(image: &Path) -> Result<Vec<Rgb>> {
    // SAFETY: COM está iniciado en este hilo.
    let pixels = unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let frame = factory
            .CreateDecoderFromFilename(
                &HSTRING::from(image.as_os_str()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )?
            .GetFrame(0)?;
        shrink(
            &factory,
            &frame.cast()?,
            SAMPLE,
            &GUID_WICPixelFormat32bppBGR,
        )?
    };
    Ok(pixels
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&[b, g, r, _]| Rgb::from_bytes(r, g, b))
        .collect())
}

/// Parte central de una imagen, cuadrada.
pub(crate) fn thumbnail(image: &IStream, side: u32) -> Result<Icon> {
    // SAFETY: COM está iniciado en este hilo.
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let frame = factory
            .CreateDecoderFromStream(image, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?
            .GetFrame(0)?;
        let (mut width, mut height) = (0, 0);
        frame.GetSize(&mut width, &mut height)?;
        let square = width.min(height) as i32;
        let center = factory.CreateBitmapClipper()?;
        center.Initialize(
            &frame,
            &WICRect {
                X: (width as i32 - square) / 2,
                Y: (height as i32 - square) / 2,
                Width: square,
                Height: square,
            },
        )?;
        let format = GUID_WICPixelFormat32bppPBGRA;
        let pixels = shrink(&factory, &center.cast()?, side, &format)?;
        Ok(Icon { size: side, pixels })
    }
}

/// # Safety
/// `image` debe ser de `factory`.
unsafe fn shrink(
    factory: &IWICImagingFactory,
    image: &IWICBitmapSource,
    side: u32,
    format: &GUID,
) -> Result<Vec<u8>> {
    let mut pixels = vec![0u8; (side * side * 4) as usize];
    // SAFETY: El búfer tiene el tamaño pedido.
    unsafe {
        let small = factory.CreateBitmapScaler()?;
        small.Initialize(image, side, side, WICBitmapInterpolationModeFant)?;
        let plain = factory.CreateFormatConverter()?;
        plain.Initialize(
            &small,
            format,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        plain.CopyPixels(std::ptr::null(), side * 4, &mut pixels)?;
    }
    Ok(pixels)
}

/// Avisa cuando cambia el fondo. El resto llega como mensajes de Windows.
pub fn watch_wallpaper(signal: Signal) {
    crate::signal::watch_registry(w!(r"Control Panel\Desktop"), signal);
}

fn from_bgr(value: u32) -> Rgb {
    let [r, g, b, _] = value.to_le_bytes();
    Rgb::from_bytes(r, g, b)
}

/// Copia una cadena de COM y la libera.
unsafe fn take(text: PWSTR) -> String {
    // SAFETY: Quien llama entrega una cadena válida que ya no usará.
    unsafe {
        let copy = text.to_string().unwrap_or_default();
        CoTaskMemFree(Some(text.0.cast()));
        copy
    }
}

fn number(key: PCWSTR, name: PCWSTR) -> Option<u32> {
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: `value` es local y `size`, su tamaño.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut size),
        )
    }
    .ok()
    .ok()?;
    Some(value)
}
