// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The themes there are to choose from, and how a choice becomes tokens.
//!
//! A theme is chosen by its id: `system`, `portal`, the id of a built-in
//! theme, or the file name of one of the user's own (`mine.toml`,
//! `wallpaper.colors`). File names carry their extension, so a user's
//! theme never hides a built-in one.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::desktop::{self, Desktop};
use crate::{Color, Theme};

/// The id of the theme that follows the desktop's Qt colours.
pub const SYSTEM: &str = "system";
/// The id of the theme that follows the desktop portal's appearance.
pub const PORTAL: &str = "portal";

macro_rules! builtin {
    ($($id:literal),+ $(,)?) => {
        &[$(($id, include_str!(concat!("../../../themes/", $id, ".toml")))),+]
    };
}

/// The built-in themes, by id, in the order settings lists them. Each is
/// a complete theme file.
const BUILTIN: &[(&str, &str)] = builtin![
    "dark",
    "light",
    "catppuccin-latte",
    "catppuccin-frappe",
    "catppuccin-macchiato",
    "catppuccin-mocha",
    "dracula",
    "everforest-dark",
    "everforest-light",
    "gruvbox-dark",
    "gruvbox-light",
    "kanagawa",
    "nord",
    "rose-pine",
    "rose-pine-moon",
    "rose-pine-dawn",
    "tokyo-night",
];

/// The ids of the built-in themes, in the order settings lists them.
pub fn builtin_ids() -> impl Iterator<Item = &'static str> {
    BUILTIN.iter().map(|(id, _)| *id)
}

/// A built-in theme by its id.
pub fn builtin(id: &str) -> Option<Theme> {
    let (_, text) = BUILTIN.iter().find(|(known, _)| *known == id)?;
    // Every built-in file is complete; a test loads each one.
    toml::from_str(text).ok()
}

/// One of the user's own theme files, as it was when last read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserTheme {
    /// The file's name, which is the theme's id.
    pub id: String,
    /// What the file holds, or why it could not be read.
    pub source: Result<String, String>,
}

/// What says whether a file has changed: when it was written and how
/// long it is.
pub type Stamp = Option<(SystemTime, u64)>;

/// The stamp of one file. `None` for a file that is not there.
pub fn stamp(path: &Path) -> Stamp {
    let data = std::fs::metadata(path).ok()?;
    Some((data.modified().ok()?, data.len()))
}

/// The theme files in the user's themes folder: `*.toml` theme files and
/// KDE-format `*.colors` schemes, by name, each with its stamp. A folder
/// that is not there holds none. Nothing is read, so this is cheap
/// enough to ask every second.
pub fn user_theme_files(folder: &Path) -> Vec<(PathBuf, Stamp)> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut files: Vec<(PathBuf, Stamp)> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            let name = path.file_name()?.to_str()?;
            let known = matches!(
                path.extension().and_then(|extension| extension.to_str()),
                Some("toml" | "colors")
            );
            // Editors leave hidden files beside the one being written.
            if !known || name.starts_with('.') || !path.is_file() {
                return None;
            }
            let stamp = stamp(&path);
            Some((path, stamp))
        })
        .collect();
    files.sort_by_key(|(path, _)| {
        path.file_name()
            .map(|name| name.to_string_lossy().to_lowercase())
    });
    files
}

/// Reads the user's theme files.
pub fn user_themes(folder: &Path) -> Vec<UserTheme> {
    user_theme_files(folder)
        .into_iter()
        .filter_map(|(path, _)| {
            let id = path.file_name()?.to_str()?.to_owned();
            let source = std::fs::read_to_string(&path)
                .map_err(|error| format!("{id} could not be read: {error}"));
            Some(UserTheme { id, source })
        })
        .collect()
}

/// Where the accent colour comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccentChoice {
    /// The theme's own.
    Theme,
    /// One the user picked.
    Custom(Color),
    /// KDE Plasma's, when the desktop has one.
    Kde,
    /// The desktop portal's, when the desktop has one.
    Portal,
}

/// How large the text is, measured from the theme's own size.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TextSize {
    /// A little smaller than the theme's.
    Small,
    /// The theme's own.
    #[default]
    Medium,
    /// Larger than the theme's.
    Large,
}

impl TextSize {
    /// The body text size in pixels, given the theme's own. For the
    /// built-in themes, whose size is 14, that is 13, 14 and 16.
    pub fn px(self, theme: u32) -> u32 {
        match self {
            Self::Small => theme.saturating_sub(1).max(8),
            Self::Medium => theme,
            Self::Large => theme.saturating_add(2),
        }
    }
}

/// What the user chose in settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice<'a> {
    /// The id of the theme.
    pub theme: &'a str,
    /// Where the accent comes from.
    pub accent: AccentChoice,
    /// How large the text is.
    pub text_size: TextSize,
}

/// One theme in the list settings shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// What to choose it by.
    pub id: String,
    /// What it is called.
    pub name: String,
    /// What it looks like: its background, panel, accent and text
    /// colours. `None` for a file that cannot be used.
    pub look: Option<[Color; 4]>,
}

/// Every theme there is to choose from: the two that follow the desktop,
/// the built-in ones, then the user's own.
pub fn entries(desktop: &Desktop, user: &[UserTheme]) -> Vec<Entry> {
    let mut ids: Vec<String> = vec![SYSTEM.to_owned(), PORTAL.to_owned()];
    ids.extend(builtin_ids().map(str::to_owned));
    ids.extend(user.iter().map(|file| file.id.clone()));
    ids.into_iter()
        .map(|id| {
            let theme = chosen(&id, desktop, user).ok();
            let is_file = user.iter().any(|file| file.id == id);
            // A file is called what it says it is called, when it says.
            let name = match &theme {
                Some(theme) if is_file && !theme.name.is_empty() && theme.name != "System" => {
                    theme.name.clone()
                }
                _ => display_name(&id),
            };
            let look = theme.map(|theme| {
                let p = theme.palette;
                [p.background, p.surface, p.accent, p.text]
            });
            Entry { id, name, look }
        })
        .collect()
}

/// The tokens a choice comes to, and what went wrong on the way, if
/// anything did. There are always tokens: a theme that cannot be used is
/// replaced by the built-in dark theme, and `problem` says why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    /// The tokens to draw with.
    pub theme: Theme,
    /// Why the chosen theme could not be used, in words for the user.
    pub problem: Option<String>,
}

/// A theme by id, with nothing of the user's settings applied.
fn chosen(id: &str, desktop: &Desktop, user: &[UserTheme]) -> Result<Theme, String> {
    match id {
        SYSTEM => return Ok(desktop.system_theme()),
        PORTAL => return Ok(desktop::theme_for_portal(&desktop.portal)),
        _ => {}
    }
    if let Some(theme) = builtin(id) {
        return Ok(theme);
    }
    let Some(file) = user.iter().find(|file| file.id == id) else {
        return Err(format!("the theme {id:?} is not installed"));
    };
    let text = file.source.as_ref().map_err(Clone::clone)?;
    if file.id.ends_with(".colors") {
        let mut theme = desktop::theme_from_colors(text)
            .ok_or_else(|| format!("{} is not a colour scheme azmusic can read", file.id))?;
        if theme.name.is_empty() {
            theme.name = file.id.trim_end_matches(".colors").to_owned();
        }
        return Ok(theme);
    }
    // A theme file can build on the desktop's colours or on a built-in
    // theme, but not on another file, so files cannot form a loop.
    let base = |name: &str| match name {
        SYSTEM => Some(desktop.system_theme()),
        PORTAL => Some(desktop::theme_for_portal(&desktop.portal)),
        other => builtin(other),
    };
    Theme::from_toml_on(text, base)
        .map_err(|error| format!("{}, {}", file.id, error.in_one_line(text)))
}

/// Turns what the user chose into tokens. Nothing is read from disk:
/// `user` holds the files as they were last read.
pub fn resolve(choice: Choice<'_>, desktop: &Desktop, user: &[UserTheme]) -> Resolved {
    let (mut theme, problem) = match chosen(choice.theme, desktop, user) {
        Ok(theme) => (theme, None),
        Err(problem) => (Theme::dark(), Some(problem)),
    };
    let accent = match choice.accent {
        AccentChoice::Theme => None,
        AccentChoice::Custom(color) => Some(color),
        AccentChoice::Kde => desktop.kde_accent,
        AccentChoice::Portal => desktop.portal.accent,
    };
    if let Some(accent) = accent {
        theme = theme.with_accent(accent);
    }
    let px = choice.text_size.px(theme.typography.base_size);
    theme = theme.with_base_size(px);
    Resolved { theme, problem }
}

/// What a theme is called in settings, without reading more than its
/// name: a built-in theme's own name, and a file's name without its
/// extension.
pub fn display_name(id: &str) -> String {
    match id {
        SYSTEM => "System".to_owned(),
        PORTAL => "Portal".to_owned(),
        _ => match builtin(id) {
            Some(theme) => theme.name,
            None => id.rsplit_once('.').map_or(id, |(stem, _)| stem).to_owned(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Scheme;

    /// A folder of the test's own, removed when the test ends.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let folder =
                std::env::temp_dir().join(format!("azmusic-themes-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::create_dir_all(&folder).expect("a scratch folder");
            Self(folder)
        }

        fn write(&self, name: &str, text: &str) {
            std::fs::write(self.0.join(name), text).expect("written");
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn pick(theme: &str) -> Choice<'_> {
        Choice {
            theme,
            accent: AccentChoice::Theme,
            text_size: TextSize::Medium,
        }
    }

    #[test]
    fn every_built_in_theme_loads_and_can_be_read() {
        let mut count = 0;
        for id in builtin_ids() {
            let theme = builtin(id).unwrap_or_else(|| panic!("{id} does not load"));
            let p = &theme.palette;
            // The palettes are other projects', so they are held to what
            // text needs to be legible, not to azmusic's own stricter aim.
            assert!(p.text.contrast(p.background) >= 4.5, "{id}: text");
            assert!(p.text.contrast(p.surface) >= 4.5, "{id}: text on surface");
            assert!(p.text_muted.contrast(p.surface) >= 3.0, "{id}: muted text");
            assert!(p.on_accent.contrast(p.accent) >= 4.5, "{id}: on accent");
            assert_eq!(
                theme.scheme == Scheme::Dark,
                p.background.luminance() < p.text.luminance(),
                "{id}: scheme"
            );
            assert!(!theme.name.is_empty());
            count += 1;
        }
        assert_eq!(count, 17);
        assert!(builtin("no-such-theme").is_none());
    }

    #[test]
    fn a_theme_that_cannot_be_used_falls_back_and_says_why() {
        let desktop = Desktop::default();
        let resolved = resolve(pick("gone.toml"), &desktop, &[]);
        assert_eq!(resolved.theme, Theme::dark());
        assert!(resolved.problem.expect("a reason").contains("gone.toml"));

        let scratch = Scratch::new("broken");
        scratch.write("typo.toml", "[palette]\nacent = \"#ff0000\"\n");
        let user = user_themes(&scratch.0);
        let resolved = resolve(pick("typo.toml"), &desktop, &user);
        assert_eq!(resolved.theme, Theme::dark());
        let problem = resolved.problem.expect("a reason");
        assert!(
            problem.starts_with("typo.toml, line 2: unknown field `acent`"),
            "{problem}"
        );
        assert!(!problem.contains('\n'), "{problem}");
    }

    #[test]
    fn the_users_files_are_listed_by_name() {
        let scratch = Scratch::new("list");
        scratch.write("Zeta.toml", "name = \"Zeta\"\n");
        scratch.write("alpha.colors", "[Colors:View]\n");
        scratch.write("notes.txt", "not a theme");
        scratch.write(".hidden.toml", "");
        let ids: Vec<String> = user_themes(&scratch.0).into_iter().map(|t| t.id).collect();
        assert_eq!(ids, ["alpha.colors", "Zeta.toml"]);
        assert!(user_themes(&scratch.0.join("missing")).is_empty());
        assert_eq!(display_name("Zeta.toml"), "Zeta");
        assert_eq!(display_name("nord"), "Nord");
        assert_eq!(display_name(SYSTEM), "System");
    }

    #[test]
    fn the_list_has_the_desktops_the_built_in_and_the_users_themes() {
        let scratch = Scratch::new("entries");
        scratch.write("mine.toml", "name = \"Mine\"\ninherits = \"light\"\n");
        scratch.write("plain.toml", "inherits = \"system\"\n");
        scratch.write("typo.toml", "nme = \"Typo\"\n");
        scratch.write(
            "wall.colors",
            "[Colors:View]\nBackgroundNormal=10,10,10\nForegroundNormal=240,240,240\n",
        );
        let user = user_themes(&scratch.0);
        let all = entries(&Desktop::default(), &user);
        let names: Vec<&str> = all.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names[..4], ["System", "Portal", "Dark", "Light"]);
        assert_eq!(names[names.len() - 4..], ["Mine", "plain", "typo", "wall"]);
        assert_eq!(all.len(), 2 + 17 + 4);

        let by_id = |id: &str| all.iter().find(|entry| entry.id == id).expect("listed");
        assert_eq!(
            by_id("mine.toml").look.map(|look| look[0]),
            Some(Theme::light().palette.background)
        );
        assert_eq!(by_id("typo.toml").look, None);
        assert_eq!(
            by_id("wall.colors").look.map(|look| look[0]),
            Some(Color::rgb(10, 10, 10))
        );
        // The scheme file is usable as a theme, and is named after itself.
        let wall = resolve(pick("wall.colors"), &Desktop::default(), &user);
        assert_eq!(wall.problem, None);
        assert_eq!(wall.theme.name, "wall");
    }

    #[test]
    fn a_file_can_build_on_a_built_in_theme_or_the_desktop() {
        let scratch = Scratch::new("inherit");
        scratch.write(
            "mine.toml",
            "name = \"Mine\"\ninherits = \"nord\"\n[palette]\ndanger = \"#ff0000\"\n",
        );
        scratch.write("desk.toml", "inherits = \"system\"\n[shape]\nradius = 2\n");
        scratch.write("loop.toml", "inherits = \"mine.toml\"\n");
        let user = user_themes(&scratch.0);
        let desktop = Desktop::default();

        let mine = resolve(pick("mine.toml"), &desktop, &user);
        assert_eq!(mine.problem, None);
        let nord = builtin("nord").expect("built in");
        assert_eq!(mine.theme.name, "Mine");
        assert_eq!(mine.theme.palette.background, nord.palette.background);
        assert_eq!(mine.theme.palette.danger, Color::rgb(255, 0, 0));

        let desk = resolve(pick("desk.toml"), &desktop, &user);
        assert_eq!(desk.problem, None);
        assert_eq!(desk.theme.shape.radius, 2);
        assert_eq!(desk.theme.palette, desktop.system_theme().palette);

        // One file cannot build on another.
        assert!(
            resolve(pick("loop.toml"), &desktop, &user)
                .problem
                .is_some()
        );
    }

    #[test]
    fn the_accent_and_the_text_size_go_on_top_of_any_theme() {
        let desktop = Desktop {
            kde_accent: Some(Color::rgb(0, 120, 215)),
            ..Desktop::default()
        };
        let red = Color::rgb(200, 30, 30);
        let custom = resolve(
            Choice {
                theme: "nord",
                accent: AccentChoice::Custom(red),
                text_size: TextSize::Large,
            },
            &desktop,
            &[],
        );
        assert_eq!(custom.theme.palette.accent, red);
        assert!(custom.theme.palette.on_accent.contrast(red) >= 4.5);
        assert_eq!(custom.theme.typography.base_size, 16);
        assert_eq!(TextSize::Small.px(14), 13);
        assert_eq!(TextSize::Medium.px(15), 15);
        assert_eq!(TextSize::Small.px(2), 8);

        let kde = resolve(
            Choice {
                accent: AccentChoice::Kde,
                ..pick("light")
            },
            &desktop,
            &[],
        );
        assert_eq!(kde.theme.palette.accent, Color::rgb(0, 120, 215));

        // A desktop with no accent of that kind leaves the theme's own.
        let none = resolve(
            Choice {
                accent: AccentChoice::Portal,
                ..pick("light")
            },
            &desktop,
            &[],
        );
        assert_eq!(none.theme.palette.accent, Theme::light().palette.accent);
    }
}
