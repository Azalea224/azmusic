// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The theme: the tokens QML draws with, and what there is to choose.
//!
//! Which theme is in use is a setting, kept by the core. What it comes to
//! is worked out here by `azmusic-theme`, from the setting and from what
//! is known of the desktop: its colour scheme file and the user's theme
//! files, read again when they change; Qt's palette, which QML hands
//! over; and the portal's appearance settings.

// The CXX bridge declares foreign C++ types, which needs `unsafe` blocks.
#![allow(unsafe_code)]
// The signal types the bridge generates have no `Debug`.
#![allow(missing_debug_implementations)]
// Qt's palette is handed over as its seven colours.
#![allow(clippy::too_many_arguments)]

use std::path::PathBuf;
use std::pin::Pin;
use std::time::Duration;

use azmusic_core::settings::{AccentSource, Appearance, FloatingLyrics, FontSize};
use azmusic_core::{Command, Event, SettingsFile};
use azmusic_integrations::appearance as portal;
use azmusic_theme::desktop::{self, Desktop, PortalAppearance, QtPalette, SchemeFiles};
use azmusic_theme::library::{self, AccentChoice, Choice, Entry, Stamp, TextSize, UserTheme};
use azmusic_theme::{Color, Scheme, Theme};
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QList, QString, QStringList};
use tokio::sync::broadcast::error::RecvError;

use crate::context;

/// How often the desktop's and the user's theme files are looked at for
/// changes. Looking is a handful of `stat` calls.
const WATCH_EVERY: Duration = Duration::from_millis(750);

/// How long start-up waits for the portal when the chosen theme needs it,
/// so the window is not first drawn in the wrong colours.
const PORTAL_AT_START: Duration = Duration::from_millis(300);

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qstringlist.h");
        /// Qt's list of strings.
        type QStringList = cxx_qt_lib::QStringList;
    }

    extern "RustQt" {
        /// The active theme's design tokens, and what settings needs to
        /// offer a choice of theme. QML reaches it as the singleton
        /// `Theme`.
        ///
        /// QML binds colours, sizes and spacing to the tokens and never
        /// hard-codes them, so changing the theme restyles everything.
        ///
        /// `themeId` is the theme in use and `themeIds`, `themeNames` and
        /// `themeLooks` list every theme there is, in the same order. A
        /// look is four colours with spaces between (background, panel,
        /// accent, text), or empty for a file that cannot be used.
        /// `problem` says why the chosen theme could not be used, when it
        /// could not.
        ///
        /// `accentSource` is `theme`, `custom`, `kde` or `portal`;
        /// `customAccent` is the colour used for `custom`; `accentNames`
        /// and `accentColors` are the accents the theme suggests;
        /// `kdeAccent` and `portalAccent` are the desktop's, or empty
        /// where it has none. `fontSize` is `small`, `medium` or `large`;
        /// `floatingLyrics` is `off`, `line` or `scroll`.
        #[qobject]
        #[qml_element = "Theme"]
        #[qml_singleton]
        #[qproperty(bool, dark)]
        #[qproperty(QString, background)]
        #[qproperty(QString, surface)]
        #[qproperty(QString, surface_raised, cxx_name = "surfaceRaised")]
        #[qproperty(QString, border)]
        #[qproperty(QString, text)]
        #[qproperty(QString, text_muted, cxx_name = "textMuted")]
        #[qproperty(QString, accent)]
        #[qproperty(QString, accent_text, cxx_name = "accentText")]
        #[qproperty(QString, danger)]
        #[qproperty(QString, font_family, cxx_name = "fontFamily")]
        #[qproperty(f64, base_size, cxx_name = "baseSize")]
        #[qproperty(f64, radius)]
        #[qproperty(f64, spacing)]
        #[qproperty(QString, theme_id, cxx_name = "themeId")]
        #[qproperty(QStringList, theme_ids, cxx_name = "themeIds")]
        #[qproperty(QStringList, theme_names, cxx_name = "themeNames")]
        #[qproperty(QStringList, theme_looks, cxx_name = "themeLooks")]
        #[qproperty(QString, problem)]
        #[qproperty(QString, accent_source, cxx_name = "accentSource")]
        #[qproperty(QString, custom_accent, cxx_name = "customAccent")]
        #[qproperty(QStringList, accent_names, cxx_name = "accentNames")]
        #[qproperty(QStringList, accent_colors, cxx_name = "accentColors")]
        #[qproperty(QString, kde_accent, cxx_name = "kdeAccent")]
        #[qproperty(QString, portal_accent, cxx_name = "portalAccent")]
        #[qproperty(QString, font_size, cxx_name = "fontSize")]
        #[qproperty(QString, floating_lyrics, cxx_name = "floatingLyrics")]
        #[qproperty(QString, themes_folder, cxx_name = "themesFolder")]
        type ThemeTokens = super::ThemeTokensRust;

        /// Uses the theme with this id from now on.
        #[qinvokable]
        #[cxx_name = "chooseTheme"]
        fn choose_theme(self: Pin<&mut ThemeTokens>, id: &QString);

        /// Takes the accent from `source` (`theme`, `custom`, `kde` or
        /// `portal`). `color` is the colour for `custom`, as `#rrggbb`,
        /// and is ignored otherwise. Answers `false`, and changes
        /// nothing, if the colour cannot be read.
        #[qinvokable]
        #[cxx_name = "chooseAccent"]
        fn choose_accent(self: Pin<&mut ThemeTokens>, source: &QString, color: &QString) -> bool;

        /// Sets the text size: `small`, `medium` or `large`.
        #[qinvokable]
        #[cxx_name = "chooseFontSize"]
        fn choose_font_size(self: Pin<&mut ThemeTokens>, size: &QString);

        /// Sets how lyrics that float over a page are shown: `line`, the
        /// line being sung alone; `scroll`, that line among its
        /// neighbours; or `off`, not at all.
        #[qinvokable]
        #[cxx_name = "chooseFloatingLyrics"]
        fn choose_floating_lyrics(self: Pin<&mut ThemeTokens>, how: &QString);

        /// Takes up the palette Qt was given by the desktop, which is what
        /// the System theme is made from where the desktop has no colour
        /// scheme file. QML calls it at start-up and whenever the palette
        /// changes; the colours are the roles of Qt's `SystemPalette`.
        #[qinvokable]
        #[cxx_name = "usePalette"]
        fn use_palette(
            self: Pin<&mut ThemeTokens>,
            window: &QString,
            base: &QString,
            button: &QString,
            text: &QString,
            placeholder_text: &QString,
            highlight: &QString,
            highlighted_text: &QString,
        );
    }

    impl cxx_qt::Threading for ThemeTokens {}
    impl cxx_qt::Initialize for ThemeTokens {}
}

/// Backing data for [`qobject::ThemeTokens`].
#[derive(Debug)]
pub struct ThemeTokensRust {
    dark: bool,
    background: QString,
    surface: QString,
    surface_raised: QString,
    border: QString,
    text: QString,
    text_muted: QString,
    accent: QString,
    accent_text: QString,
    danger: QString,
    font_family: QString,
    // Sizes are `f64` because that is QML's number type; `i32` properties
    // are not understood by `qmllint`.
    base_size: f64,
    radius: f64,
    spacing: f64,
    theme_id: QString,
    theme_ids: QStringList,
    theme_names: QStringList,
    theme_looks: QStringList,
    problem: QString,
    accent_source: QString,
    custom_accent: QString,
    accent_names: QStringList,
    accent_colors: QStringList,
    kde_accent: QString,
    portal_accent: QString,
    font_size: QString,
    floating_lyrics: QString,
    themes_folder: QString,
    /// What is known of the desktop's colours.
    desktop: Desktop,
    /// The user's theme files, as last read.
    user: Vec<UserTheme>,
}

impl Default for ThemeTokensRust {
    /// The built-in dark theme, which is what QML tooling sees. In the
    /// application `initialize` replaces it before anything is drawn.
    fn default() -> Self {
        let theme = Theme::dark();
        let p = &theme.palette;
        Self {
            dark: theme.scheme == Scheme::Dark,
            background: QString::from(p.background.to_string()),
            surface: QString::from(p.surface.to_string()),
            surface_raised: QString::from(p.surface_raised.to_string()),
            border: QString::from(p.border.to_string()),
            text: QString::from(p.text.to_string()),
            text_muted: QString::from(p.text_muted.to_string()),
            accent: QString::from(p.accent.to_string()),
            // Named differently from the token because `onAccent` would
            // read as a signal handler in QML.
            accent_text: QString::from(p.on_accent.to_string()),
            danger: QString::from(p.danger.to_string()),
            font_family: QString::from(theme.typography.family.as_str()),
            base_size: f64::from(theme.typography.base_size),
            radius: f64::from(theme.shape.radius),
            spacing: f64::from(theme.shape.spacing),
            theme_id: QString::from("dark"),
            theme_ids: QStringList::default(),
            theme_names: QStringList::default(),
            theme_looks: QStringList::default(),
            problem: QString::default(),
            accent_source: QString::from("theme"),
            custom_accent: QString::from(p.accent.to_string()),
            accent_names: QStringList::default(),
            accent_colors: QStringList::default(),
            kde_accent: QString::default(),
            portal_accent: QString::default(),
            font_size: QString::from("medium"),
            floating_lyrics: QString::from("line"),
            themes_folder: QString::default(),
            desktop: Desktop::default(),
            user: Vec::new(),
        }
    }
}

/// Where the files that decide the theme are.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Places {
    /// `$XDG_CONFIG_HOME`.
    config_home: PathBuf,
    /// The home directory, for a path written with `~`.
    home: Option<PathBuf>,
    /// The user's themes folder.
    themes: PathBuf,
    /// What `QT_QPA_PLATFORMTHEME` names.
    platform_theme: Option<String>,
    /// Whether the desktop is KDE Plasma.
    on_plasma: bool,
}

/// What the files looked like when last looked at. A difference means
/// they are to be read again.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Seen {
    files: SchemeFiles,
    stamps: Vec<Stamp>,
    themes: Vec<(PathBuf, Stamp)>,
}

/// What the files say.
#[derive(Debug, Clone, Default)]
struct FromFiles {
    scheme: Option<Theme>,
    kde_accent: Option<Color>,
    user: Vec<UserTheme>,
}

impl Places {
    /// Works the places out from the environment. `None` without a home
    /// directory, as for the settings file.
    fn find() -> Option<Self> {
        let settings = SettingsFile::in_user_config()?;
        let ours = settings.path().parent()?;
        let desktops = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        Some(Self {
            config_home: ours.parent()?.to_owned(),
            home: std::env::var_os("HOME").map(PathBuf::from),
            themes: ours.join("themes"),
            platform_theme: std::env::var("QT_QPA_PLATFORMTHEME").ok(),
            on_plasma: desktops.split(':').any(|name| name == "KDE"),
        })
    }

    fn look(&self) -> Seen {
        let files = desktop::scheme_files(
            &self.config_home,
            self.home.as_deref(),
            self.platform_theme.as_deref(),
            self.on_plasma,
        );
        let stamps = files
            .watched
            .iter()
            .map(|file| library::stamp(file))
            .collect();
        Seen {
            files,
            stamps,
            themes: library::user_theme_files(&self.themes),
        }
    }

    fn read(&self, seen: &Seen) -> FromFiles {
        let (scheme, kde_accent) = desktop::read_scheme_files(&seen.files, &self.config_home);
        FromFiles {
            scheme,
            kde_accent,
            user: library::user_themes(&self.themes),
        }
    }
}

/// Everything QML is shown, worked out from the settings and the desktop.
#[derive(Debug, Clone, PartialEq)]
struct Shown {
    theme: Theme,
    problem: String,
    entries: Vec<Entry>,
    accent_source: &'static str,
    custom_accent: String,
    font_size: &'static str,
    floating_lyrics: &'static str,
}

/// A colour as settings write one, or `None`.
fn setting_color(text: &str) -> Option<Color> {
    let text = text.trim();
    (text.len() == 7).then(|| text.parse().ok()).flatten()
}

fn shown(appearance: &Appearance, desktop: &Desktop, user: &[UserTheme]) -> Shown {
    let custom = setting_color(&appearance.accent_color);
    let (accent, accent_source) = match (appearance.accent_source, custom) {
        (AccentSource::Custom, Some(color)) => (AccentChoice::Custom(color), "custom"),
        (AccentSource::Kde, _) => (AccentChoice::Kde, "kde"),
        (AccentSource::Portal, _) => (AccentChoice::Portal, "portal"),
        (AccentSource::Theme | AccentSource::Custom, _) => (AccentChoice::Theme, "theme"),
    };
    let (text_size, font_size) = match appearance.font_size {
        FontSize::Small => (TextSize::Small, "small"),
        FontSize::Medium => (TextSize::Medium, "medium"),
        FontSize::Large => (TextSize::Large, "large"),
    };
    let choice = Choice {
        theme: &appearance.theme,
        accent,
        text_size,
    };
    let resolved = library::resolve(choice, desktop, user);
    // What "Custom" starts from: the colour chosen before while it is in
    // use, and otherwise the accent on show, so that choosing "Custom"
    // changes nothing until a colour is picked.
    let in_use = resolved.theme.palette.accent;
    let custom_accent = match accent {
        AccentChoice::Custom(color) => color,
        _ => in_use,
    };
    Shown {
        custom_accent: custom_accent.to_string(),
        theme: resolved.theme,
        problem: resolved.problem.unwrap_or_default(),
        entries: library::entries(desktop, user),
        accent_source,
        font_size,
        floating_lyrics: match appearance.floating_lyrics {
            FloatingLyrics::Off => "off",
            FloatingLyrics::Line => "line",
            FloatingLyrics::Scroll => "scroll",
        },
    }
}

/// A colour as Qt writes one: `#rrggbb`, or `#aarrggbb` when it is not
/// solid. A colour that is not solid is laid over `under`, since tokens
/// are solid.
fn qt_color(text: &str, under: Option<Color>) -> Option<Color> {
    let hex = text.trim().strip_prefix('#')?;
    if !hex.is_ascii() {
        return None;
    }
    match hex.len() {
        6 => format!("#{hex}").parse().ok(),
        8 => {
            let alpha = u8::from_str_radix(&hex[..2], 16).ok()?;
            let color: Color = format!("#{}", &hex[2..]).parse().ok()?;
            let under = under?;
            Some(under.mix(color, f32::from(alpha) / 255.0))
        }
        _ => None,
    }
}

fn string_list<S: AsRef<str>>(strings: impl IntoIterator<Item = S>) -> QStringList {
    let mut list = QList::<QString>::default();
    for string in strings {
        list.append(QString::from(string.as_ref()));
    }
    QStringList::from(&list)
}

fn portal_appearance(given: portal::Appearance) -> PortalAppearance {
    PortalAppearance {
        scheme: desktop::portal_scheme(given.color_scheme),
        accent: given
            .accent
            .and_then(|(red, green, blue)| desktop::portal_accent(red, green, blue)),
        high_contrast: given.contrast == 1,
    }
}

impl cxx_qt::Initialize for qobject::ThemeTokens {
    /// Works the theme out before anything is drawn, then follows the
    /// settings, the files and the portal for as long as the object lives.
    fn initialize(mut self: Pin<&mut Self>) {
        let Some(context) = context::get() else {
            return;
        };
        // Before anything is read, or a change between the two is missed.
        let mut events = context.app.subscribe();
        let places = Places::find();
        let mut seen = Seen::default();
        if let Some(places) = &places {
            // Read here, not on the watching task, so that the window's
            // first frame is already in the right colours.
            seen = places.look();
            let files = places.read(&seen);
            {
                let mut state = self.as_mut().rust_mut();
                state.desktop.scheme = files.scheme;
                state.desktop.kde_accent = files.kde_accent;
                state.user = files.user;
            }
            let folder = places.themes.to_string_lossy().into_owned();
            self.as_mut().set_themes_folder(QString::from(folder));
        }
        let appearance = context.app.settings().appearance;
        if appearance.theme == library::PORTAL || appearance.accent_source == AccentSource::Portal {
            // For the same reason, and only when the choice needs it.
            let read = async { tokio::time::timeout(PORTAL_AT_START, portal::read()).await };
            if let Ok(Ok(given)) = context.runtime.block_on(read) {
                self.as_mut().rust_mut().desktop.portal = portal_appearance(given);
            }
        }
        self.as_mut().refresh();

        // The settings.
        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            loop {
                match events.recv().await {
                    Ok(Event::SettingsChanged) | Err(RecvError::Lagged(_)) => {
                        if qt_thread.queue(|theme| theme.refresh()).is_err() {
                            break;
                        }
                    }
                    Ok(_) => {}
                    Err(RecvError::Closed) => break,
                }
            }
        });

        // The portal.
        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            let followed = portal::follow(|given| {
                let given = portal_appearance(given);
                qt_thread
                    .queue(move |mut theme| {
                        theme.as_mut().rust_mut().desktop.portal = given;
                        theme.refresh();
                    })
                    .is_ok()
            })
            .await;
            if let Err(error) = followed {
                tracing::info!(%error, "the Portal theme has nothing to follow");
            }
        });

        // The files.
        let Some(places) = places else {
            return;
        };
        let qt_thread = self.qt_thread();
        context.runtime.spawn(async move {
            let mut ticks = tokio::time::interval(WATCH_EVERY);
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                ticks.tick().await;
                let (looked, before) = (places.clone(), seen.clone());
                let change = tokio::task::spawn_blocking(move || {
                    let now = looked.look();
                    (now != before).then(|| {
                        let files = looked.read(&now);
                        (now, files)
                    })
                })
                .await;
                let Ok(Some((now, files))) = change else {
                    continue;
                };
                seen = now;
                let queued = qt_thread.queue(move |mut theme| {
                    {
                        let mut state = theme.as_mut().rust_mut();
                        state.desktop.scheme = files.scheme;
                        state.desktop.kde_accent = files.kde_accent;
                        state.user = files.user;
                    }
                    theme.refresh();
                });
                // Queuing fails once the object is destroyed.
                if queued.is_err() {
                    break;
                }
            }
        });
    }
}

impl qobject::ThemeTokens {
    /// Works out what to show from the settings and what is known of the
    /// desktop, and shows it. Nothing is read from disk here.
    fn refresh(mut self: Pin<&mut Self>) {
        let appearance = context::get()
            .map(|context| context.app.settings().appearance)
            .unwrap_or_default();
        let shown = shown(&appearance, &self.desktop, &self.user);
        let kde_accent = self.desktop.kde_accent;
        let portal_accent = self.desktop.portal.accent;
        let color = color_string;
        let optional = |color: Option<Color>| color.map(color_string).unwrap_or_default();

        let theme = &shown.theme;
        let p = &theme.palette;
        self.as_mut().set_dark(theme.scheme == Scheme::Dark);
        self.as_mut().set_background(color(p.background));
        self.as_mut().set_surface(color(p.surface));
        self.as_mut().set_surface_raised(color(p.surface_raised));
        self.as_mut().set_border(color(p.border));
        self.as_mut().set_text(color(p.text));
        self.as_mut().set_text_muted(color(p.text_muted));
        self.as_mut().set_accent(color(p.accent));
        self.as_mut().set_accent_text(color(p.on_accent));
        self.as_mut().set_danger(color(p.danger));
        self.as_mut()
            .set_font_family(QString::from(theme.typography.family.as_str()));
        self.as_mut()
            .set_base_size(f64::from(theme.typography.base_size));
        self.as_mut().set_radius(f64::from(theme.shape.radius));
        self.as_mut().set_spacing(f64::from(theme.shape.spacing));

        self.as_mut()
            .set_theme_id(QString::from(appearance.theme.as_str()));
        self.as_mut()
            .set_theme_ids(string_list(shown.entries.iter().map(|entry| &entry.id)));
        self.as_mut()
            .set_theme_names(string_list(shown.entries.iter().map(|entry| &entry.name)));
        self.as_mut()
            .set_theme_looks(string_list(shown.entries.iter().map(|entry| {
                entry.look.map_or_else(String::new, |look| {
                    look.map(|color| color.to_string()).join(" ")
                })
            })));
        self.as_mut().set_problem(QString::from(shown.problem));
        self.as_mut()
            .set_accent_source(QString::from(shown.accent_source));
        self.as_mut()
            .set_custom_accent(QString::from(shown.custom_accent));
        self.as_mut()
            .set_accent_names(string_list(theme.accents.iter().map(|accent| &accent.name)));
        self.as_mut().set_accent_colors(string_list(
            theme.accents.iter().map(|accent| accent.color.to_string()),
        ));
        self.as_mut().set_kde_accent(optional(kde_accent));
        self.as_mut().set_portal_accent(optional(portal_accent));
        self.as_mut().set_font_size(QString::from(shown.font_size));
        self.as_mut()
            .set_floating_lyrics(QString::from(shown.floating_lyrics));
    }

    /// Changes the appearance settings by way of the core, which tells
    /// everyone, this object included.
    fn change(change: impl FnOnce(&mut Appearance)) {
        let Some(context) = context::get() else {
            return;
        };
        let mut appearance = context.app.settings().appearance;
        change(&mut appearance);
        context.runtime.spawn(async move {
            let command = Command::SetAppearance(appearance);
            if let Err(error) = context.app.dispatch(command).await {
                tracing::warn!(%error, "could not change the appearance");
            }
        });
    }

    /// Uses a theme. See the bridge declaration.
    pub fn choose_theme(self: Pin<&mut Self>, id: &QString) {
        let id = id.to_string();
        Self::change(|appearance| appearance.theme = id);
    }

    /// Chooses the accent. See the bridge declaration.
    pub fn choose_accent(self: Pin<&mut Self>, source: &QString, color: &QString) -> bool {
        let source = match source.to_string().as_str() {
            "theme" => AccentSource::Theme,
            "custom" => AccentSource::Custom,
            "kde" => AccentSource::Kde,
            "portal" => AccentSource::Portal,
            _ => return false,
        };
        let color = if source == AccentSource::Custom {
            let Some(color) = setting_color(&color.to_string()) else {
                return false;
            };
            Some(color.to_string())
        } else {
            None
        };
        Self::change(|appearance| {
            appearance.accent_source = source;
            if let Some(color) = color {
                appearance.accent_color = color;
            }
        });
        true
    }

    /// Sets the text size. See the bridge declaration.
    pub fn choose_font_size(self: Pin<&mut Self>, size: &QString) {
        let size = match size.to_string().as_str() {
            "small" => FontSize::Small,
            "large" => FontSize::Large,
            _ => FontSize::Medium,
        };
        Self::change(|appearance| appearance.font_size = size);
    }

    /// Sets how floating lyrics are shown. See the bridge declaration.
    pub fn choose_floating_lyrics(self: Pin<&mut Self>, how: &QString) {
        let how = match how.to_string().as_str() {
            "off" => FloatingLyrics::Off,
            "scroll" => FloatingLyrics::Scroll,
            _ => FloatingLyrics::Line,
        };
        Self::change(|appearance| appearance.floating_lyrics = how);
    }

    /// Takes up Qt's palette. See the bridge declaration.
    pub fn use_palette(
        mut self: Pin<&mut Self>,
        window: &QString,
        base: &QString,
        button: &QString,
        text: &QString,
        placeholder_text: &QString,
        highlight: &QString,
        highlighted_text: &QString,
    ) {
        let read = |color: &QString, under| qt_color(&color.to_string(), under);
        let palette = (|| {
            let base = read(base, None)?;
            let text = read(text, Some(base))?;
            Some(QtPalette {
                window: read(window, Some(base))?,
                base,
                button: read(button, Some(base))?,
                text,
                // Qt's own is the text colour at half strength.
                placeholder_text: read(placeholder_text, Some(base))?,
                highlight: read(highlight, Some(base))?,
                highlighted_text: read(highlighted_text, Some(base))?,
            })
        })();
        if palette.is_none() {
            tracing::debug!("Qt gave a palette that could not be read");
        }
        if self.desktop.palette != palette {
            self.as_mut().rust_mut().desktop.palette = palette;
            self.refresh();
        }
    }
}

fn color_string(color: Color) -> QString {
    QString::from(color.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qts_colours_are_read_solid_or_not() {
        let white = Color::rgb(255, 255, 255);
        assert_eq!(
            qt_color("#336699", None),
            Some(Color::rgb(0x33, 0x66, 0x99))
        );
        // Half-strength black over white is a mid grey.
        assert_eq!(
            qt_color("#80000000", Some(white)),
            Some(Color::rgb(127, 127, 127))
        );
        assert_eq!(
            qt_color("#ff102030", Some(white)),
            Some(Color::rgb(0x10, 0x20, 0x30))
        );
        assert_eq!(qt_color("#80000000", None), None);
        assert_eq!(qt_color("red", None), None);
        assert_eq!(qt_color("#12345", None), None);
    }

    #[test]
    fn the_settings_decide_what_is_shown() {
        let desktop = Desktop {
            kde_accent: Some(Color::rgb(0, 120, 215)),
            ..Desktop::default()
        };
        let mut appearance = Appearance {
            theme: "nord".to_owned(),
            ..Appearance::default()
        };
        let plain = shown(&appearance, &desktop, &[]);
        let nord = library::builtin("nord").expect("built in");
        assert_eq!(plain.theme.palette, nord.palette);
        assert_eq!(plain.accent_source, "theme");
        assert_eq!(plain.font_size, "medium");
        assert_eq!(plain.floating_lyrics, "line");
        assert_eq!(plain.problem, "");
        // The custom colour on offer starts as the one in use.
        assert_eq!(plain.custom_accent, nord.palette.accent.to_string());
        assert_eq!(plain.entries.len(), 19);

        appearance.accent_source = AccentSource::Custom;
        appearance.accent_color = "#ff3366".to_owned();
        appearance.font_size = FontSize::Large;
        appearance.floating_lyrics = FloatingLyrics::Scroll;
        let custom = shown(&appearance, &desktop, &[]);
        assert_eq!(custom.floating_lyrics, "scroll");
        assert_eq!(custom.theme.palette.accent, Color::rgb(0xff, 0x33, 0x66));
        assert_eq!(custom.theme.typography.base_size, 16);
        assert_eq!(
            (custom.accent_source, custom.font_size),
            ("custom", "large")
        );

        appearance.accent_source = AccentSource::Kde;
        let kde = shown(&appearance, &desktop, &[]);
        assert_eq!(kde.theme.palette.accent, Color::rgb(0, 120, 215));

        appearance.theme = "gone.toml".to_owned();
        let gone = shown(&appearance, &desktop, &[]);
        assert!(gone.problem.contains("gone.toml"));
        assert_eq!(
            gone.theme.palette.background,
            Theme::dark().palette.background
        );
    }
}
