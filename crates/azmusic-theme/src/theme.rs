// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The token set and theme files.

use serde::{Deserialize, Serialize};

use crate::Color;

const DARK: &str = include_str!("../../../themes/dark.toml");
const LIGHT: &str = include_str!("../../../themes/light.toml");

/// A theme file could not be used.
#[derive(Debug, thiserror::Error)]
pub enum ThemeError {
    /// The file is not valid TOML, or a token has the wrong type or an
    /// unreadable colour. The message names the line and key.
    #[error("{0}")]
    Parse(#[from] toml::de::Error),
    /// `inherits` names a theme that is not there.
    #[error(
        "unknown base theme {0:?}: inherit from \"dark\", \"light\", \"system\" or another built-in theme"
    )]
    UnknownBase(String),
}

impl ThemeError {
    /// The error in one line, for showing beside a setting: the line of
    /// `source` it is on, when that is known, then what is wrong.
    pub fn in_one_line(&self, source: &str) -> String {
        let Self::Parse(error) = self else {
            return self.to_string();
        };
        let line = error.span().map(|span| {
            let before = &source.as_bytes()[..span.start.min(source.len())];
            before.iter().filter(|byte| **byte == b'\n').count() + 1
        });
        match line {
            Some(line) => format!("line {line}: {}", error.message()),
            None => error.message().to_owned(),
        }
    }
}

/// Whether a theme is dark or light. Decides which built-in theme fills in
/// missing tokens, and which one "follow the system" picks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scheme {
    /// Light text on dark surfaces.
    #[default]
    Dark,
    /// Dark text on light surfaces.
    Light,
}

/// Colour tokens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Palette {
    /// The window background.
    pub background: Color,
    /// Cards, the sidebar and the player bar.
    pub surface: Color,
    /// Hovered and selected rows, menus, popovers.
    pub surface_raised: Color,
    /// Hairlines and outlines.
    pub border: Color,
    /// Primary text.
    pub text: Color,
    /// Secondary text: artist names, timestamps, hints.
    pub text_muted: Color,
    /// Links, progress, focus rings and primary buttons.
    pub accent: Color,
    /// Text and icons drawn on top of the accent.
    pub on_accent: Color,
    /// Errors and destructive actions.
    pub danger: Color,
}

/// Type tokens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Typography {
    /// Font family. Empty uses the system font.
    pub family: String,
    /// Body text size in pixels. Other sizes scale from this.
    pub base_size: u32,
}

/// Shape tokens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shape {
    /// Corner radius in pixels.
    pub radius: u32,
    /// The base spacing unit in pixels. Gaps and padding are multiples of it.
    pub spacing: u32,
}

/// An accent colour a theme suggests, beside the one it uses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Accent {
    /// What the colour is called, as shown in settings.
    pub name: String,
    /// The colour.
    pub color: Color,
}

/// A complete set of design tokens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Theme {
    /// Name shown in settings.
    pub name: String,
    /// Dark or light.
    pub scheme: Scheme,
    /// Colours.
    pub palette: Palette,
    /// Type.
    pub typography: Typography,
    /// Shape.
    pub shape: Shape,
    /// Accent colours that suit the theme, for the user to pick from. The
    /// one in use is `palette.accent`. May be empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accents: Vec<Accent>,
}

/// A user theme file: every token optional.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ThemeFile {
    name: Option<String>,
    inherits: Option<String>,
    scheme: Option<Scheme>,
    palette: PaletteFile,
    typography: TypographyFile,
    shape: ShapeFile,
    accents: Option<Vec<Accent>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct PaletteFile {
    background: Option<Color>,
    surface: Option<Color>,
    surface_raised: Option<Color>,
    border: Option<Color>,
    text: Option<Color>,
    text_muted: Option<Color>,
    accent: Option<Color>,
    on_accent: Option<Color>,
    danger: Option<Color>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct TypographyFile {
    family: Option<String>,
    base_size: Option<u32>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ShapeFile {
    radius: Option<u32>,
    spacing: Option<u32>,
}

impl Theme {
    /// The built-in dark theme.
    pub fn dark() -> Self {
        toml::from_str(DARK).expect("the built-in dark theme is valid; covered by tests")
    }

    /// The built-in light theme.
    pub fn light() -> Self {
        toml::from_str(LIGHT).expect("the built-in light theme is valid; covered by tests")
    }

    /// The built-in theme for a scheme.
    pub fn builtin(scheme: Scheme) -> Self {
        match scheme {
            Scheme::Dark => Self::dark(),
            Scheme::Light => Self::light(),
        }
    }

    /// Loads a user theme file that inherits from nothing but the
    /// built-in dark and light themes. See [`Self::from_toml_on`].
    pub fn from_toml(text: &str) -> Result<Self, ThemeError> {
        Self::from_toml_on(text, |_| None)
    }

    /// Loads a user theme file.
    ///
    /// Tokens the file leaves out come from the theme it `inherits`:
    /// `dark`, `light`, or whatever `base` knows by that name, which is
    /// how the other built-in themes and `system` are offered. Without
    /// `inherits`, the base follows the file's `scheme`, and without that
    /// it is the dark theme. Misspelt keys are an error, so a typo does
    /// not silently do nothing.
    pub fn from_toml_on(
        text: &str,
        base: impl Fn(&str) -> Option<Self>,
    ) -> Result<Self, ThemeError> {
        let file: ThemeFile = toml::from_str(text)?;
        let mut theme = match file.inherits.as_deref() {
            Some("dark") => Self::dark(),
            Some("light") => Self::light(),
            Some(other) => base(other).ok_or_else(|| ThemeError::UnknownBase(other.to_owned()))?,
            None => Self::builtin(file.scheme.unwrap_or_default()),
        };

        macro_rules! apply {
            ($from:expr => $to:expr; $($field:ident),+) => {
                $(if let Some(value) = $from.$field { $to.$field = value; })+
            };
        }
        if let Some(name) = file.name {
            theme.name = name;
        }
        if let Some(scheme) = file.scheme {
            theme.scheme = scheme;
        }
        apply!(file.palette => theme.palette;
            background, surface, surface_raised, border, text, text_muted, accent, on_accent, danger);
        apply!(file.typography => theme.typography; family, base_size);
        apply!(file.shape => theme.shape; radius, spacing);
        if let Some(accents) = file.accents {
            theme.accents = accents;
        }

        // An accent override without a matching on_accent would risk
        // unreadable buttons, so derive one.
        if file.palette.accent.is_some() && file.palette.on_accent.is_none() {
            theme.palette.on_accent = theme.palette.accent.readable_on();
        }
        Ok(theme)
    }

    /// Returns the theme with its accent replaced, keeping text on the accent
    /// readable. Used for the custom, KDE and system accent settings.
    #[must_use]
    pub fn with_accent(mut self, accent: Color) -> Self {
        self.palette.accent = accent;
        self.palette.on_accent = accent.readable_on();
        self
    }

    /// Returns the theme with a different body text size.
    #[must_use]
    pub fn with_base_size(mut self, px: u32) -> Self {
        self.typography.base_size = px;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_themes_load() {
        assert_eq!(Theme::dark().scheme, Scheme::Dark);
        assert_eq!(Theme::light().scheme, Scheme::Light);
    }

    #[test]
    fn built_in_text_is_readable() {
        for theme in [Theme::dark(), Theme::light()] {
            let p = &theme.palette;
            let contrast = |a: Color, b: Color| {
                let (hi, lo) = (
                    a.luminance().max(b.luminance()),
                    a.luminance().min(b.luminance()),
                );
                (hi + 0.05) / (lo + 0.05)
            };
            assert!(
                contrast(p.text, p.background) >= 7.0,
                "{}: text",
                theme.name
            );
            assert!(
                contrast(p.text_muted, p.surface) >= 4.5,
                "{}: muted text",
                theme.name
            );
            assert!(
                contrast(p.on_accent, p.accent) >= 4.5,
                "{}: on accent",
                theme.name
            );
        }
    }

    #[test]
    fn a_user_theme_overrides_only_what_it_names() {
        let theme = Theme::from_toml(
            "name = \"Plum\"\ninherits = \"dark\"\n[palette]\naccent = \"#c678dd\"\n[shape]\nradius = 2\n",
        )
        .expect("valid theme");
        assert_eq!(theme.name, "Plum");
        assert_eq!(theme.palette.accent.to_string(), "#c678dd");
        assert_eq!(theme.palette.background, Theme::dark().palette.background);
        assert_eq!(theme.shape.radius, 2);
        assert_eq!(theme.shape.spacing, Theme::dark().shape.spacing);
        assert_eq!(theme.palette.on_accent, theme.palette.accent.readable_on());
    }

    #[test]
    fn scheme_alone_picks_the_base() {
        let theme = Theme::from_toml("scheme = \"light\"\n").expect("valid theme");
        assert_eq!(theme.palette.background, Theme::light().palette.background);
    }

    #[test]
    fn mistakes_are_reported() {
        let typo = Theme::from_toml("[palette]\nacent = \"#ffffff\"\n").expect_err("typo");
        assert!(typo.to_string().contains("acent"), "{typo}");
        let bad_colour = Theme::from_toml("[palette]\naccent = \"purple\"\n").expect_err("colour");
        assert!(bad_colour.to_string().contains("#rrggbb"), "{bad_colour}");
        assert!(matches!(
            Theme::from_toml("inherits = \"solarized\"\n"),
            Err(ThemeError::UnknownBase(_))
        ));
    }

    #[test]
    fn accent_override_keeps_buttons_readable() {
        let theme = Theme::dark().with_accent(Color::rgb(250, 240, 120));
        assert_eq!(theme.palette.on_accent, Color::rgb(0x10, 0x10, 0x10));
    }
}
