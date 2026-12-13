//! Diseños de los widgets: lo que no son filas de una tarjeta.

use anyhow::Result;
use blazon_core::{Rect, color::Rgb};
use blazon_win::media::Media;

use super::{
    content::Gauge,
    view::{Layout, Look},
};
use crate::render::{Arc, Font};

// Medidas en píxeles lógicos.
pub const DIGITS: i32 = 146;
pub const DIAL: i32 = 232;
pub const ARCS: i32 = 124;
pub const RINGS: i32 = 132;
pub const COVER: i32 = 184;
const COVER_BUTTON: i32 = 40;
const COVER_TEXT: i32 = 52;
/// Alto de la carátula con su texto y sus botones.
pub const COVER_ROW: i32 = COVER + COVER_TEXT + COVER_BUTTON;

/// Un indicador en arco deja abierta la parte de abajo. En vueltas.
const ARC_START: f32 = -0.375;
const ARC_TURN: f32 = 0.75;
const SEGMENTS: i32 = 28;
/// Parte de cada tramo que queda vacía.
const SEGMENT_GAP: f32 = 0.3;

impl Layout {
    /// Debajo de la carátula, centrados.
    pub fn cover_buttons(&self, row: Rect) -> [Rect; 3] {
        let side = self.px(COVER_BUTTON);
        let left = (row.left + row.right - side * 3) / 2;
        [0, 1, 2].map(|place| Rect {
            left: left + side * place,
            top: row.bottom - side,
            right: left + side * (place + 1),
            bottom: row.bottom,
        })
    }
}

impl Look<'_> {
    /// Hora enorme, con "a. m." o los segundos aparte si los hay.
    pub fn digits(&self, time: &str, date: &str, area: Rect) -> Result<()> {
        let visible = self.at(area);
        let line = visible.top + self.px(114);
        let above = Rect {
            bottom: line,
            ..visible
        };
        let (number, rest) = split_time(time);
        let scale = self.scale();
        let (width, height) = self.gpu.measure(number, Font::Banner, scale);
        let width = width.ceil() as i32;
        let side = if rest.is_empty() {
            0
        } else {
            self.gpu.measure(rest, Font::Reading, scale).0.ceil() as i32 + self.px(10)
        };
        let left = above.left + (above.width() - width - side) / 2;
        let number_area = Rect {
            left,
            right: left + width,
            ..above
        };
        let colors = if self.end == self.tone {
            (self.text, self.text.mix(self.tone, 0.75))
        } else {
            (self.end, self.tone)
        };
        self.painter
            .label_fading(number, Font::Banner, number_area, colors)?;
        if !rest.is_empty() {
            // A la altura de la base de los números.
            let middle = (above.top + above.bottom) / 2 + (height * 0.17) as i32;
            let rest_area = Rect {
                left: number_area.right + self.px(8),
                top: middle - self.px(16),
                right: number_area.right + side + self.px(4),
                bottom: middle + self.px(16),
            };
            self.painter
                .label(rest, Font::Reading, rest_area, self.tone, 1.0)?;
        }
        let below = Rect {
            top: line,
            ..visible
        };
        self.painter
            .label(&spaced(date), Font::Strong, below, self.tone, 1.0)
    }

    /// Un anillo que se llena con los minutos de la hora.
    pub fn dial(&self, time: &str, date: &str, minute: u32, area: Rect) -> Result<()> {
        let visible = self.at(area);
        let center = center(visible);
        let outer = visible.height().min(visible.width()) as f32 / 2.0 - self.unit(4.0);
        let part = minute as f32 / 60.0;
        for tick in 0..60 {
            let long = tick % 5 == 0;
            let angle = tick as f32 / 60.0;
            let done = angle <= part;
            let length = self.unit(if long { 9.0 } else { 5.0 });
            // Un arco muy corto y muy grueso es una raya hacia el centro.
            let half = self.unit(if long { 0.9 } else { 0.6 }) / outer / std::f32::consts::TAU;
            self.painter.arc(
                Arc {
                    center,
                    radius: outer - length / 2.0,
                    from: angle - half,
                    to: angle + half,
                    thickness: length,
                    round: false,
                },
                if done {
                    (self.tone, self.end)
                } else {
                    (self.text, self.text)
                },
                if done { 0.95 } else { 0.28 },
            )?;
        }
        let radius = outer - self.unit(19.0);
        self.gauge(center, radius, self.unit(4.0), (0.0, 1.0), part, 60)?;
        let inner = radius - self.unit(9.0);
        self.painter
            .ellipse(center, (inner, inner), self.unit(1.0), self.tone, 0.3)?;

        let (number, rest) = split_time(time);
        let middle = (visible.top + visible.bottom) / 2;
        let clock = Rect {
            top: middle - self.px(40),
            bottom: middle + self.px(20),
            ..visible
        };
        self.painter
            .label(number, Font::Dial, clock, self.text, 1.0)?;
        let line = |top: i32| Rect {
            top: middle + self.px(top),
            bottom: middle + self.px(top + 18),
            ..visible
        };
        self.painter
            .label(date, Font::Strong, line(20), self.tone, 1.0)?;
        self.painter
            .label(rest, Font::Small, line(40), self.text, 0.7)
    }

    /// La hora sobre un sol que se deshace en franjas hacia el horizonte.
    pub fn sun(&self, time: &str, date: &str, area: Rect) -> Result<()> {
        // Dónde empieza y acaba cada hueco, de arriba abajo.
        const GAPS: [(f32, f32); 5] = [
            (0.50, 0.515),
            (0.60, 0.625),
            (0.70, 0.735),
            (0.80, 0.845),
            (0.90, 0.955),
        ];
        let visible = self.at(area);
        let (x, y) = center(visible);
        let radius = self.unit(100.0);
        let top = self.end.mix(Rgb::from_bytes(0xFF, 0xD7, 0x5E), 0.85);
        let shade = |at: f32| top.mix(self.tone, at);
        let mut stops = vec![(0.0, shade(0.0), 0.95)];
        for (from, to) in GAPS {
            stops.extend([
                (from, shade(from), 0.95),
                (from, shade(from), 0.0),
                (to, shade(to), 0.0),
                (to, shade(to), 0.95),
            ]);
        }
        stops.push((1.0, shade(1.0), 0.95));
        self.painter
            .disc((x, y - self.unit(12.0)), radius, &stops)?;

        let (number, rest) = split_time(time);
        let middle = y as i32 + self.px(6);
        let clock = Rect {
            top: middle - self.px(48),
            bottom: middle + self.px(48),
            ..visible
        };
        // Oscuro por detrás: el sol es casi tan claro como el texto.
        let offset = self.px(3);
        let behind = Rect {
            left: clock.left + offset,
            top: clock.top + offset,
            right: clock.right + offset,
            bottom: clock.bottom + offset,
        };
        self.painter
            .label(number, Font::Poster, behind, self.back, 0.9)?;
        self.painter
            .label(number, Font::Poster, clock, self.text, 1.0)?;
        let below = Rect {
            top: visible.bottom - self.px(24),
            ..visible
        };
        let line = if rest.is_empty() {
            date.to_owned()
        } else {
            format!("{date}  ·  {rest}")
        };
        self.painter
            .label(&spaced(&line), Font::Strong, below, self.end, 1.0)
    }

    /// Reloj de agujas, con marcas en lugar de números.
    pub fn hands(&self, hour: u32, minute: u32, date: &str, area: Rect) -> Result<()> {
        let visible = self.at(area);
        let center = center(visible);
        let radius = visible.height().min(visible.width()) as f32 / 2.0 - self.unit(3.0);
        let at = |turn: f32, distance: f32| {
            let (sin, cos) = (turn * std::f32::consts::TAU).sin_cos();
            (center.0 + distance * sin, center.1 - distance * cos)
        };
        for (reach, width, opacity) in [(radius, 1.5, 0.9), (radius - self.unit(5.0), 0.8, 0.4)] {
            self.painter
                .ellipse(center, (reach, reach), self.unit(width), self.tone, opacity)?;
        }
        for mark in 0..60 {
            let turn = mark as f32 / 60.0;
            let (length, width, opacity) = match mark % 15 {
                0 => (16.0, 2.4, 1.0),
                _ if mark % 5 == 0 => (10.0, 1.4, 0.9),
                _ => (4.0, 0.8, 0.4),
            };
            let outer = radius - self.unit(11.0);
            let inner = outer - self.unit(length);
            self.painter.line(
                at(turn, inner),
                at(turn, outer),
                self.unit(width),
                self.tone,
                opacity,
            )?;
        }
        let minutes = minute as f32 / 60.0;
        let hours = (hour % 12) as f32 / 12.0 + minutes / 12.0;
        let (aside, below) = date_spot(hours, minutes);
        let (x, y) = (self.px(aside * 52), self.px(below * 42));
        let label = Rect {
            left: visible.left + x,
            top: center.1 as i32 + y - self.px(10),
            right: visible.right + x,
            bottom: center.1 as i32 + y + self.px(10),
        };
        self.painter
            .label(date, Font::Small, label, self.text, 0.8)?;

        let tail = -self.unit(14.0);
        for (turn, reach, width, color) in [
            (hours, radius * 0.5, 4.2, self.text),
            (minutes, radius * 0.76, 2.4, self.text),
        ] {
            let reach = at(turn, reach);
            self.painter
                .line(at(turn, tail), reach, self.unit(width), color, 1.0)?;
        }
        let hub = self.unit(4.5);
        self.painter
            .ellipse(center, (hub, hub), 0.0, self.tone, 1.0)
    }

    /// Un arco por dato, uno al lado del otro.
    pub fn arcs(&self, gauges: &[Gauge], area: Rect) -> Result<()> {
        let visible = self.at(area);
        let count = gauges.len().max(1) as i32;
        for (index, gauge) in (0..).zip(gauges) {
            let cell = Rect {
                left: visible.left + visible.width() * index / count,
                right: visible.left + visible.width() * (index + 1) / count,
                ..visible
            };
            let radius = self.unit(40.0);
            let center = (
                (cell.left + cell.right) as f32 / 2.0,
                cell.top as f32 + self.unit(50.0),
            );
            let part = gauge.percent.min(100) as f32 / 100.0;
            let sweep = (ARC_START, ARC_TURN);
            self.gauge(center, radius, self.unit(7.0), sweep, part, SEGMENTS)?;
            let number = Rect {
                top: cell.top + self.px(30),
                bottom: cell.top + self.px(68),
                ..cell
            };
            let text = gauge.percent.to_string();
            self.painter
                .label(&text, Font::Reading, number, self.text, 1.0)?;
            let sign = Rect {
                top: cell.top + self.px(68),
                bottom: cell.top + self.px(84),
                ..cell
            };
            self.painter.label("%", Font::Small, sign, self.tone, 0.9)?;
            let name = Rect {
                top: cell.top + self.px(98),
                bottom: cell.top + self.px(118),
                ..cell
            };
            self.painter
                .label(gauge.name, Font::Caption, name, self.text, 0.85)?;
        }
        Ok(())
    }

    /// Anillos uno dentro de otro, con su leyenda al lado.
    pub fn rings(&self, gauges: &[Gauge], area: Rect) -> Result<()> {
        let visible = self.at(area);
        let radius = self.unit(56.0);
        let center = (
            visible.left as f32 + radius + self.unit(6.0),
            (visible.top + visible.bottom) as f32 / 2.0,
        );
        let left = visible.left + self.px(138);
        let height = self.px(34);
        let top = (visible.top + visible.bottom - height * gauges.len() as i32) / 2;
        for (index, gauge) in (0..).zip(gauges) {
            let part = gauge.percent.min(100) as f32 / 100.0;
            let radius = radius - self.unit(15.0) * index as f32;
            self.gauge(center, radius, self.unit(8.0), (0.0, 1.0), part, 40)?;
            let line = Rect {
                left,
                top: top + height * index,
                right: visible.right,
                bottom: top + height * (index + 1),
            };
            let number = format!("{} %", gauge.percent);
            let end = self.right_label(&number, Font::Number, line, self.tone, 1.0)?;
            let name = Rect {
                right: end - self.px(6),
                ..line
            };
            self.painter
                .label(gauge.name, Font::Hint, name, self.text, 0.85)?;
        }
        Ok(())
    }

    /// `sweep` es dónde empieza y cuánto ocupa el recorrido entero, en vueltas.
    fn gauge(
        &self,
        center: (f32, f32),
        radius: f32,
        thickness: f32,
        (start, turn): (f32, f32),
        part: f32,
        segments: i32,
    ) -> Result<()> {
        let arc = |from: f32, to: f32, round: bool| Arc {
            center,
            radius,
            from: start + turn * from,
            to: start + turn * to,
            thickness,
            round,
        };
        if !self.style.segments {
            let rest = (self.text, self.text);
            self.painter.arc(arc(0.0, 1.0, true), rest, 0.16)?;
            let colors = (self.tone, self.end);
            return self.painter.arc(arc(0.0, part, true), colors, 1.0);
        }
        let lit = (part * segments as f32).round() as i32;
        for index in 0..segments {
            let from = index as f32 / segments as f32;
            let to = from + (1.0 - SEGMENT_GAP) / segments as f32;
            let opacity = if index < lit { 1.0 } else { 0.2 };
            self.painter
                .arc(arc(from, to, false), (self.tone, self.tone), opacity)?;
        }
        Ok(())
    }

    pub fn cover(&self, media: &Media, area: Rect) -> Result<()> {
        let visible = self.at(area);
        let side = self.px(COVER);
        let left = visible.left + (visible.width() - side) / 2;
        let picture = Rect {
            left,
            top: visible.top,
            right: left + side,
            bottom: visible.top + side,
        };
        let radius = if self.style.brackets {
            0.0
        } else {
            self.unit(14.0)
        };
        match &media.cover {
            Some(image) => {
                let tint = self.style.tinted.then_some(self.tone);
                self.painter.picture(image, picture, radius, tint)?;
            }
            None => {
                self.painter.fill(picture, radius, self.tone, 0.16)?;
                self.painter.glyph('\u{E8D6}', picture, self.tone)?;
            }
        }
        self.places(media, picture)?;
        if self.style.brackets {
            let around = picture.inset(-self.px(6));
            self.painter.brackets(around, self.px(18), self.tone, 0.9)?;
        }
        let line = |top: i32, height: i32| Rect {
            top: picture.bottom + self.px(top),
            bottom: picture.bottom + self.px(top + height),
            ..visible
        };
        self.painter
            .label(&media.title, Font::Name, line(10, 22), self.text, 1.0)?;
        self.painter
            .label(&media.artist, Font::Caption, line(31, 18), self.tone, 1.0)?;
        self.media_buttons(media, self.layout.cover_buttons(area))
    }

    /// Un punto por aplicación que reproduce algo, al pie de la carátula: con la
    /// rueda se pasa de una a otra.
    pub fn places(&self, media: &Media, cover: Rect) -> Result<()> {
        let (place, count) = media.place;
        if count < 2 {
            return Ok(());
        }
        let (dot, gap) = (self.px(5).max(2), self.px(4).max(2));
        let width = count as i32 * (dot + gap) + gap;
        let left = cover.left + (cover.width() - width) / 2;
        let bottom = cover.bottom - self.px(4);
        let back = Rect {
            left,
            top: bottom - dot - gap * 2,
            right: left + width,
            bottom,
        };
        let radius = back.height() as f32 / 2.0;
        let dark = Rgb::from_bytes(0, 0, 0);
        self.painter.fill(back, radius, dark, 0.55)?;
        for index in 0..count {
            let left = back.left + gap + index as i32 * (dot + gap);
            let area = Rect {
                left,
                top: back.top + gap,
                right: left + dot,
                bottom: back.top + gap + dot,
            };
            let (color, opacity) = if index == place {
                (self.tone, 1.0)
            } else {
                (Rgb::from_bytes(255, 255, 255), 0.5)
            };
            self.painter.fill(area, dot as f32 / 2.0, color, opacity)?;
        }
        Ok(())
    }

    /// Botones de control; las zonas son las mismas que se dibujan.
    pub fn media_buttons(&self, media: &Media, buttons: [Rect; 3]) -> Result<()> {
        let play = if media.playing {
            '\u{E769}'
        } else {
            '\u{E768}'
        };
        for (area, symbol) in buttons.into_iter().zip(['\u{E892}', play, '\u{E893}']) {
            let button = self.at(area);
            let hover = self.hovers(area);
            if hover {
                let radius = button.height() as f32 / 2.0;
                self.painter.fill(button, radius, self.text, 0.12)?;
            }
            let color = if hover { self.tone } else { self.text };
            self.painter.glyph(symbol, button, color)?;
        }
        Ok(())
    }

    /// Nombre de una sección sin tarjeta: letras separadas y una línea fina.
    pub fn bare_title(&self, title: &str, area: Rect) -> Result<()> {
        let visible = self.at(area);
        let text = spaced(title);
        let line = Rect {
            bottom: visible.top + self.px(24),
            ..visible
        };
        let width = self.gpu.measure(&text, Font::Heading, self.scale()).0;
        self.painter
            .label(&text, Font::Heading, line, self.tone, 1.0)?;
        let middle = (line.top + line.bottom) / 2;
        let rule = Rect {
            left: line.left + width.ceil() as i32 + self.px(10),
            top: middle,
            right: line.right,
            bottom: middle + self.px(1),
        };
        if rule.width() > 0 {
            let stops: [(f32, Rgb, f32); 2] = [(0.0, self.tone, 0.6), (1.0, self.tone, 0.0)];
            self.painter.gradient_along(rule, 0.0, &stops)?;
        }
        Ok(())
    }

    fn unit(&self, logical: f32) -> f32 {
        logical * self.scale()
    }
}

/// La hora por un lado y lo que la sigue, como "p. m.", por otro.
fn split_time(time: &str) -> (&str, &str) {
    let end = time.find(|letter: char| !letter.is_ascii_digit() && letter != ':' && letter != '.');
    match end {
        Some(end) if end > 0 => (&time[..end], time[end..].trim()),
        _ => (time, ""),
    }
}

/// En mayúsculas, con aire entre las letras.
fn spaced(text: &str) -> String {
    let mut spaced = String::with_capacity(text.len() * 4);
    for letter in text.to_uppercase().chars() {
        if !spaced.is_empty() {
            spaced.push('\u{2009}');
        }
        spaced.push(letter);
    }
    spaced
}

const fn center(area: Rect) -> (f32, f32) {
    (
        (area.left + area.right) as f32 / 2.0,
        (area.top + area.bottom) as f32 / 2.0,
    )
}

/// Dónde poner la fecha del reloj de agujas, en pasos a la derecha y hacia
/// abajo: el primer hueco que las agujas dejan libre.
fn date_spot(hours: f32, minutes: f32) -> (i32, i32) {
    let room = |spot: f32| {
        let apart = |hand: f32| ((hand - spot + 1.5).rem_euclid(1.0) - 0.5).abs();
        apart(hours).min(apart(minutes))
    };
    [
        (0.5, (0, 1)),
        (0.0, (0, -1)),
        (0.25, (1, 0)),
        (0.75, (-1, 0)),
    ]
    .into_iter()
    .find(|(spot, _)| room(*spot) >= 0.124)
    .map_or((0, 1), |(_, step)| step)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hour_stands_apart_from_its_suffix() {
        assert_eq!(split_time("03:37 PM"), ("03:37", "PM"));
        assert_eq!(split_time("3:37\u{202F}p. m."), ("3:37", "p. m."));
        assert_eq!(split_time("15:37"), ("15:37", ""));
        assert_eq!(split_time("PM 3:37"), ("PM 3:37", ""));
    }
}
