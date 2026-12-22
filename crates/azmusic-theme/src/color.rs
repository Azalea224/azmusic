// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! An sRGB colour with alpha.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// A colour could not be parsed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0:?} is not a colour: write #rrggbb or #rrggbbaa")]
pub struct ColorError(pub String);

/// An sRGB colour with alpha. Written `#rrggbb` or `#rrggbbaa`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Color {
    /// Red.
    pub r: u8,
    /// Green.
    pub g: u8,
    /// Blue.
    pub b: u8,
    /// Opacity, 255 is solid.
    pub a: u8,
}

impl Color {
    /// A solid colour.
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    /// Perceived brightness from 0.0 (black) to 1.0 (white), by the WCAG
    /// relative-luminance formula.
    pub fn luminance(self) -> f32 {
        let linear = |c: u8| {
            let c = f32::from(c) / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(self.r) + 0.7152 * linear(self.g) + 0.0722 * linear(self.b)
    }

    /// This colour moved towards `other`: 0.0 leaves it as it is, 1.0
    /// gives `other`. Used to make the colours a desktop does not say,
    /// such as a hairline between its background and its text.
    #[must_use]
    pub fn mix(self, other: Self, amount: f32) -> Self {
        let amount = amount.clamp(0.0, 1.0);
        let channel = |from: u8, to: u8| {
            let value = f32::from(from) + (f32::from(to) - f32::from(from)) * amount;
            // The clamp keeps the value within a byte, so the cast is exact.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            {
                value.round().clamp(0.0, 255.0) as u8
            }
        };
        Self {
            r: channel(self.r, other.r),
            g: channel(self.g, other.g),
            b: channel(self.b, other.b),
            a: 255,
        }
    }

    /// How well this colour stands out against `other`, by the WCAG
    /// formula: 1.0 is none at all and 21.0 is black on white.
    pub fn contrast(self, other: Self) -> f32 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// Black or white, whichever is easier to read on top of this colour.
    pub fn readable_on(self) -> Self {
        let (dark, light) = (Self::rgb(0x10, 0x10, 0x10), Self::rgb(255, 255, 255));
        if dark.contrast(self) >= light.contrast(self) {
            dark
        } else {
            light
        }
    }
}

impl fmt::Display for Color {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02x}{:02x}{:02x}", self.r, self.g, self.b)?;
        if self.a != 255 {
            write!(f, "{:02x}", self.a)?;
        }
        Ok(())
    }
}

impl FromStr for Color {
    type Err = ColorError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let error = || ColorError(s.to_owned());
        let hex = s.trim().strip_prefix('#').ok_or_else(error)?;
        if !(hex.len() == 6 || hex.len() == 8) || !hex.is_ascii() {
            return Err(error());
        }
        let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| error());
        Ok(Self {
            r: byte(0)?,
            g: byte(2)?,
            b: byte(4)?,
            a: if hex.len() == 8 { byte(6)? } else { 255 },
        })
    }
}

impl TryFrom<String> for Color {
    type Error = ColorError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        value.parse()
    }
}

impl From<Color> for String {
    fn from(value: Color) -> Self {
        value.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_prints_hex() {
        let c: Color = "#B0b0B0".parse().expect("valid");
        assert_eq!(c, Color::rgb(0xb0, 0xb0, 0xb0));
        assert_eq!(c.to_string(), "#b0b0b0");
        let translucent: Color = "#11223380".parse().expect("valid");
        assert_eq!(translucent.a, 0x80);
        assert_eq!(translucent.to_string(), "#11223380");
    }

    #[test]
    fn rejects_everything_else() {
        for bad in ["b0b0b0", "#fff", "#gggggg", "red", "#1234567", "#ééé"] {
            assert!(bad.parse::<Color>().is_err(), "{bad} should not parse");
        }
    }

    #[test]
    fn picks_readable_text() {
        assert_eq!(
            Color::rgb(255, 255, 255).readable_on(),
            Color::rgb(0x10, 0x10, 0x10)
        );
        assert_eq!(
            Color::rgb(20, 20, 60).readable_on(),
            Color::rgb(255, 255, 255)
        );
    }
}
