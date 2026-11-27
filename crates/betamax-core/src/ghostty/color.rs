//! Color helpers shared by Ghostty theme loading, rasterization, and state snapshots.

use libghostty_vt::color::Rgb as RgbColor;

use crate::{DiagnosticCode, Error, Result};

/// Construct an RGB color.
pub(super) const fn rgb(r: u8, g: u8, b: u8) -> RgbColor {
    RgbColor { r, g, b }
}

/// Format an RGB color as lowercase `#RRGGBB`.
pub(super) fn hex_color(color: RgbColor) -> String {
    format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b)
}

/// Return the linear-sRGB relative luminance used to compare how light two colors are.
pub(crate) fn relative_luminance(color: RgbColor) -> f64 {
    let linear = |channel| {
        let encoded = f64::from(channel) / 255.0;
        if encoded <= 0.04045 {
            encoded / 12.92
        } else {
            ((encoded + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
}

/// Parse a strict `#RRGGBB` color used by theme loading.
pub(super) fn parse_hex_color(value: &str) -> Result<RgbColor> {
    let value = value.trim();
    let value = value.strip_prefix('#').ok_or_else(|| {
        Error::new(
            DiagnosticCode::InvalidTheme,
            format!("theme color must start with `#`: {value}"),
        )
    })?;
    let invalid = || {
        Error::new(
            DiagnosticCode::InvalidTheme,
            format!("theme color must be #rrggbb: #{value}"),
        )
    };
    if value.len() != 6 || !value.is_ascii() {
        return Err(invalid());
    }
    let channel =
        |start: usize| u8::from_str_radix(&value[start..start + 2], 16).map_err(|_| invalid());
    Ok(rgb(channel(0)?, channel(2)?, channel(4)?))
}
