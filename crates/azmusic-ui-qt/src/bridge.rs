// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What QML can see of the application.
//!
//! Each `#[qobject]` here becomes a type QML can create. Keep these thin:
//! they translate between Qt types and the core, and hold no logic of their
//! own.

// The CXX bridge declares foreign C++ types, which needs `unsafe` blocks.
#![allow(unsafe_code)]
// CXX-Qt generates a handler type for each signal, without `Debug`.
#![allow(missing_debug_implementations)]

use std::pin::Pin;

use azmusic_core::{Event, PageRef};
use azmusic_theme::{Scheme, Theme};
use cxx_qt::Threading;
use cxx_qt_lib::QString;
use tokio::sync::broadcast::error::RecvError;

use crate::context;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
    }

    extern "RustQt" {
        /// Facts about this build and how the window should behave. QML
        /// reaches it as the singleton `App`.
        ///
        /// `trayPresent` says whether a tray icon is on show, which is what
        /// makes hiding the window safe. `closeToTray` and `startMinimized`
        /// are the user's settings of those names.
        #[qobject]
        #[qml_element = "App"]
        #[qml_singleton]
        #[qproperty(QString, name)]
        #[qproperty(QString, version)]
        #[qproperty(bool, quit_after_start, cxx_name = "quitAfterStart")]
        #[qproperty(bool, tray_present, cxx_name = "trayPresent")]
        #[qproperty(bool, close_to_tray, cxx_name = "closeToTray")]
        #[qproperty(bool, start_minimized, cxx_name = "startMinimized")]
        type AppInfo = super::AppInfoRust;

        /// Another part of the application, such as MPRIS, asked for the
        /// window to be brought to the front.
        #[qsignal]
        #[cxx_name = "showRequested"]
        fn show_requested(self: Pin<&mut AppInfo>);

        /// Another part of the application, such as the tray icon, asked
        /// for the window to be hidden if it is in front and brought to
        /// the front if it is not.
        #[qsignal]
        #[cxx_name = "toggleRequested"]
        fn toggle_requested(self: Pin<&mut AppInfo>);

        /// A link to an album, an artist or a playlist was opened. `kind`
        /// and `id` are what `PageModel.open` takes.
        #[qsignal]
        #[cxx_name = "pageRequested"]
        fn page_requested(self: Pin<&mut AppInfo>, kind: QString, id: QString);

        /// Another part of the application asked for it to close.
        #[qsignal]
        #[cxx_name = "quitRequested"]
        fn quit_requested(self: Pin<&mut AppInfo>);

        /// The active theme's design tokens.
        ///
        /// QML binds colours, sizes and spacing to these properties and never
        /// hard-codes them, so changing the theme restyles everything. QML
        /// reaches it as the singleton `Theme`.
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
        type ThemeTokens = super::ThemeTokensRust;

        /// Switches between the built-in dark and light themes.
        #[qinvokable]
        #[cxx_name = "useScheme"]
        fn use_scheme(self: Pin<&mut ThemeTokens>, dark: bool);
    }

    impl cxx_qt::Threading for AppInfo {}
    impl cxx_qt::Initialize for AppInfo {}
}

/// Backing data for [`qobject::AppInfo`].
#[derive(Debug)]
pub struct AppInfoRust {
    name: QString,
    version: QString,
    /// Set by the `AZMUSIC_QUIT_AFTER_START` environment variable. The
    /// window closes itself once it has shown, which lets CI check that the
    /// interface loads without anyone there to close it.
    quit_after_start: bool,
    tray_present: bool,
    close_to_tray: bool,
    start_minimized: bool,
}

impl Default for AppInfoRust {
    fn default() -> Self {
        // The settings are read here, not in `initialize`, so that the
        // window's first frame already knows whether to stay hidden.
        let app = context::get().map(|context| &context.app);
        let general = app.map(|app| app.settings().general).unwrap_or_default();
        let quit_after_start = std::env::var_os(crate::QUIT_AFTER_START_ENV).is_some();
        Self {
            name: QString::from("azmusic"),
            version: QString::from(env!("CARGO_PKG_VERSION")),
            quit_after_start,
            tray_present: app.is_some_and(azmusic_core::App::tray_present),
            close_to_tray: general.minimize_to_tray,
            // A start-up check has to see the window.
            start_minimized: general.start_minimized && !quit_after_start,
        }
    }
}

impl cxx_qt::Initialize for qobject::AppInfo {
    /// Passes on requests for the window from clients that have none of
    /// their own, and follows the tray, for as long as the object lives.
    fn initialize(mut self: Pin<&mut Self>) {
        let Some(context) = context::get() else {
            return;
        };
        let qt_thread = self.qt_thread();
        let mut events = context.app.subscribe();
        // The tray may have appeared between the object being made and the
        // subscription.
        self.as_mut().set_tray_present(context.app.tray_present());
        context.runtime.spawn(async move {
            loop {
                let queued = match events.recv().await {
                    Ok(Event::ShowWindowRequested) => qt_thread.queue(|app| app.show_requested()),
                    Ok(Event::ToggleWindowRequested) => {
                        qt_thread.queue(|app| app.toggle_requested())
                    }
                    Ok(Event::QuitRequested) => qt_thread.queue(|app| app.quit_requested()),
                    Ok(Event::OpenPageRequested(page)) => {
                        let (kind, id) = match page {
                            PageRef::Album(id) => ("album", id.to_string()),
                            PageRef::Artist(id) => ("artist", id.to_string()),
                            PageRef::Playlist(id) => ("playlist", id.to_string()),
                        };
                        qt_thread.queue(move |app| {
                            app.page_requested(QString::from(kind), QString::from(id));
                        })
                    }
                    Ok(Event::TrayChanged(present)) => {
                        qt_thread.queue(move |app| app.set_tray_present(present))
                    }
                    Ok(Event::SettingsChanged) => {
                        let general = context.app.settings().general;
                        qt_thread.queue(move |app| app.set_close_to_tray(general.minimize_to_tray))
                    }
                    Ok(_) => Ok(()),
                    // A missed request cannot be recovered, but the tray's
                    // state can be read again.
                    Err(RecvError::Lagged(_)) => {
                        let present = context.app.tray_present();
                        qt_thread.queue(move |app| app.set_tray_present(present))
                    }
                    Err(RecvError::Closed) => break,
                };
                // Queuing fails once the object is destroyed.
                if queued.is_err() {
                    break;
                }
            }
        });
    }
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
}

impl From<&Theme> for ThemeTokensRust {
    fn from(theme: &Theme) -> Self {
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
            // Named differently from the token because `onAccent` would read as
            // a signal handler in QML.
            accent_text: QString::from(p.on_accent.to_string()),
            danger: QString::from(p.danger.to_string()),
            font_family: QString::from(theme.typography.family.as_str()),
            base_size: f64::from(theme.typography.base_size),
            radius: f64::from(theme.shape.radius),
            spacing: f64::from(theme.shape.spacing),
        }
    }
}

impl Default for ThemeTokensRust {
    fn default() -> Self {
        Self::from(&Theme::dark())
    }
}

impl qobject::ThemeTokens {
    /// Switches between the built-in dark and light themes.
    pub fn use_scheme(mut self: Pin<&mut Self>, dark: bool) {
        let theme = Theme::builtin(if dark { Scheme::Dark } else { Scheme::Light });
        let t = ThemeTokensRust::from(&theme);
        self.as_mut().set_dark(t.dark);
        self.as_mut().set_background(t.background);
        self.as_mut().set_surface(t.surface);
        self.as_mut().set_surface_raised(t.surface_raised);
        self.as_mut().set_border(t.border);
        self.as_mut().set_text(t.text);
        self.as_mut().set_text_muted(t.text_muted);
        self.as_mut().set_accent(t.accent);
        self.as_mut().set_accent_text(t.accent_text);
        self.as_mut().set_danger(t.danger);
        self.as_mut().set_font_family(t.font_family);
        self.as_mut().set_base_size(t.base_size);
        self.as_mut().set_radius(t.radius);
        self.as_mut().set_spacing(t.spacing);
    }
}
