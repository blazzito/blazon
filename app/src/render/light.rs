//! Luz, sombra y formas para los temas: lo que no es una caja rellena.

use std::mem::ManuallyDrop;

use anyhow::Result;
use blazon_core::{Rect, color::Rgb};
use blazon_win::apps;
use windows::{
    Win32::Graphics::Direct2D::{
        CLSID_D2D1ColorMatrix, CLSID_D2D1Shadow,
        Common::{
            D2D_RECT_F, D2D_SIZE_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F,
            D2D1_COMPOSITE_MODE_SOURCE_OVER, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
            D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT,
        },
        D2D1_ANTIALIAS_MODE_ALIASED, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL,
        D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_BRUSH_PROPERTIES,
        D2D1_CAP_STYLE_ROUND, D2D1_COLORMATRIX_PROP_COLOR_MATRIX, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
        D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE, D2D1_EXTEND_MODE, D2D1_EXTEND_MODE_CLAMP,
        D2D1_EXTEND_MODE_WRAP, D2D1_GAMMA_2_2, D2D1_IMAGE_BRUSH_PROPERTIES,
        D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_INTERPOLATION_MODE_LINEAR,
        D2D1_LAYER_OPTIONS1_NONE, D2D1_LAYER_PARAMETERS1, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
        D2D1_PROPERTY_TYPE_UNKNOWN, D2D1_ROUNDED_RECT, D2D1_SHADOW_OPTIMIZATION_SPEED,
        D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION, D2D1_SHADOW_PROP_COLOR,
        D2D1_SHADOW_PROP_OPTIMIZATION, D2D1_STROKE_STYLE_PROPERTIES,
        D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
        D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, ID2D1Bitmap1, ID2D1Brush, ID2D1CommandList, ID2D1Image,
        ID2D1LinearGradientBrush, ID2D1RenderTarget,
    },
    Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
    Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
    core::{Interface, Param},
};
use windows_numerics::{Matrix3x2, Vector2};

use super::{Font, Painter, rect_f};

const BLACK: Rgb = Rgb {
    r: 0.0,
    g: 0.0,
    b: 0.0,
};
/// Separación de las líneas de escaneo, en píxeles lógicos.
const SCANLINE: f32 = 3.0;

/// Lo que rodea a un dibujo. Con todo a cero se ve tal cual.
#[derive(Clone, Copy, Debug)]
pub struct Light {
    pub glow: f32,
    pub shadow: f32,
    pub color: Rgb,
    /// Color de la sombra: lo contrario que el texto.
    pub shade: Rgb,
}

/// Parte de una circunferencia. Los ángulos van en vueltas, desde arriba y en
/// el sentido del reloj.
#[derive(Clone, Copy, Debug)]
pub struct Arc {
    pub center: (f32, f32),
    pub radius: f32,
    pub from: f32,
    pub to: f32,
    pub thickness: f32,
    pub round: bool,
}

/// Un dibujo ya hecho y dónde va. Solo vale para el mismo [`super::Gpu`].
pub struct Drawing {
    image: ID2D1Bitmap1,
    from: Vector2,
    /// Cuánto hay que ampliarlo para verlo a su tamaño.
    zoom: f32,
}

impl Painter<'_> {
    /// Dibuja `paint` y, detrás, su sombra y su luz.
    pub fn lit(&self, light: Light, paint: impl FnOnce(&Painter) -> Result<()>) -> Result<()> {
        if light.glow <= 0.0 && light.shadow <= 0.0 {
            return paint(self);
        }
        let Some(drawing) = self.flatten(paint)? else {
            return Ok(());
        };
        // Lo muy difuso se ve igual calculado a la mitad, y cuesta la cuarta parte.
        let small = self.halved(&drawing)?;
        if light.shadow > 0.0 {
            self.halo(&drawing, light.shade, light.shadow, 1.5)?;
            self.halo(&small, light.shade, light.shadow * 0.8, 7.0)?;
        }
        if light.glow > 0.0 {
            self.halo(&small, light.color, light.glow * 0.55, 11.0)?;
            self.halo(&drawing, light.color, light.glow * 0.6, 2.5)?;
        }
        self.show(&drawing);
        Ok(())
    }

    /// Un dibujo ya hecho, donde estaba.
    pub fn show(&self, drawing: &Drawing) {
        // SAFETY: El contexto está entre BeginDraw y EndDraw.
        unsafe {
            self.context.DrawImage(
                &drawing.image,
                Some(&drawing.from),
                None,
                D2D1_INTERPOLATION_MODE_LINEAR,
                D2D1_COMPOSITE_MODE_SOURCE_OVER,
            );
        }
    }

    /// Lo que dibuje `paint`, ya en píxeles: cada sombra y cada luz lo usan, y
    /// repetir las órdenes en todas cuesta varias veces más.
    pub fn flatten(&self, paint: impl FnOnce(&Painter) -> Result<()>) -> Result<Option<Drawing>> {
        let list = self.record(paint)?;
        // SAFETY: Solo lee las medidas de una lista ya cerrada.
        let bounds = unsafe { self.context.GetImageLocalBounds(&list)? };
        let (left, top) = (bounds.left.floor(), bounds.top.floor());
        let size = (bounds.right.ceil() - left, bounds.bottom.ceil() - top);
        if !(size.0 >= 1.0 && size.1 >= 1.0) {
            return Ok(None);
        }
        Ok(Some(Drawing {
            image: self.rasterize(&list, size, &Matrix3x2::translation(-left, -top))?,
            from: Vector2 { X: left, Y: top },
            zoom: 1.0,
        }))
    }

    fn halved(&self, drawing: &Drawing) -> Result<Drawing> {
        // SAFETY: Solo lee las medidas de un mapa de bits propio.
        let size = unsafe { drawing.image.GetPixelSize() };
        let half = |side: u32| (side as f32 / 2.0).ceil();
        let shrink = Matrix3x2::scale(0.5, 0.5);
        Ok(Drawing {
            image: self.rasterize(
                &drawing.image,
                (half(size.width), half(size.height)),
                &shrink,
            )?,
            from: drawing.from,
            zoom: drawing.zoom * 2.0,
        })
    }

    /// Un mapa de bits nuevo con `image` dibujada en él.
    fn rasterize(
        &self,
        image: impl Param<ID2D1Image>,
        (width, height): (f32, f32),
        place: &Matrix3x2,
    ) -> Result<ID2D1Bitmap1> {
        // SAFETY: El contexto es nuevo y solo se usa aquí; BeginDraw se cierra
        // con EndDraw. El mapa de bits no toma datos iniciales.
        unsafe {
            let context = self
                .context
                .GetDevice()?
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let target = context.CreateBitmap(
                D2D_SIZE_U {
                    width: width as u32,
                    height: height as u32,
                },
                None,
                0,
                &D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.0,
                    dpiY: 96.0,
                    bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
                    colorContext: ManuallyDrop::new(None),
                },
            )?;
            context.SetTarget(&target);
            context.SetTransform(place);
            context.BeginDraw();
            context.Clear(Some(&D2D1_COLOR_F::default()));
            context.DrawImage(
                image,
                None,
                None,
                D2D1_INTERPOLATION_MODE_LINEAR,
                D2D1_COMPOSITE_MODE_SOURCE_OVER,
            );
            context.EndDraw(None, None)?;
            Ok(target)
        }
    }

    /// Guarda las órdenes de dibujo, para usarlas varias veces.
    fn record(&self, paint: impl FnOnce(&Painter) -> Result<()>) -> Result<ID2D1CommandList> {
        // SAFETY: El contexto es nuevo y solo se usa aquí; cada BeginDraw se
        // cierra con EndDraw.
        unsafe {
            let device = self.context.GetDevice()?;
            let context = device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let list = context.CreateCommandList()?;
            context.SetTarget(&list);
            context.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            context.BeginDraw();
            let painted = paint(&Painter {
                gpu: self.gpu,
                context: context.clone(),
                scale: self.scale,
            });
            context.EndDraw(None, None)?;
            painted?;
            list.Close()?;
            Ok(list)
        }
    }

    /// La silueta de `image`, de un color y desenfocada.
    fn halo(&self, drawing: &Drawing, Rgb { r, g, b }: Rgb, opacity: f32, blur: f32) -> Result<()> {
        // SAFETY: Los valores se copian; el efecto vive durante el dibujo.
        unsafe {
            let effect = self.context.CreateEffect(&CLSID_D2D1Shadow)?;
            effect.SetInput(0, &drawing.image, true);
            effect.SetValue(
                D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION.0 as u32,
                D2D1_PROPERTY_TYPE_UNKNOWN,
                &(blur * self.scale / drawing.zoom).to_ne_bytes(),
            )?;
            effect.SetValue(
                D2D1_SHADOW_PROP_OPTIMIZATION.0 as u32,
                D2D1_PROPERTY_TYPE_UNKNOWN,
                &D2D1_SHADOW_OPTIMIZATION_SPEED.0.to_ne_bytes(),
            )?;
            effect.SetValue(
                D2D1_SHADOW_PROP_COLOR.0 as u32,
                D2D1_PROPERTY_TYPE_UNKNOWN,
                &bytes(&[r, g, b, opacity.min(1.0)]),
            )?;
            let output = effect.GetOutput()?;
            let mut before = Matrix3x2::default();
            self.context.GetTransform(&mut before);
            let place = Matrix3x2::translation(drawing.from.X, drawing.from.Y) * before;
            self.context
                .SetTransform(&(Matrix3x2::scale(drawing.zoom, drawing.zoom) * place));
            self.context.DrawImage(
                &output,
                None,
                None,
                D2D1_INTERPOLATION_MODE_LINEAR,
                D2D1_COMPOSITE_MODE_SOURCE_OVER,
            );
            self.context.SetTransform(&before);
        }
        Ok(())
    }

    /// Apaga una de cada tres líneas de lo que dibuje `paint`.
    pub fn scanned(
        &self,
        amount: f32,
        area: Rect,
        paint: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        if amount <= 0.0 {
            return paint();
        }
        let dark = 1.0 - amount;
        let mask: ID2D1Brush = self
            .stripes(area.top as f32, (BLACK, 1.0), (BLACK, dark))?
            .cast()?;
        let mut layer = D2D1_LAYER_PARAMETERS1 {
            contentBounds: rect_f(area),
            geometricMask: ManuallyDrop::new(None),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_ALIASED,
            maskTransform: Matrix3x2::identity(),
            opacity: 1.0,
            opacityBrush: ManuallyDrop::new(Some(mask)),
            layerOptions: D2D1_LAYER_OPTIONS1_NONE,
        };
        // SAFETY: La capa se retira siempre, también si `paint` falla, y el
        // pincel se suelta después una sola vez.
        unsafe {
            self.context.PushLayer(&layer, None);
            let painted = paint();
            self.context.PopLayer();
            ManuallyDrop::drop(&mut layer.opacityBrush);
            painted
        }
    }

    /// Líneas finas del color dado sobre `area`.
    pub fn scanlines(&self, area: Rect, radius: f32, color: Rgb, opacity: f32) -> Result<()> {
        let brush = self.stripes(area.top as f32, (color, 0.0), (color, opacity))?;
        // SAFETY: Igual que en `lit`.
        unsafe {
            self.context
                .FillRoundedRectangle(&rounded(area, radius), &brush);
        }
        Ok(())
    }

    /// Dos tercios de un color y uno del otro, repetidos hacia abajo.
    fn stripes(
        &self,
        top: f32,
        wide: (Rgb, f32),
        thin: (Rgb, f32),
    ) -> Result<ID2D1LinearGradientBrush> {
        const EDGE: f32 = 2.0 / 3.0;
        let stops = [
            (0.0, wide.0, wide.1),
            (EDGE, wide.0, wide.1),
            (EDGE, thin.0, thin.1),
            (1.0, thin.0, thin.1),
        ];
        let bottom = top + (SCANLINE * self.scale).round();
        self.linear(&stops, (0.0, top), (0.0, bottom), D2D1_EXTEND_MODE_WRAP)
    }

    fn linear(
        &self,
        stops: &[(f32, Rgb, f32)],
        from: (f32, f32),
        to: (f32, f32),
        extend: D2D1_EXTEND_MODE,
    ) -> Result<ID2D1LinearGradientBrush> {
        let stops: Vec<D2D1_GRADIENT_STOP> = stops
            .iter()
            .map(|&(position, Rgb { r, g, b }, a)| D2D1_GRADIENT_STOP {
                position,
                color: D2D1_COLOR_F { r, g, b, a },
            })
            .collect();
        let ends = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: point(from),
            endPoint: point(to),
        };
        // SAFETY: Las paradas se copian.
        unsafe {
            let target: &ID2D1RenderTarget = &self.context;
            let stops = target.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, extend)?;
            Ok(target.CreateLinearGradientBrush(&ends, None, &stops)?)
        }
    }

    /// Del primer color al segundo, de izquierda a derecha.
    pub fn arc(&self, arc: Arc, (color, end): (Rgb, Rgb), opacity: f32) -> Result<()> {
        let turn = arc.to - arc.from;
        if turn <= 0.0 {
            return Ok(());
        }
        let brush: ID2D1Brush = if color == end {
            self.brush(color, opacity)?.cast()?
        } else {
            let reach = arc.radius + arc.thickness;
            self.linear(
                &[(0.0, color, opacity), (1.0, end, opacity)],
                (arc.center.0 - reach, 0.0),
                (arc.center.0 + reach, 0.0),
                D2D1_EXTEND_MODE_CLAMP,
            )?
            .cast()?
        };
        if turn >= 0.999 {
            let whole = D2D1_ELLIPSE {
                point: point(arc.center),
                radiusX: arc.radius,
                radiusY: arc.radius,
            };
            // SAFETY: Igual que en `lit`.
            unsafe {
                self.context
                    .DrawEllipse(&whole, &brush, arc.thickness, None)
            };
            return Ok(());
        }
        let size = D2D_SIZE_F {
            width: arc.radius,
            height: arc.radius,
        };
        // SAFETY: La geometría es nueva y se cierra antes de usarla.
        unsafe {
            let factory = self.context.GetFactory()?;
            let path = factory.CreatePathGeometry()?;
            let sink = path.Open()?;
            sink.BeginFigure(on_circle(arc, arc.from), D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: on_circle(arc, arc.to),
                size,
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: if turn > 0.5 {
                    D2D1_ARC_SIZE_LARGE
                } else {
                    D2D1_ARC_SIZE_SMALL
                },
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            sink.Close()?;
            if arc.round {
                let caps = D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    ..Default::default()
                };
                let style = factory.CreateStrokeStyle(&caps, None)?;
                self.context
                    .DrawGeometry(&path, &brush, arc.thickness, &style);
            } else {
                self.context
                    .DrawGeometry(&path, &brush, arc.thickness, None);
            }
        }
        Ok(())
    }

    /// Contorno de una elipse; con grosor cero, rellena.
    pub fn ellipse(
        &self,
        center: (f32, f32),
        (x, y): (f32, f32),
        thickness: f32,
        color: Rgb,
        opacity: f32,
    ) -> Result<()> {
        let brush = self.brush(color, opacity)?;
        let shape = D2D1_ELLIPSE {
            point: point(center),
            radiusX: x,
            radiusY: y,
        };
        // SAFETY: Igual que en `lit`.
        unsafe {
            if thickness > 0.0 {
                self.context.DrawEllipse(&shape, &brush, thickness, None);
            } else {
                self.context.FillEllipse(&shape, &brush);
            }
        }
        Ok(())
    }

    /// Círculo relleno de arriba abajo con `stops`, que pueden dejar huecos.
    pub fn disc(&self, center: (f32, f32), radius: f32, stops: &[(f32, Rgb, f32)]) -> Result<()> {
        let brush = self.linear(
            stops,
            (0.0, center.1 - radius),
            (0.0, center.1 + radius),
            D2D1_EXTEND_MODE_CLAMP,
        )?;
        let shape = D2D1_ELLIPSE {
            point: point(center),
            radiusX: radius,
            radiusY: radius,
        };
        // SAFETY: Igual que en `lit`.
        unsafe { self.context.FillEllipse(&shape, &brush) };
        Ok(())
    }

    pub fn line(
        &self,
        from: (f32, f32),
        to: (f32, f32),
        thickness: f32,
        color: Rgb,
        opacity: f32,
    ) -> Result<()> {
        let brush = self.brush(color, opacity)?;
        // SAFETY: Igual que en `lit`.
        unsafe {
            self.context
                .DrawLine(point(from), point(to), &brush, thickness, None);
        }
        Ok(())
    }

    /// Haz de luz desde `base` (izquierda, derecha y altura) hasta `top`, que
    /// se apaga al alejarse.
    pub fn beam(
        &self,
        base: (f32, f32, f32),
        top: (f32, f32, f32),
        color: Rgb,
        opacity: f32,
    ) -> Result<()> {
        let stops = [
            (0.0, color, opacity),
            (0.35, color, opacity * 0.35),
            (1.0, color, 0.0),
        ];
        let brush = self.linear(&stops, (0.0, base.2), (0.0, top.2), D2D1_EXTEND_MODE_CLAMP)?;
        // SAFETY: Igual que en `arc`.
        unsafe {
            let path = self.context.GetFactory()?.CreatePathGeometry()?;
            let sink = path.Open()?;
            sink.BeginFigure(point((base.0, base.2)), D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLine(point((top.0, top.2)));
            sink.AddLine(point((top.1, top.2)));
            sink.AddLine(point((base.1, base.2)));
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
            self.context.FillGeometry(&path, &brush, None);
        }
        Ok(())
    }

    /// Cuelga de una línea horizontal, que es el borde superior de `area`: se
    /// une a ella con curvas hacia fuera y acaba con las esquinas redondas. El
    /// contorno no lleva el lado de arriba.
    pub fn hanging(
        &self,
        area: Rect,
        (flare, round): (f32, f32),
        (back, opacity): (Rgb, f32),
        line: Option<(Rgb, f32)>,
    ) -> Result<()> {
        let half = self.scale / 2.0;
        let (left, right) = (area.left as f32, area.right as f32);
        let (top, bottom) = (area.top as f32 - half, area.bottom as f32 - half);
        let (inner, outer) = (left + flare, right - flare);
        // SAFETY: Igual que en `arc`.
        unsafe {
            let path = self.context.GetFactory()?.CreatePathGeometry()?;
            let sink = path.Open()?;
            let turn = |to, radius: f32, sweep| {
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: point(to),
                    size: D2D_SIZE_F {
                        width: radius,
                        height: radius,
                    },
                    rotationAngle: 0.0,
                    sweepDirection: sweep,
                    arcSize: D2D1_ARC_SIZE_SMALL,
                });
            };
            let (out, back_in) = (
                D2D1_SWEEP_DIRECTION_CLOCKWISE,
                D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
            );
            sink.BeginFigure(point((left, top)), D2D1_FIGURE_BEGIN_FILLED);
            turn((inner, top + flare), flare, out);
            sink.AddLine(point((inner, bottom - round)));
            turn((inner + round, bottom), round, back_in);
            sink.AddLine(point((outer - round, bottom)));
            turn((outer, bottom - round), round, back_in);
            sink.AddLine(point((outer, top + flare)));
            turn((right, top), flare, out);
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            sink.Close()?;
            let brush = self.brush(back, opacity)?;
            self.context.FillGeometry(&path, &brush, None);
            if let Some((color, opacity)) = line {
                let brush = self.brush(color, opacity)?;
                self.context.DrawGeometry(&path, &brush, self.scale, None);
            }
        }
        Ok(())
    }

    /// Las cuatro esquinas de `area`, como las de un visor.
    pub fn brackets(&self, area: Rect, length: i32, color: Rgb, opacity: f32) -> Result<()> {
        let line = (self.scale * 1.5).round().max(1.0) as i32;
        let length = length.min(area.width() / 2).min(area.height() / 2);
        for (left, top) in [
            (area.left, area.top),
            (area.right - length, area.top),
            (area.left, area.bottom - line),
            (area.right - length, area.bottom - line),
        ] {
            let flat = Rect {
                left,
                top,
                right: left + length,
                bottom: top + line,
            };
            self.fill(flat, 0.0, color, opacity)?;
        }
        for (left, top) in [
            (area.left, area.top + line),
            (area.right - line, area.top + line),
            (area.left, area.bottom - length),
            (area.right - line, area.bottom - length),
        ] {
            let tall = Rect {
                left,
                top,
                right: left + line,
                bottom: top + length - line,
            };
            self.fill(tall, 0.0, color, opacity)?;
        }
        Ok(())
    }

    /// Borde de un píxel lógico que cambia de intensidad de arriba abajo.
    pub fn outline_fading(
        &self,
        area: Rect,
        radius: f32,
        (color, end): (Rgb, Rgb),
        (above, below): (f32, f32),
    ) -> Result<()> {
        let brush = self.linear(
            &[(0.0, color, above), (1.0, end, below)],
            (0.0, area.top as f32),
            (0.0, area.bottom as f32),
            D2D1_EXTEND_MODE_CLAMP,
        )?;
        let half = self.scale / 2.0;
        let rect = rect_f(area);
        let radius = (radius - half).max(0.0);
        let shape = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: rect.left + half,
                top: rect.top + half,
                right: rect.right - half,
                bottom: rect.bottom - half,
            },
            radiusX: radius,
            radiusY: radius,
        };
        // SAFETY: Igual que en `lit`.
        unsafe {
            self.context
                .DrawRoundedRectangle(&shape, &brush, self.scale, None);
        }
        Ok(())
    }

    /// Texto que pasa de un color a otro de arriba abajo.
    pub fn label_fading(
        &self,
        text: &str,
        font: Font,
        area: Rect,
        (above, below): (Rgb, Rgb),
    ) -> Result<()> {
        let format = self.gpu.format(font, self.scale)?;
        let height = self.gpu.measure(text, font, self.scale).1;
        let middle = (area.top + area.bottom) as f32 / 2.0;
        let brush = self.linear(
            &[(0.0, above, 1.0), (1.0, below, 1.0)],
            (0.0, middle - height * 0.2),
            (0.0, middle + height * 0.35),
            D2D1_EXTEND_MODE_CLAMP,
        )?;
        let text: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: Igual que en `lit`.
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

    /// Imagen con esquinas redondeadas y, si se pide, de un solo color.
    pub fn picture(
        &self,
        image: &apps::Icon,
        area: Rect,
        radius: f32,
        tint: Option<Rgb>,
    ) -> Result<()> {
        self.shaped(&self.upload(image)?, area, radius, tint)
    }

    pub(super) fn shaped(
        &self,
        bitmap: &ID2D1Bitmap1,
        area: Rect,
        radius: f32,
        tint: Option<Rgb>,
    ) -> Result<()> {
        // SAFETY: Igual que en `lit`; los valores se copian.
        unsafe {
            let size = bitmap.GetSize();
            let image: ID2D1Image = match tint {
                None => bitmap.cast()?,
                Some(color) => {
                    let effect = self.context.CreateEffect(&CLSID_D2D1ColorMatrix)?;
                    effect.SetInput(0, bitmap, true);
                    effect.SetValue(
                        D2D1_COLORMATRIX_PROP_COLOR_MATRIX.0 as u32,
                        D2D1_PROPERTY_TYPE_UNKNOWN,
                        &bytes(&tinting(color)),
                    )?;
                    effect.GetOutput()?
                }
            };
            let source = D2D1_IMAGE_BRUSH_PROPERTIES {
                sourceRectangle: D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: size.width,
                    bottom: size.height,
                },
                extendModeX: D2D1_EXTEND_MODE_CLAMP,
                extendModeY: D2D1_EXTEND_MODE_CLAMP,
                interpolationMode: D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
            };
            let place = D2D1_BRUSH_PROPERTIES {
                opacity: 1.0,
                transform: Matrix3x2 {
                    M11: area.width() as f32 / size.width,
                    M12: 0.0,
                    M21: 0.0,
                    M22: area.height() as f32 / size.height,
                    M31: area.left as f32,
                    M32: area.top as f32,
                },
            };
            let brush = self
                .context
                .CreateImageBrush(&image, &source, Some(&place))?;
            self.context
                .FillRoundedRectangle(&rounded(area, radius), &brush);
        }
        Ok(())
    }
}

/// Matriz de 5×4 que deja la luz de la imagen y cambia su color. Algo del
/// original se conserva para distinguir unas de otras.
fn tinting(Rgb { r, g, b }: Rgb) -> [f32; 20] {
    const LIGHT: [f32; 3] = [0.30, 0.59, 0.11];
    const KEPT: f32 = 0.18;
    // Lo negro no puede desaparecer sobre un fondo oscuro.
    const FLOOR: f32 = 0.16;
    let mut matrix = [0.0; 20];
    for (input, light) in LIGHT.into_iter().enumerate() {
        for (output, channel) in [r, g, b].into_iter().enumerate() {
            let own = if input == output { KEPT } else { 0.0 };
            matrix[input * 4 + output] = own + light * channel * (1.0 - KEPT) * 1.15;
        }
    }
    matrix[3 * 4 + 3] = 1.0;
    for (output, channel) in [r, g, b].into_iter().enumerate() {
        matrix[4 * 4 + output] = channel * FLOOR;
    }
    matrix
}

fn on_circle(arc: Arc, turn: f32) -> Vector2 {
    let (sin, cos) = (turn * std::f32::consts::TAU).sin_cos();
    point((
        arc.center.0 + arc.radius * sin,
        arc.center.1 - arc.radius * cos,
    ))
}

fn bytes(values: &[f32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_ne_bytes())
        .collect()
}

const fn point((x, y): (f32, f32)) -> Vector2 {
    Vector2 { X: x, Y: y }
}

const fn rounded(area: Rect, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: rect_f(area),
        radiusX: radius,
        radiusY: radius,
    }
}
