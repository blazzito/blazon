//! Paleta de la interfaz a partir de un solo color.
//!
//! Se trabaja en OKLCH, donde la claridad es la que percibe el ojo: fijándola
//! por papel (fondo, texto, acento) el contraste no depende del tono elegido.

use std::f32::consts::TAU;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rgb {
    pub r: f32,
    pub g: f32,
    pub b: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub background: Rgb,
    pub text: Rgb,
    pub accent: Rgb,
    pub attention: Rgb,
    /// Donde acaban los degradados que empiezan en el acento, si el tema
    /// tiene dos colores.
    pub second: Option<Rgb>,
    /// Cuánto se separan los tonos de unas secciones y otras, de 0 a 1.
    pub variety: f32,
}

impl Palette {
    /// Pariente del acento con otro tono, para distinguir secciones. `turn` es
    /// la parte de la rueda de color que se avanza.
    pub fn tone(&self, turn: f32) -> Rgb {
        let Lch { l, c, h } = self.accent.lch();
        let h = h + turn * self.variety * TAU;
        Lch { l, c, h }.rgb()
    }

    /// Lo que mejor se lee sobre `attention`: el fondo o el texto.
    pub fn on_attention(&self) -> Rgb {
        let light = |color: Rgb| color.lch().l;
        let distance = |color| (light(color) - light(self.attention)).abs();
        if distance(self.background) > distance(self.text) {
            self.background
        } else {
            self.text
        }
    }
}

/// Claridad de 0 a 1, intensidad del color y tono en radianes.
#[derive(Clone, Copy, Debug)]
struct Lch {
    l: f32,
    c: f32,
    h: f32,
}

/// Por debajo de esta intensidad, un color se ve gris.
const GRAY: f32 = 0.03;
const ORANGE: f32 = 1.15;

impl Rgb {
    pub fn from_bytes(r: u8, g: u8, b: u8) -> Self {
        Self {
            r: f32::from(r) / 255.0,
            g: f32::from(g) / 255.0,
            b: f32::from(b) / 255.0,
        }
    }

    /// `#rrggbb`.
    pub fn from_hex(text: &str) -> Option<Self> {
        let digits = text.strip_prefix('#')?;
        if digits.len() != 6 || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        let value = u32::from_str_radix(digits, 16).ok()?;
        let [_, r, g, b] = value.to_be_bytes();
        Some(Self::from_bytes(r, g, b))
    }

    pub fn to_hex(self) -> String {
        let byte = |channel: f32| (channel.clamp(0.0, 1.0) * 255.0).round() as u8;
        format!(
            "#{:02x}{:02x}{:02x}",
            byte(self.r),
            byte(self.g),
            byte(self.b)
        )
    }

    /// Tono, intensidad y brillo, de 0 a 1.
    pub fn hsv(self) -> (f32, f32, f32) {
        let (r, g, b) = (self.r, self.g, self.b);
        let high = r.max(g).max(b);
        let range = high - r.min(g).min(b);
        if range < 0.001 {
            return (0.0, 0.0, high);
        }
        let turn = if high == r {
            (g - b) / range
        } else if high == g {
            (b - r) / range + 2.0
        } else {
            (r - g) / range + 4.0
        };
        ((turn / 6.0).rem_euclid(1.0), range / high, high)
    }

    pub fn from_hsv((h, s, v): (f32, f32, f32)) -> Self {
        let channel = |offset: f32| {
            let at = (h * 6.0 + offset).rem_euclid(6.0);
            v - v * s * at.min(4.0 - at).clamp(0.0, 1.0)
        };
        Self {
            r: channel(5.0),
            g: channel(3.0),
            b: channel(1.0),
        }
    }

    /// `amount` es la parte de `other`, de 0 a 1.
    pub fn mix(self, other: Self, amount: f32) -> Self {
        let blend = |a: f32, b: f32| a + (b - a) * amount;
        Self {
            r: blend(self.r, other.r),
            g: blend(self.g, other.g),
            b: blend(self.b, other.b),
        }
    }

    /// La que percibe el ojo, de 0 a 1.
    pub fn lightness(self) -> f32 {
        self.lch().l
    }

    fn lch(self) -> Lch {
        let [r, g, b] = [self.r, self.g, self.b].map(to_linear);
        let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
        let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
        let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
        let a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
        let blue = 0.025_904_038 * l + 0.782_771_77 * m - 0.808_675_77 * s;
        Lch {
            l: 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
            c: a.hypot(blue),
            h: blue.atan2(a).rem_euclid(TAU),
        }
    }
}

impl Lch {
    /// Si el color no cabe en la pantalla, se apaga hasta que quepa: cambiar
    /// la claridad rompería el contraste, y recortar canales, el tono.
    fn rgb(self) -> Rgb {
        let mut color = self;
        loop {
            let channels = color.linear();
            let fits = channels.iter().all(|v| (-0.0005..=1.0005).contains(v));
            if fits || color.c < 0.001 {
                let [r, g, b] = channels.map(|v| from_linear(v.clamp(0.0, 1.0)));
                return Rgb { r, g, b };
            }
            color.c *= 0.95;
        }
    }

    fn linear(self) -> [f32; 3] {
        let (a, b) = (self.c * self.h.cos(), self.c * self.h.sin());
        let l = (self.l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
        let m = (self.l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
        let s = (self.l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
        [
            4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
            -1.268_438 * l + 2.609_757_4 * m - 0.341_319_4 * s,
            -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
        ]
    }
}

impl Palette {
    /// `seed` da el tono; con un gris, la interfaz queda neutra. `tint` va de
    /// 0 (fondo gris) a 1 (fondo claramente teñido).
    pub fn new(seed: Rgb, light: bool, tint: f32) -> Self {
        let seed = seed.lch();
        // Los colores casi negros o blancos tienen tono pero poca intensidad.
        let colorful = seed.c >= GRAY;
        let strength = if colorful {
            seed.c.clamp(0.10, 0.17)
        } else {
            0.0
        };
        let shade = |l, c, h| Lch { l, c, h }.rgb();
        let tint = if colorful { tint * 0.045 } else { 0.0 };
        if light {
            Self {
                background: shade(0.95, tint * 0.7, seed.h),
                text: shade(0.24, tint * 0.7, seed.h),
                accent: shade(0.52, strength, seed.h),
                attention: shade(0.58, 0.15, ORANGE),
                second: None,
                variety: 1.0,
            }
        } else {
            Self {
                background: shade(0.18, tint, seed.h),
                text: shade(0.95, tint * 0.3, seed.h),
                accent: shade(0.78, strength, seed.h),
                attention: shade(0.80, 0.14, ORANGE),
                second: None,
                variety: 1.0,
            }
        }
    }
}

/// Color más representativo de una imagen: el tono que más abunda, dando más
/// peso a lo intenso. `None` si es prácticamente gris.
pub fn dominant(pixels: impl IntoIterator<Item = Rgb>) -> Option<Rgb> {
    const BINS: usize = 36;
    // Por tono: peso y sumas ponderadas de claridad, a y b.
    let mut bins = [[0.0f32; 4]; BINS];
    let mut total = 0.0;
    for pixel in pixels {
        total += 1.0;
        let Lch { l, c, h } = pixel.lch();
        if c < GRAY || !(0.15..0.97).contains(&l) {
            continue;
        }
        let bin = ((h / TAU * BINS as f32) as usize).min(BINS - 1);
        for (sum, value) in bins[bin].iter_mut().zip([1.0, l, c * h.cos(), c * h.sin()]) {
            *sum += value * c;
        }
    }
    let window = |center: usize| {
        let mut sums = [0.0f32; 4];
        for offset in [BINS - 1, 0, 1] {
            for (sum, value) in sums.iter_mut().zip(bins[(center + offset) % BINS]) {
                *sum += value;
            }
        }
        sums
    };
    let best = (0..BINS).map(window).max_by(|a, b| a[0].total_cmp(&b[0]))?;
    let [weight, l, a, b] = best;
    // Menos de un 1 % de la imagen con color no la representa.
    if weight <= total * 0.01 * 0.1 {
        return None;
    }
    let (a, b) = (a / weight, b / weight);
    let color = Lch {
        l: l / weight,
        c: a.hypot(b),
        h: b.atan2(a),
    };
    Some(color.rgb())
}

fn to_linear(channel: f32) -> f32 {
    if channel <= 0.040_45 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

fn from_linear(channel: f32) -> f32 {
    if channel <= 0.003_130_8 {
        channel * 12.92
    } else {
        1.055 * channel.powf(1.0 / 2.4) - 0.055
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Contraste según WCAG, de 1 a 21.
    fn contrast(a: Rgb, b: Rgb) -> f32 {
        let luminance = |color: Rgb| {
            0.2126 * to_linear(color.r) + 0.7152 * to_linear(color.g) + 0.0722 * to_linear(color.b)
        };
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    fn hue_distance(a: Rgb, b: Rgb) -> f32 {
        let difference = (a.lch().h - b.lch().h).abs();
        difference.min(TAU - difference)
    }

    #[test]
    fn hex_round_trips() {
        for text in ["#7aa2f7", "#000000", "#ffffff"] {
            assert_eq!(Rgb::from_hex(text).unwrap().to_hex(), text);
        }
        for wrong in ["7aa2f7", "#7aa2f", "#7aa2fg", "#+aa2f7", ""] {
            assert_eq!(Rgb::from_hex(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn every_hue_is_readable_in_both_modes() {
        for degrees in (0..360).step_by(10) {
            let seed = Lch {
                l: 0.6,
                c: 0.15,
                h: (degrees as f32).to_radians(),
            };
            for light in [false, true] {
                let palette = Palette::new(seed.rgb(), light, 1.0);
                let on_background = |color| contrast(color, palette.background);
                assert!(on_background(palette.text) > 10.0, "texto, {degrees}°");
                assert!(on_background(palette.accent) > 4.0, "acento, {degrees}°");
                assert!(on_background(palette.attention) > 3.0, "aviso, {degrees}°");
            }
        }
    }

    #[test]
    fn accent_keeps_the_hue_even_from_a_dark_seed() {
        for text in ["#000519", "#c03060", "#1f7a4d"] {
            let seed = Rgb::from_hex(text).unwrap();
            let accent = Palette::new(seed, false, 1.0).accent;
            assert!(hue_distance(seed, accent) < 0.1, "{text}");
        }
    }

    #[test]
    fn gray_seed_gives_a_neutral_palette() {
        let palette = Palette::new(Rgb::from_hex("#808080").unwrap(), false, 1.0);
        assert!(palette.accent.lch().c < 0.01);
        assert!(palette.background.lch().c < 0.01);
    }

    #[test]
    fn dominant_color_ignores_gray_areas() {
        let gray = Rgb::from_hex("#202020").unwrap();
        let teal = Rgb::from_hex("#1fa39a").unwrap();
        let red = Rgb::from_hex("#c03030").unwrap();
        let image = [(gray, 70), (teal, 25), (red, 5)]
            .into_iter()
            .flat_map(|(color, count)| std::iter::repeat_n(color, count));
        assert!(hue_distance(dominant(image).unwrap(), teal) < 0.05);
        assert_eq!(dominant(std::iter::repeat_n(gray, 100)), None);
        assert_eq!(dominant([]), None);
    }

    #[test]
    fn picked_colors_survive_a_round_trip() {
        for hex in [
            "#ff5fa8", "#3fe0ff", "#0e0d0b", "#ffffff", "#808080", "#00ff10",
        ] {
            let color = Rgb::from_hex(hex).unwrap();
            assert_eq!(Rgb::from_hsv(color.hsv()).to_hex(), hex);
        }
    }
}
