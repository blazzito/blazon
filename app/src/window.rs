//! Ventanas de Blazon: sin marco y con transparencia propia.

use std::cell::Cell;

use anyhow::Result;
use blazon_core::Rect;
use windows::{
    Win32::{
        Foundation::{HINSTANCE, HWND, POINT, RECT},
        Graphics::Gdi::{CreateRectRgn, SetWindowRgn},
        UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, GWL_EXSTYLE, GetCursorPos, GetWindowLongPtrW,
            GetWindowRect, HWND_BOTTOM, HWND_NOTOPMOST, HWND_TOPMOST, SW_HIDE, SW_SHOW,
            SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
            SetForegroundWindow, SetWindowPos, ShowWindow, WINDOW_EX_STYLE, WINDOW_STYLE,
            WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
            WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_MINIMIZEBOX, WS_POPUP,
            WS_SYSMENU,
        },
    },
    core::{PCWSTR, w},
};

thread_local! {
    static LAYERING: Cell<bool> = const { Cell::new(false) };
}

/// Es Blazon quien está cambiando de capa una ventana, y no Windows al
/// activarla. `SetWindowPos` avisa a la ventana antes de volver.
pub fn is_layering() -> bool {
    LAYERING.get()
}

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

    /// Como la de cualquier programa: sale en la barra y en Alt+Tab.
    pub fn independent(instance: HINSTANCE, class: PCWSTR, rect: Rect) -> Result<Self> {
        Self::with_style(
            instance,
            class,
            rect,
            WS_EX_APPWINDOW | WS_EX_NOREDIRECTIONBITMAP,
            WS_POPUP | WS_SYSMENU | WS_MINIMIZEBOX,
        )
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
        let extra = WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | extra;
        Self::with_style(instance, class, rect, extra, WS_POPUP)
    }

    fn with_style(
        instance: HINSTANCE,
        class: PCWSTR,
        rect: Rect,
        extra: WINDOW_EX_STYLE,
        style: WINDOW_STYLE,
    ) -> Result<Self> {
        // SAFETY: La clase se registró al arrancar.
        Ok(Self(unsafe {
            CreateWindowExW(
                extra,
                class,
                w!("Blazon"),
                style,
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

    pub fn hide(&self) {
        // SAFETY: Ventana propia.
        unsafe {
            let _ = ShowWindow(self.0, SW_HIDE);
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

    /// Solo existe en esa parte, en sus coordenadas: en el resto, el ratón es
    /// de lo que haya debajo.
    pub fn set_shape(&self, part: Rect) {
        // SAFETY: Ventana propia; Windows se queda con la región.
        unsafe {
            let region = CreateRectRgn(part.left, part.top, part.right, part.bottom);
            SetWindowRgn(self.0, Some(region), false);
        }
    }

    /// Por encima de todo, o detrás de las demás ventanas.
    pub fn set_on_top(&self, on_top: bool) -> Result<()> {
        let place = |order| {
            let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
            LAYERING.set(true);
            // SAFETY: Ventana propia.
            let placed = unsafe { SetWindowPos(self.0, Some(order), 0, 0, 0, 0, keep) };
            LAYERING.set(false);
            placed
        };
        if !on_top {
            // Si va directa al fondo, Windows puede ignorar después que se le
            // pida volver arriba, aunque diga que lo ha hecho.
            place(HWND_NOTOPMOST)?;
            return Ok(place(HWND_BOTTOM)?);
        }
        place(HWND_TOPMOST)?;
        if !self.is_topmost() {
            place(HWND_NOTOPMOST)?;
            place(HWND_TOPMOST)?;
        }
        Ok(())
    }

    fn is_topmost(&self) -> bool {
        // SAFETY: Ventana propia.
        let style = unsafe { GetWindowLongPtrW(self.0, GWL_EXSTYLE) } as u32;
        style & WS_EX_TOPMOST.0 != 0
    }
}

/// Dónde está una ventana en la pantalla.
pub fn area(hwnd: HWND) -> Rect {
    let mut area = RECT::default();
    // SAFETY: Estructura local; si la ventana no existe, queda vacía.
    unsafe {
        let _ = GetWindowRect(hwnd, &mut area);
    }
    Rect {
        left: area.left,
        top: area.top,
        right: area.right,
        bottom: area.bottom,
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
