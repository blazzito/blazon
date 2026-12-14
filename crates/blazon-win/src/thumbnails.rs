//! Miniaturas en vivo de otras ventanas. Las pinta Windows sobre la nuestra,
//! así que no hay que copiar ni guardar ninguna imagen.

use blazon_core::Rect;
use windows::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Dwm::{
        DWM_THUMBNAIL_PROPERTIES, DWM_TNP_RECTDESTINATION, DWM_TNP_RECTSOURCE, DWM_TNP_VISIBLE,
        DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail,
        DwmUpdateThumbnailProperties,
    },
};

pub struct Thumbnail(isize);

impl Thumbnail {
    /// `owner` es la ventana donde se verá: las últimas quedan encima.
    pub fn new(owner: HWND, source: HWND) -> Option<Self> {
        // SAFETY: Windows comprueba las dos ventanas; se suelta en `Drop`.
        unsafe { DwmRegisterThumbnail(owner, source) }
            .ok()
            .map(Self)
    }

    /// Lo que mide la ventana, o lo que Windows guarda de ella si está
    /// minimizada.
    pub fn size(&self) -> (i32, i32) {
        // SAFETY: La miniatura sigue registrada mientras exista `self`.
        let size = unsafe { DwmQueryThumbnailSourceSize(self.0) }.unwrap_or_default();
        (size.cx, size.cy)
    }

    pub fn hide(&self) {
        let properties = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_VISIBLE,
            ..Default::default()
        };
        // SAFETY: Igual que en `size`.
        unsafe {
            let _ = DwmUpdateThumbnailProperties(self.0, &properties);
        }
    }

    /// La coloca en `place`, sin salirse de `limits`. Las dos son zonas de la
    /// ventana donde se ve.
    pub fn show(&self, place: Rect, limits: Rect) {
        let visible = RECT {
            left: place.left.max(limits.left),
            top: place.top.max(limits.top),
            right: place.right.min(limits.right),
            bottom: place.bottom.min(limits.bottom),
        };
        let shown = visible.left < visible.right && visible.top < visible.bottom;
        // SAFETY: La miniatura sigue registrada mientras exista `self`.
        unsafe {
            let size = DwmQueryThumbnailSourceSize(self.0).unwrap_or_default();
            let across = |x: i32| (x - place.left) * size.cx / place.width().max(1);
            let down = |y: i32| (y - place.top) * size.cy / place.height().max(1);
            let properties = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_VISIBLE | DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE,
                rcDestination: visible,
                rcSource: RECT {
                    left: across(visible.left),
                    top: down(visible.top),
                    right: across(visible.right),
                    bottom: down(visible.bottom),
                },
                fVisible: shown.into(),
                ..Default::default()
            };
            // Falla si la ventana se ha cerrado: entonces no hay nada que ver.
            let _ = DwmUpdateThumbnailProperties(self.0, &properties);
        }
    }
}

impl Drop for Thumbnail {
    fn drop(&mut self) {
        // SAFETY: La registró `new`.
        unsafe {
            let _ = DwmUnregisterThumbnail(self.0);
        }
    }
}
