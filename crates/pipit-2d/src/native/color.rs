//! Straight-alpha colors. Transfer functions affect RGB only; mixing and
//! premultiplication operate in linear light, never on encoded components.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LinearRgba {
    pub red: f32,
    pub green: f32,
    pub blue: f32,
    pub alpha: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Srgba {
    pub red: f32,
    pub green: f32,
    pub blue: f32,
    pub alpha: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Color {
    Srgba(Srgba),
    LinearRgba(LinearRgba),
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct InvalidHex;

fn decode(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn encode(c: f32) -> f32 {
    if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1. / 2.4) - 0.055
    }
}

impl Srgba {
    pub const fn new(red: f32, green: f32, blue: f32, alpha: f32) -> Self {
        Self {
            red,
            green,
            blue,
            alpha,
        }
    }

    pub fn to_linear(self) -> LinearRgba {
        LinearRgba::new(
            decode(self.red),
            decode(self.green),
            decode(self.blue),
            self.alpha,
        )
    }
}

impl LinearRgba {
    pub const WHITE: Self = Self::new(1., 1., 1., 1.);

    pub const fn new(red: f32, green: f32, blue: f32, alpha: f32) -> Self {
        Self {
            red,
            green,
            blue,
            alpha,
        }
    }

    pub fn to_srgba(self) -> Srgba {
        Srgba::new(
            encode(self.red),
            encode(self.green),
            encode(self.blue),
            self.alpha,
        )
    }

    pub fn to_linear_array(self) -> [f32; 4] {
        [self.red, self.green, self.blue, self.alpha]
    }

    /// Ready for `QuadInstance::color`, not `with_tint` (which premultiplies itself).
    pub fn premultiplied(self) -> [f32; 4] {
        let [r, g, b, a] = self.to_linear_array();
        [r * a, g * a, b * a, a]
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        let mix = |a, b| a + (b - a) * t;
        Self::new(
            mix(self.red, other.red),
            mix(self.green, other.green),
            mix(self.blue, other.blue),
            mix(self.alpha, other.alpha),
        )
    }
}

impl Color {
    pub const fn srgb(r: f32, g: f32, b: f32) -> Self {
        Self::srgba(r, g, b, 1.)
    }
    pub const fn srgba(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self::Srgba(Srgba::new(r, g, b, a))
    }
    pub const fn linear_rgba(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self::LinearRgba(LinearRgba::new(r, g, b, a))
    }
    pub fn srgba_u8(r: u8, g: u8, b: u8, a: u8) -> Self {
        let [r, g, b, a] = [r, g, b, a].map(|v| f32::from(v) / 255.);
        Self::srgba(r, g, b, a)
    }

    /// RGB, RGBA, RRGGBB or RRGGBBAA, optionally prefixed with `#`.
    pub fn hex(input: &str) -> Result<Self, InvalidHex> {
        let digits = input.strip_prefix('#').unwrap_or(input);
        let width = match digits.len() {
            3 | 4 => 1,
            6 | 8 => 2,
            _ => return Err(InvalidHex),
        };
        if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(InvalidHex);
        }
        let mut rgba = [255; 4];
        for (i, start) in (0..digits.len()).step_by(width).enumerate() {
            let value =
                u8::from_str_radix(&digits[start..start + width], 16).map_err(|_| InvalidHex)?;
            rgba[i] = if width == 1 { value * 17 } else { value };
        }
        let [r, g, b, a] = rgba;
        Ok(Self::srgba_u8(r, g, b, a))
    }

    pub fn with_alpha(self, alpha: f32) -> Self {
        match self {
            Self::Srgba(c) => Self::Srgba(Srgba { alpha, ..c }),
            Self::LinearRgba(c) => Self::LinearRgba(LinearRgba { alpha, ..c }),
        }
    }
    pub fn to_linear(self) -> LinearRgba {
        match self {
            Self::Srgba(c) => c.to_linear(),
            Self::LinearRgba(c) => c,
        }
    }
    pub fn to_srgba(self) -> Srgba {
        match self {
            Self::Srgba(c) => c,
            Self::LinearRgba(c) => c.to_srgba(),
        }
    }
    pub fn to_linear_array(self) -> [f32; 4] {
        self.to_linear().to_linear_array()
    }
    pub fn premultiplied(self) -> [f32; 4] {
        self.to_linear().premultiplied()
    }
    pub fn lerp(self, other: Self, t: f32) -> Self {
        Self::LinearRgba(self.to_linear().lerp(other.to_linear(), t))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iec_transfer_and_straight_alpha() {
        for (encoded, linear) in [
            (0., 0.),
            (0.04045, 0.003130805),
            (0.5, 0.21404114),
            (1., 1.),
        ] {
            let color = Color::srgba(encoded, encoded, encoded, 0.23);
            let [r, g, b, a] = color.to_linear_array();
            assert!((r - linear).abs() < 1e-7 && r == g && g == b);
            let back = color.to_linear().to_srgba();
            assert!((back.red - encoded).abs() < 1e-6);
            assert_eq!((a, back.alpha), (0.23, 0.23));
        }
        assert_eq!(encode(0.0031308), 0.0031308 * 12.92);
        assert_eq!(decode(0.04045), 0.04045 / 12.92);
    }

    #[test]
    fn parse_and_mix_before_premultiplication() {
        assert_eq!(Color::hex("#aBcD"), Color::hex("aabbccdd"));
        assert_eq!(Color::hex("ff0000"), Ok(Color::srgba_u8(255, 0, 0, 255)));
        for bad in ["", "水", "##123", "0+10", "abcde"] {
            assert!(Color::hex(bad).is_err());
        }
        let black = Color::srgb(0., 0., 0.);
        let half = black
            .lerp(Color::hex("#fff").unwrap(), 0.5)
            .with_alpha(0.25);
        assert_eq!(half.premultiplied(), [0.125, 0.125, 0.125, 0.25]);
    }
}
