//! Ventanas de Blazon: sin marco y con transparencia propia.

use anyhow::Result;
use blazon_core::Rect;
use windows::{
    Win32::{
        Foundation::{HINSTANCE, HWND, POINT},
        UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, GetCursorPos, HWND_BOTTOM, HWND_TOPMOST, SW_SHOW,
            SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
            SetForegroundWindow, SetWindowPos, ShowWindow, WINDOW_EX_STYLE, WS_EX_LAYERED,
            WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
            WS_EX_TRANSPARENT, WS_POPUP,
        },
    },
    core::{PCWSTR, w},
};

/// Se destruye al soltarla; antes hay que soltar lo que se dibuja en ella.
pub struct Window(HWND);

impl Window {
    /// `class` debe estar registrada.
    pub fn new(instance: HINSTANCE, class: PCWSTR, rect: Rect) -> Result<Self> {
        Self::create(instance, class, rect, WS_EX_NOACTIVATE)
    }

    /// Puede tener el foco y recibir el teclado.
    pub fn focusable(instance: HINSTANCE, class: PCWSTR, rect: Rect) -> Result<Self> {
        Self::create(instance, class, rect, WINDOW_EX_STYLE(0))
    }

    /// Detrás de las demás ventanas, sobre el escritorio.
    pub fn grounded(instance: HINSTANCE, class: PCWSTR, rect: Rect) -> Result<Self> {
        let window = Self::create(instance, class, rect, WS_EX_NOACTIVATE)?;
        window.set_on_top(false)?;
        Ok(window)
    }

    /// Solo decora: el ratón la atraviesa.
    pub fn ornament(instance: HINSTANCE, class: PCWSTR, rect: Rect) -> Result<Self> {
        let style = WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT;
        Self::create(instance, class, rect, style)
    }

    fn create(
        instance: HINSTANCE,
        class: PCWSTR,
        rect: Rect,
        extra: WINDOW_EX_STYLE,
    ) -> Result<Self> {
        let style = WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | extra;
        // SAFETY: La clase se registró al arrancar.
        Ok(Self(unsafe {
            CreateWindowExW(
                style,
                class,
                w!("Blazon"),
                WS_POPUP,
                rect.left,
                rect.top,
                rect.width(),
                rect.height(),
                None,
                None,
                Some(instance),
                None,
            )?
        }))
    }

    pub const fn hwnd(&self) -> HWND {
        self.0
    }

    pub fn show(&self) {
        // SAFETY: Ventana propia.
        unsafe {
            let _ = ShowWindow(self.0, SW_SHOWNOACTIVATE);
        }
    }

    /// La muestra y le da el teclado.
    pub fn focus(&self) {
        // SAFETY: Ventana propia.
        unsafe {
            let _ = ShowWindow(self.0, SW_SHOW);
            let _ = SetForegroundWindow(self.0);
        }
    }

    pub fn set_rect(&self, rect: Rect) -> Result<()> {
        // SAFETY: Ventana propia.
        unsafe {
            SetWindowPos(
                self.0,
                None,
                rect.left,
                rect.top,
                rect.width(),
                rect.height(),
                SWP_NOACTIVATE | SWP_NOZORDER,
            )?;
        }
        Ok(())
    }

    /// Por encima de todo, o detrás de las demás ventanas.
    pub fn set_on_top(&self, on_top: bool) -> Result<()> {
        let order = if on_top { HWND_TOPMOST } else { HWND_BOTTOM };
        let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        // SAFETY: Ventana propia.
        unsafe { SetWindowPos(self.0, Some(order), 0, 0, 0, 0, keep)? };
        Ok(())
    }
}

/// Puntero, en coordenadas de la pantalla.
pub fn cursor() -> (i32, i32) {
    let mut point = POINT::default();
    // SAFETY: Estructura local.
    unsafe {
        let _ = GetCursorPos(&mut point);
    }
    (point.x, point.y)
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: La ventana la creó este hilo.
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}
