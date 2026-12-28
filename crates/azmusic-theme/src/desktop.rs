// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The desktop as a source of token values.
//!
//! Three things on a desktop say what colours it uses: a KDE-format
//! `.colors` scheme (Plasma's `kdeglobals`, or the file qtengine is
//! pointed at), the palette Qt was given by its platform theme, and the
//! desktop portal's appearance settings. Each is turned into an ordinary
//! [`Theme`] here; nothing in this module touches Qt or D-Bus, so the
//! interface reads the palette and the integrations read the portal, and
//! both hand over plain values.

use std::path::{Path, PathBuf};

use crate::kde::{accent_from_kdeglobals, parse_color, parse_ini};
use crate::{Color, Scheme, Theme};

/// The colours Qt's palette has that azmusic has a use for, by Qt's names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QtPalette {
    /// The background of windows and panels.
    pub window: Color,
    /// The background of lists and text fields.
    pub base: Color,
    /// The background of buttons.
    pub button: Color,
    /// Text on `base`.
    pub text: Color,
    /// Hints in empty fields: Qt's muted text.
    pub placeholder_text: Color,
    /// The background of a selection.
    pub highlight: Color,
    /// Text on a selection.
    pub highlighted_text: Color,
}

/// What the desktop portal says about appearance.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PortalAppearance {
    /// Dark or light, when the desktop has a preference.
    pub scheme: Option<Scheme>,
    /// The accent colour, when the desktop has one.
    pub accent: Option<Color>,
    /// Whether more contrast is asked for.
    pub high_contrast: bool,
}

/// Everything known about the desktop's colours at the moment.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Desktop {
    /// The desktop's colour scheme file, read as a theme.
    pub scheme: Option<Theme>,
    /// The palette Qt was given.
    pub palette: Option<QtPalette>,
    /// The portal's appearance settings.
    pub portal: PortalAppearance,
    /// KDE Plasma's accent colour.
    pub kde_accent: Option<Color>,
}

impl Desktop {
    /// The System theme: the desktop's scheme file if there is one, since
    /// it says more than a palette does, otherwise Qt's palette, otherwise
    /// the built-in dark theme.
    pub fn system_theme(&self) -> Theme {
        let mut theme = match (&self.scheme, &self.palette) {
            (Some(scheme), _) => scheme.clone(),
            (None, Some(palette)) => theme_from_palette(palette),
            (None, None) => Theme::dark(),
        };
        theme.name = "System".to_owned();
        theme
    }
}

/// The colours a desktop gives, by what azmusic uses them for. Anything
/// missing is worked out from the rest.
struct Roles {
    background: Color,
    surface: Option<Color>,
    raised: Option<Color>,
    text: Color,
    muted: Option<Color>,
    accent: Option<Color>,
    on_accent: Option<Color>,
    danger: Option<Color>,
}

/// Builds a theme from a desktop's colours.
///
/// A desktop names fewer colours than azmusic has tokens, and schemes
/// generated from a wallpaper often give the same colour to things azmusic
/// needs told apart. So panels are set a little apart from the page when
/// the desktop does not do it, the hairline is made from the background
/// and the text, and text is only taken as given when it can be read.
fn theme_from_roles(roles: &Roles) -> Theme {
    let readable = |text: Color, on: Color| text.contrast(on) >= 3.0;
    let background = roles.background;
    let text = if readable(roles.text, background) {
        roles.text
    } else {
        background.readable_on()
    };
    let scheme = if background.luminance() < text.luminance() {
        Scheme::Dark
    } else {
        Scheme::Light
    };
    let mut theme = Theme::builtin(scheme);
    theme.accents.clear();

    let apart = |color: Color, from: Color| color.contrast(from) >= 1.06;
    let surface = roles
        .surface
        .filter(|surface| apart(*surface, background) && readable(text, *surface))
        .unwrap_or_else(|| background.mix(text, 0.05));
    let raised = roles
        .raised
        .filter(|raised| apart(*raised, background) && apart(*raised, surface))
        .filter(|raised| readable(text, *raised))
        .unwrap_or_else(|| surface.mix(text, 0.10));
    // As faint as it may be: text that is pale itself has little to give.
    let muted = [0.35, 0.25, 0.15, 0.1, 0.05].map(|faint| text.mix(background, faint));
    let muted = roles
        .muted
        .into_iter()
        .chain(muted)
        .find(|muted| readable(*muted, surface) && readable(*muted, background))
        .unwrap_or(text);
    let accent = roles.accent.unwrap_or(theme.palette.accent);
    let on_accent = roles
        .on_accent
        .filter(|on_accent| on_accent.contrast(accent) >= 4.5)
        .unwrap_or_else(|| accent.readable_on());

    let palette = &mut theme.palette;
    palette.background = background;
    palette.surface = surface;
    palette.surface_raised = raised;
    palette.border = background.mix(text, 0.2);
    palette.text = text;
    palette.text_muted = muted;
    palette.accent = accent;
    palette.on_accent = on_accent;
    if let Some(danger) = roles
        .danger
        .filter(|danger| danger.contrast(background) >= 3.0)
    {
        palette.danger = danger;
    }
    theme
}

/// Reads a KDE-format colour scheme: a `.colors` file, or `kdeglobals`,
/// which holds the active scheme in the same groups. `None` if the text
/// has no colours for the content area, which is the least a scheme has.
pub fn theme_from_colors(content: &str) -> Option<Theme> {
    let ini = parse_ini(content);
    let color = |group: &str, key: &str| {
        ini.get(group)?
            .get(key)
            .and_then(|value| parse_color(value))
    };
    let background = color("Colors:View", "BackgroundNormal")
        .or_else(|| color("Colors:Window", "BackgroundNormal"))?;
    let text = color("Colors:View", "ForegroundNormal")
        .or_else(|| color("Colors:Window", "ForegroundNormal"))?;
    let mut theme = theme_from_roles(&Roles {
        background,
        surface: color("Colors:Window", "BackgroundNormal"),
        raised: color("Colors:Button", "BackgroundNormal"),
        text,
        muted: color("Colors:View", "ForegroundInactive"),
        accent: accent_from_kdeglobals(content),
        on_accent: color("Colors:Selection", "ForegroundNormal"),
        danger: color("Colors:View", "ForegroundNegative"),
    });
    let general = ini.get("General");
    theme.name = general
        .and_then(|general| general.get("Name").or_else(|| general.get("ColorScheme")))
        .map(|name| (*name).to_owned())
        .unwrap_or_default();
    Some(theme)
}

/// Builds a theme from the palette Qt was given.
pub fn theme_from_palette(palette: &QtPalette) -> Theme {
    theme_from_roles(&Roles {
        background: palette.base,
        surface: Some(palette.window),
        raised: Some(palette.button),
        text: palette.text,
        muted: Some(palette.placeholder_text),
        accent: Some(palette.highlight),
        on_accent: Some(palette.highlighted_text),
        danger: None,
    })
}

/// The Portal theme: the built-in dark or light theme, with the desktop's
/// accent, and stronger text and outlines when more contrast is asked for.
/// A desktop with no preference gets the dark theme.
pub fn theme_for_portal(portal: &PortalAppearance) -> Theme {
    let mut theme = Theme::builtin(portal.scheme.unwrap_or_default());
    theme.name = "Portal".to_owned();
    if let Some(accent) = portal.accent {
        theme = theme.with_accent(accent);
    }
    if portal.high_contrast {
        let palette = &mut theme.palette;
        let strongest = palette.background.readable_on();
        palette.text = if palette.background.luminance() < 0.5 {
            Color::rgb(255, 255, 255)
        } else {
            Color::rgb(0, 0, 0)
        };
        palette.text_muted = palette.text.mix(palette.background, 0.15);
        palette.border = palette.background.mix(strongest, 0.55);
    }
    theme
}

/// What the desktop portal's `accent-color` setting stands for: three
/// numbers from 0 to 1. Anything out of that range means "no accent",
/// which is how the portal says so.
pub fn portal_accent(red: f64, green: f64, blue: f64) -> Option<Color> {
    let channel = |value: f64| {
        if !(0.0..=1.0).contains(&value) {
            return None;
        }
        // Within 0..=255 by the check above, so the cast is exact.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        Some((value * 255.0).round() as u8)
    };
    Some(Color::rgb(channel(red)?, channel(green)?, channel(blue)?))
}

/// What the desktop portal's `color-scheme` setting stands for: 1 is dark,
/// 2 is light, and anything else is no preference.
pub fn portal_scheme(value: u32) -> Option<Scheme> {
    match value {
        1 => Some(Scheme::Dark),
        2 => Some(Scheme::Light),
        _ => None,
    }
}

/// Where the desktop keeps its colours, and so what to read again when a
/// file changes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SchemeFiles {
    /// The colour scheme itself, if the desktop points at one.
    pub scheme: Option<PathBuf>,
    /// Every file whose change can change the answer: the scheme, and the
    /// configuration that names it.
    pub watched: Vec<PathBuf>,
}

/// Finds the colour scheme file of the desktop.
///
/// `config_home` is `$XDG_CONFIG_HOME`; `home` is the home directory, for
/// a path written with `~`. `platform_theme` is what `QT_QPA_PLATFORMTHEME`
/// names and `on_plasma` whether the desktop is KDE Plasma: qtengine names
/// its scheme in `qtengine/config.json`, and Plasma keeps the active one
/// in `kdeglobals`. Any other set-up has no file, and Qt's palette is what
/// there is.
pub fn scheme_files(
    config_home: &Path,
    home: Option<&Path>,
    platform_theme: Option<&str>,
    on_plasma: bool,
) -> SchemeFiles {
    let kdeglobals = config_home.join("kdeglobals");
    let mut files = SchemeFiles {
        scheme: None,
        // The KDE accent can be asked for on any desktop.
        watched: vec![kdeglobals.clone()],
    };
    if platform_theme == Some("qtengine") {
        let config = config_home.join("qtengine").join("config.json");
        files.watched.push(config.clone());
        let named = std::fs::read_to_string(&config)
            .ok()
            .and_then(|text| qtengine_scheme(&text))
            .map(|path| match (path.strip_prefix("~/"), home) {
                (Some(rest), Some(home)) => home.join(rest),
                _ => PathBuf::from(path),
            });
        if let Some(scheme) = named {
            files.watched.push(scheme.clone());
            files.scheme = Some(scheme);
        }
    } else if on_plasma || platform_theme == Some("kde") {
        files.scheme = Some(kdeglobals);
    }
    files
}

/// The colour scheme qtengine's `config.json` names.
fn qtengine_scheme(config: &str) -> Option<String> {
    let config: serde_json::Value = serde_json::from_str(config).ok()?;
    let path = config.pointer("/theme/colorScheme")?.as_str()?.trim();
    (!path.is_empty()).then(|| path.to_owned())
}

/// Reads what the desktop's files say about its colours: the scheme as a
/// theme, and KDE's accent.
pub fn read_scheme_files(
    files: &SchemeFiles,
    config_home: &Path,
) -> (Option<Theme>, Option<Color>) {
    let scheme = files
        .scheme
        .as_ref()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| theme_from_colors(&text));
    let accent = std::fs::read_to_string(config_home.join("kdeglobals"))
        .ok()
        .and_then(|text| accent_from_kdeglobals(&text));
    (scheme, accent)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A scheme in the shape KDE writes, with made-up colours.
    const SCHEME: &str = "\
[Colors:Button]
BackgroundNormal=49,54,59

[Colors:Selection]
BackgroundNormal=61,174,233
ForegroundNormal=252,252,252

[Colors:View]
BackgroundNormal=27,30,32
ForegroundInactive=161,169,177
ForegroundNegative=218,68,83
ForegroundNormal=252,252,252

[Colors:Window]
BackgroundNormal=42,46,50
ForegroundNormal=252,252,252

[General]
ColorScheme=MadeUpDark
Name=Made Up Dark
";

    fn assert_usable(theme: &Theme) {
        let p = &theme.palette;
        assert!(p.text.contrast(p.background) >= 4.5, "text");
        assert!(p.text_muted.contrast(p.surface) >= 3.0, "muted text");
        assert!(p.on_accent.contrast(p.accent) >= 4.5, "text on the accent");
        assert_ne!(p.surface, p.background, "panels stand apart");
        assert_ne!(p.surface_raised, p.surface, "raised things stand apart");
        assert_ne!(p.border, p.background, "hairlines show");
    }

    #[test]
    fn a_scheme_becomes_a_theme() {
        let theme = theme_from_colors(SCHEME).expect("a scheme");
        assert_eq!(theme.name, "Made Up Dark");
        assert_eq!(theme.scheme, Scheme::Dark);
        let p = &theme.palette;
        assert_eq!(p.background, Color::rgb(27, 30, 32));
        assert_eq!(p.surface, Color::rgb(42, 46, 50));
        assert_eq!(p.surface_raised, Color::rgb(49, 54, 59));
        assert_eq!(p.text, Color::rgb(252, 252, 252));
        assert_eq!(p.text_muted, Color::rgb(161, 169, 177));
        assert_eq!(p.accent, Color::rgb(61, 174, 233));
        assert_eq!(p.danger, Color::rgb(218, 68, 83));
        // White on that blue is too faint to read, so it is not taken.
        assert_eq!(p.on_accent, Color::rgb(0x10, 0x10, 0x10));
        assert_usable(&theme);
    }

    #[test]
    fn a_scheme_with_one_colour_for_everything_is_still_usable() {
        // What a wallpaper-driven generator can write: the same colour
        // for the page, the panels and the buttons.
        let flat = "\
[Colors:Button]
BackgroundNormal=#1e1e2e
[Colors:View]
BackgroundNormal=#1e1e2e
ForegroundNormal=#cdd6f4
ForegroundInactive=#1e1e2e
[Colors:Window]
BackgroundNormal=#1e1e2e
";
        let theme = theme_from_colors(flat).expect("a scheme");
        assert_usable(&theme);
        assert_eq!(theme.name, "");

        let light = "[Colors:View]\nBackgroundNormal=255,255,255\nForegroundNormal=20,20,20\n";
        let theme = theme_from_colors(light).expect("a scheme");
        assert_eq!(theme.scheme, Scheme::Light);
        assert_usable(&theme);
    }

    /// What is written on the page and on the panels, for schemes whose
    /// text is not made for both.
    #[test]
    fn text_can_be_read_wherever_it_is_written() {
        // Dark windows around light lists.
        let two_minds = "\
[Colors:Button]
BackgroundNormal=60,64,68
[Colors:View]
BackgroundNormal=255,255,255
ForegroundNormal=20,20,20
ForegroundInactive=120,120,120
[Colors:Window]
BackgroundNormal=42,46,50
ForegroundNormal=250,250,250
";
        // As Solarized Light has them: pale text on a pale page.
        let pale = "\
[Colors:Button]
BackgroundNormal=238,232,213
[Colors:View]
BackgroundNormal=253,246,227
ForegroundNormal=101,123,131
ForegroundInactive=147,161,161
[Colors:Window]
BackgroundNormal=238,232,213
";
        // One colour for the text and what is under it.
        let blank = "[Colors:View]\nBackgroundNormal=#1e1e2e\nForegroundNormal=#1e1e2e\n";
        for (name, scheme) in [("two minds", two_minds), ("pale", pale), ("blank", blank)] {
            let p = theme_from_colors(scheme).expect("a scheme").palette;
            for (on, under) in [
                ("page", p.background),
                ("panels", p.surface),
                ("raised", p.surface_raised),
            ] {
                let contrast = p.text.contrast(under);
                assert!(contrast >= 3.0, "{name}, text on the {on}: {contrast}");
            }
            for (on, under) in [("page", p.background), ("panels", p.surface)] {
                let contrast = p.text_muted.contrast(under);
                assert!(contrast >= 3.0, "{name}, muted on the {on}: {contrast}");
            }
        }
        // What can be read is taken as it is.
        let kept = theme_from_colors(pale).expect("a scheme").palette;
        assert_eq!(kept.text, Color::rgb(101, 123, 131));
        assert_eq!(kept.surface, Color::rgb(238, 232, 213));
    }

    #[test]
    fn what_is_not_a_scheme_is_not_a_theme() {
        assert!(theme_from_colors("").is_none());
        assert!(theme_from_colors("[General]\nName=Nothing\n").is_none());
        assert!(theme_from_colors("[Colors:View]\nBackgroundNormal=red\n").is_none());
    }

    #[test]
    fn qts_palette_becomes_a_theme() {
        let palette = QtPalette {
            window: Color::rgb(239, 240, 241),
            base: Color::rgb(252, 252, 252),
            button: Color::rgb(239, 240, 241),
            text: Color::rgb(35, 38, 41),
            placeholder_text: Color::rgb(127, 140, 141),
            highlight: Color::rgb(61, 174, 233),
            highlighted_text: Color::rgb(255, 255, 255),
        };
        let theme = theme_from_palette(&palette);
        assert_eq!(theme.scheme, Scheme::Light);
        assert_eq!(theme.palette.background, palette.base);
        assert_eq!(theme.palette.surface, palette.window);
        assert_eq!(theme.palette.accent, palette.highlight);
        // The button is the window's colour, so a raised colour is made.
        assert_ne!(theme.palette.surface_raised, palette.button);
        assert_usable(&theme);
    }

    #[test]
    fn the_system_theme_prefers_the_scheme_file() {
        let palette = QtPalette {
            window: Color::rgb(30, 30, 30),
            base: Color::rgb(20, 20, 20),
            button: Color::rgb(50, 50, 50),
            text: Color::rgb(240, 240, 240),
            placeholder_text: Color::rgb(150, 150, 150),
            highlight: Color::rgb(200, 100, 0),
            highlighted_text: Color::rgb(0, 0, 0),
        };
        let mut desktop = Desktop::default();
        assert_eq!(desktop.system_theme().palette, Theme::dark().palette);
        desktop.palette = Some(palette);
        assert_eq!(desktop.system_theme().palette.background, palette.base);
        desktop.scheme = theme_from_colors(SCHEME);
        let system = desktop.system_theme();
        assert_eq!(system.palette.background, Color::rgb(27, 30, 32));
        assert_eq!(system.name, "System");
    }

    #[test]
    fn the_portal_theme_follows_what_the_desktop_asks_for() {
        let plain = theme_for_portal(&PortalAppearance::default());
        assert_eq!(plain.palette, Theme::dark().palette);
        assert_eq!(plain.name, "Portal");

        let light = theme_for_portal(&PortalAppearance {
            scheme: portal_scheme(2),
            accent: portal_accent(0.21, 0.52, 0.89),
            high_contrast: true,
        });
        assert_eq!(light.scheme, Scheme::Light);
        assert_eq!(light.palette.accent, Color::rgb(54, 133, 227));
        assert_eq!(light.palette.text, Color::rgb(0, 0, 0));
        assert!(
            light.palette.border.contrast(light.palette.background)
                > Theme::light()
                    .palette
                    .border
                    .contrast(Theme::light().palette.background)
        );
        assert_usable(&light);

        assert_eq!(portal_scheme(1), Some(Scheme::Dark));
        assert_eq!(portal_scheme(0), None);
        assert_eq!(portal_scheme(7), None);
        // The portal says "no accent" with numbers out of range.
        assert_eq!(portal_accent(-1.0, 0.0, 0.0), None);
        assert_eq!(portal_accent(0.0, 2.0, 0.0), None);
    }

    #[test]
    fn the_scheme_file_is_found_where_the_desktop_keeps_it() {
        let config = std::env::temp_dir().join(format!("azmusic-desktop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&config);
        std::fs::create_dir_all(config.join("qtengine")).expect("a scratch folder");
        let scheme = config.join("wallpaper.colors");
        std::fs::write(&scheme, SCHEME).expect("written");
        std::fs::write(
            config.join("qtengine").join("config.json"),
            format!(
                "{{\"theme\": {{\"colorScheme\": {:?}}}}}",
                scheme.to_string_lossy()
            ),
        )
        .expect("written");
        std::fs::write(
            config.join("kdeglobals"),
            "[General]\nAccentColor=233,61,130\n",
        )
        .expect("written");

        let files = scheme_files(&config, None, Some("qtengine"), false);
        assert_eq!(files.scheme.as_deref(), Some(scheme.as_path()));
        assert_eq!(files.watched.len(), 3);
        let (theme, accent) = read_scheme_files(&files, &config);
        assert_eq!(theme.expect("the scheme").name, "Made Up Dark");
        assert_eq!(accent, Some(Color::rgb(233, 61, 130)));

        // On Plasma the scheme is kdeglobals itself.
        let files = scheme_files(&config, None, None, true);
        assert_eq!(files.scheme, Some(config.join("kdeglobals")));
        // Anywhere else there is no file, only Qt's palette.
        let files = scheme_files(&config, None, Some("qt6ct"), false);
        assert_eq!(files.scheme, None);
        assert_eq!(files.watched, [config.join("kdeglobals")]);

        assert_eq!(
            qtengine_scheme("{\"theme\": {\"colorScheme\": \"~/x.colors\"}}").as_deref(),
            Some("~/x.colors")
        );
        assert_eq!(qtengine_scheme("{\"theme\": {}}"), None);
        assert_eq!(qtengine_scheme("not json"), None);
        let _ = std::fs::remove_dir_all(&config);
    }
}
