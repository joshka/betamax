//! OKLCH conversion for theme-derived surfaces.
//!
//! OKLCH separates perceived lightness, chroma, and hue, so a surface can be darkened or made more
//! colorful while keeping the theme background's own hue.

use libghostty_vt::color::Rgb as RgbColor;

use super::canvas::rgb;
use crate::oklab;

/// A color in OKLCH: lightness `0..=1`, chroma `0..`, and hue in degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Oklch {
    pub(super) lightness: f64,
    pub(super) chroma: f64,
    pub(super) hue: f64,
}

impl Oklch {
    /// Convert an sRGB color to OKLCH.
    pub(super) fn from_rgb(color: RgbColor) -> Self {
        let [lightness, a, b] = oklab::from_rgb([color.r, color.g, color.b]);
        Self {
            lightness,
            chroma: a.hypot(b),
            hue: b.atan2(a).to_degrees(),
        }
    }

    /// Convert to sRGB, clamping out-of-gamut channels.
    pub(super) fn to_rgb(self) -> RgbColor {
        let (sin, cos) = self.hue.to_radians().sin_cos();
        let a = self.chroma * cos;
        let b = self.chroma * sin;
        let l = (self.lightness + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
        let m = (self.lightness - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
        let s = (self.lightness - 0.089_484_177_5 * a - 1.291_485_548_0 * b).powi(3);
        rgb(
            linear_to_srgb(4.076_741_662_1 * l - 3.307_711_591_3 * m + 0.230_969_929_2 * s),
            linear_to_srgb(-1.268_438_004_6 * l + 2.609_757_401_1 * m - 0.341_319_396_5 * s),
            linear_to_srgb(-0.004_196_086_3 * l - 0.703_418_614_7 * m + 1.707_614_701_0 * s),
        )
    }
}

fn linear_to_srgb(value: f64) -> u8 {
    let value = value.clamp(0.0, 1.0);
    let encoded = if value <= 0.003_130_8 {
        12.92 * value
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    };
    (encoded * 255.0).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_srgb_colors() {
        for color in [
            rgb(0, 0, 0),
            rgb(255, 255, 255),
            rgb(0x0f, 0x14, 0x1f),
            rgb(0xfb, 0xf1, 0xc7),
            rgb(0xc2, 0x62, 0x65),
        ] {
            assert_eq!(Oklch::from_rgb(color).to_rgb(), color);
        }
    }

    #[test]
    fn neutral_colors_have_no_chroma() {
        let gray = Oklch::from_rgb(rgb(0x28, 0x28, 0x28));
        assert!(gray.chroma < 1e-4, "{gray:?}");
        assert!((Oklch::from_rgb(rgb(255, 255, 255)).lightness - 1.0).abs() < 1e-4);
    }
}
