//! Dibujo con Direct2D sobre superficies de DirectComposition.
//!
//! Cada ventana tiene una sola superficie de su tamaño exacto, sin cadena de
//! intercambio: el compositor conserva el último dibujo y no hay que repetirlo.
//!
//! Se dibuja con WARP, el rasterizador por software de Windows. Cargar el
//! controlador de la gráfica en el proceso costaba, en una RTX 4070, unos
//! 50 MB y un hilo suyo que despertaba sin parar; con WARP son 6 MB y reposo
//! absoluto. Mover y mezclar las superficies lo sigue haciendo la GPU, desde
//! el compositor.

mod light;

use std::{cell::RefCell, collections::HashMap};

use anyhow::{Context, Result};
use blazon_config::Style;
use blazon_core::{Rect, color::Rgb, tilt::Tilt};
use blazon_win::apps;
use windows::{
    Win32::{
        Foundation::{HMODULE, HWND, POINT},
        Graphics::{
            Direct2D::{
                Common::{
                    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F,
                    D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT,
                },
                D2D1_ANTIALIAS_MODE_ALIASED, D2D1_BITMAP_PROPERTIES1, D2D1_DRAW_TEXT_OPTIONS_NONE,
                D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_FACTORY_TYPE_SINGLE_THREADED,
                D2D1_GAMMA_2_2, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_ROUNDED_RECT,
                D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory, ID2D1Bitmap1, ID2D1Device,
                ID2D1DeviceContext, ID2D1Factory1, ID2D1RenderTarget, ID2D1SolidColorBrush,
            },
            Direct3D::D3D_DRIVER_TYPE_WARP,
            Direct3D11::{
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS, D3D11_SDK_VERSION,
                D3D11CreateDevice,
            },
            DirectComposition::{
                DCompositionCreateDevice2, IDCompositionAnimation, IDCompositionClip,
                IDCompositionDesktopDevice, IDCompositionSurface, IDCompositionTarget,
                IDCompositionVisual2,
            },
            DirectWrite::{
                DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE,
                DWRITE_FONT_STYLE_ITALIC, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
                DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_HIT_TEST_METRICS,
                DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_METRICS, DWRITE_TRIMMING,
                DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
                DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout,
            },
            Dxgi::{
                Common::{DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM},
                IDXGIDevice,
            },
        },
    },
    core::{BOOL, HSTRING, Interface, PCWSTR, w},
};
use windows_numerics::{Matrix3x2, Matrix4x4, Vector2};

pub use light::{Arc, Drawing, Light};

use crate::icons::{Icons, Lookup};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Font {
    Strong,
    Small,
    Symbols,
    Badge,
    /// Número del indicador de volumen.
    Huge,
    // Alineados a la izquierda, con puntos suspensivos si no caben.
    Input,
    Row,
    Hint,
    /// Título de una tarjeta.
    Heading,
    /// Porcentaje de un control.
    Number,
    /// Hora de un widget.
    Time,
    /// Texto de varias líneas, que empieza arriba.
    Note,
    // Con la letra de los números grandes.
    /// Hora de un widget sin caja.
    Banner,
    /// Hora sobre un dibujo.
    Poster,
    /// Hora dentro de un anillo.
    Dial,
    /// Número dentro de un indicador.
    Reading,
    // Centrados, con puntos suspensivos si no caben.
    Name,
    Caption,
    /// Opción de los ajustes.
    Choice,
    /// Nombre bajo un icono del escritorio: en dos líneas, desde arriba.
    Tile,
}

/// Una letra cualquiera, para enseñarla.
#[derive(Clone, Debug, PartialEq)]
pub struct Family {
    pub name: String,
    /// De 100 a 900.
    pub weight: i32,
    pub italic: bool,
}

impl Font {
    const fn size(self) -> f32 {
        match self {
            Self::Strong => 13.0,
            Self::Small => 11.0,
            Self::Badge => 10.0,
            Self::Symbols => 16.0,
            Self::Input => 18.0,
            Self::Row => 14.0,
            Self::Hint | Self::Heading => 12.0,
            Self::Number => 15.0,
            Self::Huge => 30.0,
            Self::Time => 56.0,
            Self::Note => 14.0,
            Self::Banner => 104.0,
            Self::Dial => 46.0,
            Self::Poster => 72.0,
            Self::Reading => 24.0,
            Self::Name => 16.0,
            Self::Caption => 12.0,
            Self::Choice => 13.0,
            Self::Tile => 12.0,
        }
    }

    const fn weight(self) -> DWRITE_FONT_WEIGHT {
        match self {
            Self::Strong | Self::Badge | Self::Huge | Self::Heading | Self::Number | Self::Name => {
                DWRITE_FONT_WEIGHT_SEMI_BOLD
            }
            _ => DWRITE_FONT_WEIGHT_NORMAL,
        }
    }

    const fn is_leading(self) -> bool {
        matches!(
            self,
            Self::Input | Self::Row | Self::Hint | Self::Heading | Self::Number
        )
    }

    const fn is_display(self) -> bool {
        matches!(
            self,
            Self::Time | Self::Huge | Self::Banner | Self::Poster | Self::Dial | Self::Reading
        )
    }
}

pub struct Gpu {
    composition: IDCompositionDesktopDevice,
    write: IDWriteFactory,
    /// Familia del texto; los símbolos usan siempre la de Windows.
    font: HSTRING,
    /// Familia y grosor de los números grandes.
    display: (HSTRING, DWRITE_FONT_WEIGHT, DWRITE_FONT_STYLE),
    formats: RefCell<HashMap<(Font, u32), IDWriteTextFormat>>,
    icons: Icons,
}

pub struct Canvas {
    target: IDCompositionTarget,
    visual: IDCompositionVisual2,
    surface: IDCompositionSurface,
    size: (i32, i32),
}

/// Dibuja en una superficie, en píxeles físicos desde su esquina.
pub struct Painter<'a> {
    gpu: &'a Gpu,
    context: ID2D1DeviceContext,
    scale: f32,
}

impl Gpu {
    pub fn new(style: &Style) -> Result<Self> {
        // SAFETY: Creación estándar de dispositivos; los punteros de salida
        // apuntan a variables locales vivas.
        unsafe {
            let mut d3d = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT
                    | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS,
                None,
                D3D11_SDK_VERSION,
                Some(&mut d3d),
                None,
                None,
            )?;
            let dxgi: IDXGIDevice = d3d.context("sin dispositivo Direct3D")?.cast()?;
            let factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d: ID2D1Device = factory.CreateDevice(&dxgi)?;
            Ok(Self {
                composition: DCompositionCreateDevice2(&d2d)?,
                write: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
                font: style.font.as_str().into(),
                display: display(style),
                formats: RefCell::default(),
                icons: Icons::new(),
            })
        }
    }

    pub fn canvas(&self, hwnd: HWND, size: (i32, i32)) -> Result<Canvas> {
        // SAFETY: `hwnd` es una ventana viva de este proceso.
        unsafe {
            let target = self.composition.CreateTargetForHwnd(hwnd, true)?;
            let visual = self.composition.CreateVisual()?;
            let surface = self.surface(size)?;
            visual.SetContent(&surface)?;
            target.SetRoot(&visual)?;
            Ok(Canvas {
                target,
                visual,
                surface,
                size,
            })
        }
    }

    fn surface(&self, (width, height): (i32, i32)) -> Result<IDCompositionSurface> {
        // SAFETY: Solo recibe valores.
        Ok(unsafe {
            self.composition.CreateSurface(
                width.max(1) as u32,
                height.max(1) as u32,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                DXGI_ALPHA_MODE_PREMULTIPLIED,
            )?
        })
    }

    pub fn resize(&self, canvas: &mut Canvas, size: (i32, i32)) -> Result<()> {
        if canvas.size != size {
            canvas.surface = self.surface(size)?;
            canvas.size = size;
            // SAFETY: Ambos objetos pertenecen a este dispositivo.
            unsafe { canvas.visual.SetContent(&canvas.surface)? };
        }
        Ok(())
    }

    /// Borra la superficie y la dibuja con `paint`. Falta [`Gpu::present`]
    /// para verla.
    pub fn draw(
        &self,
        canvas: &Canvas,
        scale: f32,
        paint: impl FnOnce(&Painter) -> Result<()>,
    ) -> Result<()> {
        let mut offset = POINT::default();
        // SAFETY: Cada BeginDraw que tiene éxito se cierra con EndDraw.
        unsafe {
            let context: ID2D1DeviceContext = canvas.surface.BeginDraw(None, &mut offset)?;
            // El compositor puede alojar varias superficies en una misma
            // textura: todo se dibuja desplazado hasta la nuestra.
            context.SetTransform(&Matrix3x2::translation(offset.x as f32, offset.y as f32));
            context.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            context.Clear(Some(&D2D1_COLOR_F::default()));
            let painted = paint(&Painter {
                gpu: self,
                context,
                scale,
            });
            canvas.surface.EndDraw()?;
            painted
        }
    }

    pub fn set_fonts(&mut self, style: &Style) {
        self.font = style.font.as_str().into();
        self.display = display(style);
        self.formats.borrow_mut().clear();
    }

    /// Gira lo que se ve de `canvas` y, si se pide, lo enciende parpadeando un
    /// momento. Lo hace el compositor, sin volver a dibujar.
    pub fn pose(&self, canvas: &Canvas, tilt: Option<Tilt>, switch_on: bool) -> Result<()> {
        // Segundo y opacidad de cada paso.
        const FLICKER: [(f64, f32); 7] = [
            (0.0, 0.0),
            (0.06, 0.7),
            (0.11, 0.15),
            (0.17, 0.9),
            (0.22, 0.35),
            (0.30, 0.8),
            (0.45, 1.0),
        ];
        // SAFETY: Todos los objetos son de este dispositivo.
        unsafe {
            let effect = self.composition.CreateEffectGroup()?;
            if let Some(tilt) = tilt {
                let transform = self.composition.CreateMatrixTransform3D()?;
                transform.SetMatrix(&matrix(tilt.matrix()))?;
                effect.SetTransform3D(&transform)?;
            }
            if switch_on {
                let animation = self.composition.CreateAnimation()?;
                for pair in FLICKER.windows(2) {
                    let [(start, from), (end, to)] = [pair[0], pair[1]];
                    let slope = (to - from) / (end - start) as f32;
                    animation.AddCubic(start, from, slope, 0.0, 0.0)?;
                }
                animation.End(FLICKER[FLICKER.len() - 1].0, 1.0)?;
                effect.SetOpacity(&animation)?;
            }
            canvas.visual.SetEffect(&effect)?;
        }
        Ok(())
    }

    /// Deja ver `canvas` desde `from` hasta `to`, con las esquinas de abajo
    /// redondas. Lo mueve el compositor, sin volver a dibujar.
    pub fn reveal(
        &self,
        canvas: &Canvas,
        from: Rect,
        to: Rect,
        (seconds, radius): (f64, f32),
    ) -> Result<()> {
        // Rápido al principio y suave al final: 1 - (1 - t)³.
        let path = |from: i32, to: i32| -> Result<IDCompositionAnimation> {
            let (way, time) = ((to - from) as f32, seconds as f32);
            let linear = 3.0 * way / time;
            let square = -3.0 * way / time.powi(2);
            let cube = way / time.powi(3);
            // SAFETY: Solo recibe valores.
            unsafe {
                let animation = self.composition.CreateAnimation()?;
                animation.AddCubic(0.0, from as f32, linear, square, cube)?;
                animation.End(seconds, to as f32)?;
                Ok(animation)
            }
        };
        // SAFETY: Todos los objetos son de este dispositivo.
        unsafe {
            let clip = self.composition.CreateRectangleClip()?;
            clip.SetTop2(0.0)?;
            clip.SetLeft(&path(from.left, to.left)?)?;
            clip.SetRight(&path(from.right, to.right)?)?;
            clip.SetBottom(&path(from.bottom, to.bottom)?)?;
            clip.SetBottomLeftRadiusX2(radius)?;
            clip.SetBottomLeftRadiusY2(radius)?;
            clip.SetBottomRightRadiusX2(radius)?;
            clip.SetBottomRightRadiusY2(radius)?;
            canvas.visual.SetClip(&clip)?;
        }
        Ok(())
    }

    /// Se ve entero otra vez.
    pub fn unveil(&self, canvas: &Canvas) -> Result<()> {
        // SAFETY: Sin recorte no queda nada que deba seguir vivo.
        unsafe { canvas.visual.SetClip(None::<&IDCompositionClip>)? };
        Ok(())
    }

    /// Si Windows tiene instalada esa letra.
    pub fn has_font(&self, name: &str) -> bool {
        let mut collection = None;
        let (mut index, mut exists) = (0, BOOL::default());
        // SAFETY: Variables locales.
        unsafe {
            let found = self
                .write
                .GetSystemFontCollection(&mut collection, false)
                .is_ok();
            if let (true, Some(collection)) = (found, collection) {
                let name = HSTRING::from(name);
                let _ = collection.FindFamilyName(&name, &mut index, &mut exists);
            }
        }
        exists.as_bool()
    }

    /// Recoge los iconos que han terminado de cargar.
    pub fn forget_icon(&self, app: &str) {
        self.icons.forget(app);
    }

    pub fn receive_icons(&self) -> bool {
        self.icons.receive()
    }

    pub fn present(&self) -> Result<()> {
        // SAFETY: Sin parámetros.
        unsafe { self.composition.Commit()? };
        Ok(())
    }

    /// Ancho y alto de un texto, en píxeles físicos.
    pub fn measure(&self, text: &str, font: Font, scale: f32) -> (f32, f32) {
        // Con un ancho justo, el texto se recortaría al medirlo.
        const UNLIMITED: f32 = 100_000.0;
        let text: Vec<u16> = text.encode_utf16().collect();
        let mut metrics = DWRITE_TEXT_METRICS::default();
        let measured = self.format(font, scale).and_then(|format| {
            // SAFETY: `metrics` es local.
            unsafe {
                self.write
                    .CreateTextLayout(&text, &format, UNLIMITED, UNLIMITED)?
                    .GetMetrics(&mut metrics)?;
            }
            Ok(())
        });
        // Un fallo aquí se repetirá al dibujar, y se trata allí.
        match measured {
            Ok(()) => (metrics.widthIncludingTrailingWhitespace, metrics.height),
            Err(_) => (0.0, 0.0),
        }
    }

    /// Texto de varias líneas que se ajusta a `width`, en píxeles físicos.
    fn paragraph(
        &self,
        text: &str,
        font: Font,
        scale: f32,
        width: i32,
    ) -> Result<IDWriteTextLayout> {
        const UNLIMITED: f32 = 100_000.0;
        let text: Vec<u16> = text.encode_utf16().collect();
        let format = self.format(font, scale)?;
        // SAFETY: Solo recibe valores que viven durante la llamada.
        Ok(unsafe {
            self.write
                .CreateTextLayout(&text, &format, width as f32, UNLIMITED)?
        })
    }

    pub fn paragraph_height(&self, text: &str, font: Font, scale: f32, width: i32) -> f32 {
        let mut metrics = DWRITE_TEXT_METRICS::default();
        // SAFETY: `metrics` es local.
        let measured = self
            .paragraph(text, font, scale, width)
            .and_then(|layout| Ok(unsafe { layout.GetMetrics(&mut metrics) }?));
        measured.map_or(0.0, |()| metrics.height)
    }

    /// Esquina y alto del cursor puesto ante la unidad UTF-16 `index`.
    pub fn caret_at(
        &self,
        text: &str,
        font: Font,
        scale: f32,
        width: i32,
        index: u32,
    ) -> (f32, f32, f32) {
        let (mut x, mut y) = (0.0, 0.0);
        let mut metrics = DWRITE_HIT_TEST_METRICS::default();
        if let Ok(layout) = self.paragraph(text, font, scale, width) {
            // SAFETY: Variables locales.
            unsafe {
                let _ = layout.HitTestTextPosition(index, false, &mut x, &mut y, &mut metrics);
            }
        }
        (x, y, metrics.height)
    }

    /// Unidad UTF-16 más cercana a un punto del texto.
    pub fn index_at(
        &self,
        text: &str,
        font: Font,
        scale: f32,
        width: i32,
        (x, y): (f32, f32),
    ) -> u32 {
        let (mut trailing, mut inside) = (BOOL::default(), BOOL::default());
        let mut metrics = DWRITE_HIT_TEST_METRICS::default();
        if let Ok(layout) = self.paragraph(text, font, scale, width) {
            // SAFETY: Variables locales.
            unsafe {
                let _ = layout.HitTestPoint(x, y, &mut trailing, &mut inside, &mut metrics);
            }
        }
        let after = if trailing.as_bool() {
            metrics.length
        } else {
            0
        };
        metrics.textPosition + after
    }

    fn format(&self, font: Font, scale: f32) -> Result<IDWriteTextFormat> {
        let key = (font, scale.to_bits());
        if let Some(format) = self.formats.borrow().get(&key) {
            return Ok(format.clone());
        }
        // SAFETY: Las cadenas viven durante la llamada.
        let format = unsafe {
            let upright = DWRITE_FONT_STYLE_NORMAL;
            let (family, weight, slant) = match font {
                Font::Symbols => (w!("Segoe Fluent Icons"), font.weight(), upright),
                _ if font.is_display() => {
                    let (family, weight, slant) = &self.display;
                    (PCWSTR(family.as_ptr()), *weight, *slant)
                }
                _ => (PCWSTR(self.font.as_ptr()), font.weight(), upright),
            };
            let format = self.write.CreateTextFormat(
                family,
                None,
                weight,
                slant,
                DWRITE_FONT_STRETCH_NORMAL,
                font.size() * scale,
                w!(""),
            )?;
            if font.is_leading()
                || matches!(font, Font::Name | Font::Caption | Font::Choice | Font::Tile)
            {
                // Lo que no cabe acaba en puntos suspensivos.
                let sign = self.write.CreateEllipsisTrimmingSign(&format)?;
                let trimming = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    ..Default::default()
                };
                format.SetTrimming(&trimming, &sign)?;
            }
            if !font.is_leading() && font != Font::Note {
                format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            }
            if !matches!(font, Font::Note | Font::Tile) {
                format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            }
            format
        };
        self.formats.borrow_mut().insert(key, format.clone());
        Ok(format)
    }
}

impl Painter<'_> {
    /// De píxeles lógicos a físicos.
    pub fn px(&self, logical: i32) -> i32 {
        (logical as f32 * self.scale).round() as i32
    }

    /// Dibuja con otro origen y otra escala.
    pub fn placed(
        &self,
        (x, y): (i32, i32),
        scale: f32,
        paint: impl FnOnce(&Painter) -> Result<()>,
    ) -> Result<()> {
        let mut before = Matrix3x2::default();
        // SAFETY: Variable local; el origen se devuelve aunque `paint` falle.
        unsafe {
            self.context.GetTransform(&mut before);
            self.context.SetTransform(&Matrix3x2 {
                M31: before.M31 + x as f32,
                M32: before.M32 + y as f32,
                ..before
            });
            let painted = paint(&Painter {
                gpu: self.gpu,
                context: self.context.clone(),
                scale,
            });
            self.context.SetTransform(&before);
            painted
        }
    }

    pub fn fill(&self, area: Rect, radius: f32, color: Rgb, opacity: f32) -> Result<()> {
        let brush = self.brush(color, opacity)?;
        let shape = D2D1_ROUNDED_RECT {
            rect: rect_f(area),
            radiusX: radius,
            radiusY: radius,
        };
        // SAFETY: El contexto está entre BeginDraw y EndDraw.
        unsafe { self.context.FillRoundedRectangle(&shape, &brush) };
        Ok(())
    }

    /// Como [`Painter::fill`], de arriba abajo entre varios colores. Cada parada
    /// es posición de 0 a 1, color y opacidad.
    pub fn gradient(&self, area: Rect, radius: f32, stops: &[(f32, Rgb, f32)]) -> Result<()> {
        let end = Vector2 {
            X: area.left as f32,
            Y: area.bottom as f32,
        };
        self.blend(area, radius, stops, end)
    }

    /// De izquierda a derecha.
    pub fn gradient_along(&self, area: Rect, radius: f32, stops: &[(f32, Rgb, f32)]) -> Result<()> {
        let end = Vector2 {
            X: area.right as f32,
            Y: area.top as f32,
        };
        self.blend(area, radius, stops, end)
    }

    fn blend(
        &self,
        area: Rect,
        radius: f32,
        stops: &[(f32, Rgb, f32)],
        end: Vector2,
    ) -> Result<()> {
        let stops: Vec<D2D1_GRADIENT_STOP> = stops
            .iter()
            .map(|&(position, Rgb { r, g, b }, a)| D2D1_GRADIENT_STOP {
                position,
                color: D2D1_COLOR_F { r, g, b, a },
            })
            .collect();
        let ends = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: Vector2 {
                X: area.left as f32,
                Y: area.top as f32,
            },
            endPoint: end,
        };
        let shape = D2D1_ROUNDED_RECT {
            rect: rect_f(area),
            radiusX: radius,
            radiusY: radius,
        };
        // SAFETY: Igual que en `fill`; las paradas se copian.
        unsafe {
            let target: &ID2D1RenderTarget = &self.context;
            let stops = target.CreateGradientStopCollection(
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )?;
            let brush = target.CreateLinearGradientBrush(&ends, None, &stops)?;
            target.FillRoundedRectangle(&shape, &brush);
        }
        Ok(())
    }

    /// Lo que queda fuera de un círculo, hasta el doble de su radio.
    pub fn outside_arc(
        &self,
        (x, y): (i32, i32),
        radius: i32,
        color: Rgb,
        opacity: f32,
    ) -> Result<()> {
        let brush = self.brush(color, opacity)?;
        let radius = radius as f32;
        let ring = D2D1_ELLIPSE {
            point: Vector2 {
                X: x as f32,
                Y: y as f32,
            },
            radiusX: radius * 1.5,
            radiusY: radius * 1.5,
        };
        // SAFETY: Igual que en `fill`.
        unsafe { self.context.DrawEllipse(&ring, &brush, radius, None) };
        Ok(())
    }

    pub fn glyph(&self, symbol: char, area: Rect, color: Rgb) -> Result<()> {
        let mut buffer = [0; 4];
        let text = symbol.encode_utf8(&mut buffer);
        self.label(text, Font::Symbols, area, color, 1.0)
    }

    /// Borde de un píxel lógico, por dentro de `area`.
    pub fn outline(&self, area: Rect, radius: f32, color: Rgb, opacity: f32) -> Result<()> {
        let brush = self.brush(color, opacity)?;
        let half = self.scale / 2.0;
        let rect = rect_f(area);
        let shape = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: rect.left + half,
                top: rect.top + half,
                right: rect.right - half,
                bottom: rect.bottom - half,
            },
            radiusX: (radius - half).max(0.0),
            radiusY: (radius - half).max(0.0),
        };
        // SAFETY: Igual que en `fill`.
        unsafe {
            self.context
                .DrawRoundedRectangle(&shape, &brush, self.scale, None);
        }
        Ok(())
    }

    /// Lo que pinte `paint` fuera de `area` no se ve.
    pub fn clipped(&self, area: Rect, paint: impl FnOnce() -> Result<()>) -> Result<()> {
        // SAFETY: El recorte se retira siempre, también si `paint` falla.
        unsafe {
            self.context
                .PushAxisAlignedClip(&rect_f(area), D2D1_ANTIALIAS_MODE_ALIASED);
            let painted = paint();
            self.context.PopAxisAlignedClip();
            painted
        }
    }

    /// Líneas apiladas y centradas en conjunto.
    pub fn lines(&self, lines: &[(String, Font)], area: Rect, color: Rgb) -> Result<()> {
        let heights: Vec<i32> = lines
            .iter()
            .map(|(text, font)| self.gpu.measure(text, *font, self.scale).1.round() as i32)
            .collect();
        let mut top = area.top + (area.height() - heights.iter().sum::<i32>()) / 2;
        for ((text, font), height) in lines.iter().zip(heights) {
            let line = Rect {
                top,
                bottom: top + height,
                ..area
            };
            self.label(text, *font, line, color, 1.0)?;
            top += height;
        }
        Ok(())
    }

    /// `fallback` es el color del símbolo que se usa si no tiene icono.
    /// Con `tint`, del color dado.
    pub fn icon(&self, app: &str, area: Rect, fallback: Rgb, tint: Option<Rgb>) -> Result<()> {
        let icon = match self
            .gpu
            .icons
            .get(app, area.width(), |icon| self.upload(icon))?
        {
            Lookup::Ready(icon) => icon,
            Lookup::Loading => return Ok(()),
            // Símbolo genérico de aplicación.
            Lookup::Missing => return self.glyph('\u{ECAA}', area, fallback),
        };
        if tint.is_some() {
            return self.shaped(&icon, area, 0.0, tint);
        }
        self.bitmap(&icon, area);
        Ok(())
    }

    /// Para imágenes pequeñas que cambian a menudo: no se guardan.
    pub fn image(&self, image: &apps::Icon, area: Rect) -> Result<()> {
        self.bitmap(&self.upload(image)?, area);
        Ok(())
    }

    fn bitmap(&self, bitmap: &ID2D1Bitmap1, area: Rect) {
        let target = rect_f(area);
        // SAFETY: Igual que en `fill`.
        unsafe {
            self.context.DrawBitmap(
                bitmap,
                Some(&target),
                1.0,
                D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                None,
                None,
            );
        }
    }

    pub fn label(
        &self,
        text: &str,
        font: Font,
        area: Rect,
        color: Rgb,
        opacity: f32,
    ) -> Result<()> {
        let format = self.gpu.format(font, self.scale)?;
        let brush = self.brush(color, opacity)?;
        let text: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: Igual que en `fill`.
        unsafe {
            self.context.DrawText(
                &text,
                &format,
                &rect_f(area),
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
        Ok(())
    }

    /// Un texto corto y centrado con una letra que no es la del tema.
    pub fn sample(
        &self,
        text: &str,
        family: &Family,
        size: f32,
        area: Rect,
        color: Rgb,
    ) -> Result<()> {
        let brush = self.brush(color, 1.0)?;
        let name = HSTRING::from(family.name.as_str());
        let text: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: Igual que en `fill`; los textos viven durante la llamada.
        unsafe {
            let format = self.gpu.write.CreateTextFormat(
                &name,
                None,
                DWRITE_FONT_WEIGHT(family.weight),
                slant(family.italic),
                DWRITE_FONT_STRETCH_NORMAL,
                size * self.scale,
                w!(""),
            )?;
            format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            self.context.DrawText(
                &text,
                &format,
                &rect_f(area),
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
        Ok(())
    }

    fn brush(&self, Rgb { r, g, b }: Rgb, a: f32) -> Result<ID2D1SolidColorBrush> {
        // SAFETY: El color es local y se copia.
        Ok(unsafe {
            self.context
                .CreateSolidColorBrush(&D2D1_COLOR_F { r, g, b, a }, None)?
        })
    }

    fn upload(&self, icon: &apps::Icon) -> Result<ID2D1Bitmap1> {
        let properties = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            ..Default::default()
        };
        let size = D2D_SIZE_U {
            width: icon.size,
            height: icon.size,
        };
        // SAFETY: `pixels` tiene `size * size` píxeles de 4 bytes.
        Ok(unsafe {
            self.context.CreateBitmap(
                size,
                Some(icon.pixels.as_ptr().cast()),
                icon.size * 4,
                &properties,
            )?
        })
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: Desvincula el árbol visual de la ventana.
        unsafe {
            let _ = self.target.SetRoot(None);
        }
    }
}

fn display(style: &Style) -> (HSTRING, DWRITE_FONT_WEIGHT, DWRITE_FONT_STYLE) {
    (
        style.display.as_str().into(),
        DWRITE_FONT_WEIGHT(style.display_weight),
        slant(style.display_italic),
    )
}

const fn slant(italic: bool) -> DWRITE_FONT_STYLE {
    if italic {
        DWRITE_FONT_STYLE_ITALIC
    } else {
        DWRITE_FONT_STYLE_NORMAL
    }
}

const fn matrix(rows: [[f32; 4]; 4]) -> Matrix4x4 {
    let [a, b, c, d] = rows;
    Matrix4x4 {
        M11: a[0],
        M12: a[1],
        M13: a[2],
        M14: a[3],
        M21: b[0],
        M22: b[1],
        M23: b[2],
        M24: b[3],
        M31: c[0],
        M32: c[1],
        M33: c[2],
        M34: c[3],
        M41: d[0],
        M42: d[1],
        M43: d[2],
        M44: d[3],
    }
}

const fn rect_f(area: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: area.left as f32,
        top: area.top as f32,
        right: area.right as f32,
        bottom: area.bottom as f32,
    }
}
