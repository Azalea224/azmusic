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

use azmusic_core::{Event, Heard, PageRef};
use cxx_qt::Threading;
use cxx_qt_lib::QString;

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
        /// are the user's settings of those names. `pluginsFolder` is
        /// where the user puts plugins, or empty when there is nowhere.
        #[qobject]
        #[qml_element = "App"]
        #[qml_singleton]
        #[qproperty(QString, name)]
        #[qproperty(QString, version)]
        #[qproperty(bool, quit_after_start, cxx_name = "quitAfterStart")]
        #[qproperty(bool, tray_present, cxx_name = "trayPresent")]
        #[qproperty(bool, close_to_tray, cxx_name = "closeToTray")]
        #[qproperty(bool, start_minimized, cxx_name = "startMinimized")]
        #[qproperty(QString, plugins_folder, cxx_name = "pluginsFolder")]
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

        /// Another part of the application, such as the tray icon, asked
        /// for the settings.
        #[qsignal]
        #[cxx_name = "settingsRequested"]
        fn settings_requested(self: Pin<&mut AppInfo>);

        /// Another part of the application asked for it to close.
        #[qsignal]
        #[cxx_name = "quitRequested"]
        fn quit_requested(self: Pin<&mut AppInfo>);

        /// Tells the user something in passing that needs no answer, such
        /// as that a link was copied: the window shows it for a moment.
        /// Any part of the interface may call this; `said` follows.
        #[qinvokable]
        fn say(self: Pin<&mut AppInfo>, text: &QString);

        /// Something to show the user for a moment.
        #[qsignal]
        fn said(self: Pin<&mut AppInfo>, text: QString);

        /// A source has followed the podcasts of a list it was handed:
        /// `added` are followed now that were not, `already` were
        /// followed before, and `left_out` there was no room for. For
        /// the window to say in passing.
        #[qsignal]
        #[cxx_name = "listImported"]
        fn list_imported(self: Pin<&mut AppInfo>, added: i32, already: i32, left_out: i32);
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
    plugins_folder: QString,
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
            plugins_folder: context::get()
                .and_then(|context| context.plugins_folder.as_deref())
                .map(|folder| QString::from(folder.to_string_lossy().as_ref()))
                .unwrap_or_default(),
        }
    }
}

impl qobject::AppInfo {
    /// Shows a passing notice. See the bridge declaration.
    pub fn say(self: Pin<&mut Self>, text: &QString) {
        self.said(text.clone());
    }

    /// Asks the window to open a page.
    fn open_page(self: Pin<&mut Self>, page: &PageRef) {
        let (kind, id) = match page {
            PageRef::Album(id) => ("album", id.to_string()),
            PageRef::Artist(id) => ("artist", id.to_string()),
            PageRef::Playlist(id) => ("playlist", id.to_string()),
            PageRef::Podcast(id) => ("podcast", id.to_string()),
        };
        self.page_requested(QString::from(kind), QString::from(id));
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
        // This is what has the window open a page, so it is what takes the
        // one a link asked for before there was a window.
        let (mut events, early) = context.app.listen_for_pages();
        if let Some(page) = early {
            // Queued, and so done once the window is up: it opens its
            // first page as it is completed, which would take the place of
            // this one. Fails only once the object is destroyed.
            let _ = qt_thread.queue(move |app| app.open_page(&page));
        }
        // The tray may have appeared between the object being made and the
        // subscription.
        self.as_mut().set_tray_present(context.app.tray_present());
        context.runtime.spawn(async move {
            loop {
                let queued = match events.recv().await {
                    Some(Heard::Event(Event::ShowWindowRequested(token))) => {
                        qt_thread.queue(move |app| {
                            // The signal's handlers run before it returns, and
                            // they are what shows the window.
                            crate::activation::with_token(token.as_ref(), || app.show_requested());
                        })
                    }
                    Some(Heard::Event(Event::ToggleWindowRequested)) => {
                        qt_thread.queue(|app| app.toggle_requested())
                    }
                    Some(Heard::Event(Event::ShowSettingsRequested)) => {
                        qt_thread.queue(|app| app.settings_requested())
                    }
                    // A restart closes the window as a quit does; the binary
                    // is what starts azmusic again.
                    Some(Heard::Event(Event::QuitRequested | Event::RestartRequested)) => {
                        qt_thread.queue(|app| app.quit_requested())
                    }
                    Some(Heard::Event(Event::OpenPageRequested(page))) => {
                        qt_thread.queue(move |app| app.open_page(&page))
                    }
                    Some(Heard::Event(Event::TrayChanged(present))) => {
                        qt_thread.queue(move |app| app.set_tray_present(present))
                    }
                    Some(Heard::Event(Event::SettingsChanged)) => {
                        let general = context.app.settings().general;
                        qt_thread.queue(move |app| app.set_close_to_tray(general.minimize_to_tray))
                    }
                    Some(Heard::Event(Event::SubscriptionsImported { imported, .. })) => {
                        let count = |count: u32| i32::try_from(count).unwrap_or(i32::MAX);
                        let (added, already) = (count(imported.added), count(imported.already));
                        let left_out = count(imported.left_out);
                        qt_thread.queue(move |app| app.list_imported(added, already, left_out))
                    }
                    Some(Heard::Event(_)) => Ok(()),
                    // What can be read again is; a request among what was
                    // missed is still to come.
                    Some(Heard::Missed) => {
                        let present = context.app.tray_present();
                        let general = context.app.settings().general;
                        qt_thread.queue(move |mut app| {
                            app.as_mut().set_tray_present(present);
                            app.set_close_to_tray(general.minimize_to_tray);
                        })
                    }
                    None => break,
                };
                // Queuing fails once the object is destroyed.
                if queued.is_err() {
                    break;
                }
            }
        });
    }
}
