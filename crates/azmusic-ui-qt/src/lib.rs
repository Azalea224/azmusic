// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The azmusic interface.
//!
//! This is the only crate that touches Qt. Everything Qt-specific stays in
//! here, behind [`run`], so the rest of the workspace builds and tests
//! without Qt and the interface toolkit can be replaced without touching the
//! core. See `docs/src/adr/0002-ui-toolkit.md` for why.
//!
//! The QML files in `qml/` are the interface. The Rust types in
//! [`bridge`], [`search`], [`queue`] and [`player`] are what QML can see of the
//! application. They hold no logic: they pass requests to the core and copy
//! its answers into Qt properties.

pub mod account;
mod activation;
pub mod bridge;
mod cards;
pub mod comments;
mod context;
pub mod diagnostics;
pub mod extensions;
mod format;
mod graphics;
mod items;
mod memory;
pub mod offline;
pub mod pages;
pub mod player;
pub mod preferences;
pub mod queue;
pub mod search;
pub mod sources;
pub mod suggestions;
mod text;
pub mod theme;

pub use context::Context;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use cxx_qt_lib::{QGuiApplication, QQmlApplicationEngine, QString, QUrl};

/// The reverse-DNS application id. Used for the Wayland app id, the desktop
/// file name and the D-Bus name.
pub const APP_ID: &str = "io.github.azalea224.azmusic";

/// When this environment variable is set, the window closes itself shortly
/// after it has shown. Used by the start-up check in CI.
pub const QUIT_AFTER_START_ENV: &str = "AZMUSIC_QUIT_AFTER_START";

/// Where the QML entry point is bundled inside the executable.
const MAIN_QML: &str = "qrc:/qt/qml/io/github/azalea224/azmusic/qml/Main.qml";

/// Puts the C library's number formatting back to the `C` locale.
///
/// Qt switches the whole process to the user's locale when the application
/// object is created. libmpv, which shares the process, needs numbers
/// formatted the `C` way and documents that embedders must do this. Qt's
/// own number formatting goes through `QLocale` and is not affected.
#[allow(unsafe_code)]
fn keep_c_numeric_locale() {
    // SAFETY: called once on the main thread before any other thread
    // formats numbers through the C library; the argument is a valid,
    // NUL-terminated string.
    unsafe {
        libc::setlocale(libc::LC_NUMERIC, c"C".as_ptr());
    }
}

/// Opens the main window and runs until the user quits. Returns the process
/// exit code, which is 1 if the interface could not be loaded.
///
/// The binary must call `cxx_qt::init_crate!(azmusic_ui_qt)` before this, so
/// the linker keeps the generated Qt registration code.
pub fn run(context: Context) -> i32 {
    // Before Qt has anything to say, so that the diagnostics page has
    // the warnings from loading the interface too.
    diagnostics::catch_qt_messages(&context.log);
    memory::keep_handing_back(&context.app, &context.runtime);
    // Read once: Qt asks what to draw with when the first window is made.
    let by_the_processor = context.app.settings().general.software_rendering;
    context::set(context);

    graphics::ask_for_full_colour();
    let mut app = QGuiApplication::new();
    if let Some(mut app) = app.as_mut() {
        app.as_mut().set_application_name(&QString::from("azmusic"));
        app.as_mut()
            .set_application_version(&QString::from(env!("CARGO_PKG_VERSION")));
        app.as_mut()
            .set_organization_domain(&QString::from("azalea224.github.io"));
        QGuiApplication::set_desktop_file_name(&QString::from(APP_ID));
    }
    keep_c_numeric_locale();
    // Before the first text there is.
    text::draw_natively();
    if by_the_processor {
        tracing::info!("the windows are drawn without the graphics card, as the settings say");
        graphics::draw_without_card();
    }

    // Without this check a QML error would leave the process running with
    // no window, which looks like a hang.
    let failed = Arc::new(AtomicBool::new(false));
    let mut engine = QQmlApplicationEngine::new();
    if let Some(mut engine) = engine.as_mut() {
        let flag = Arc::clone(&failed);
        let _connection = engine
            .as_mut()
            .on_object_creation_failed(move |_, _| flag.store(true, Ordering::Relaxed));
        engine.load(&QUrl::from(MAIN_QML));
    }
    if failed.load(Ordering::Relaxed) {
        eprintln!("azmusic: the interface failed to load; see the QML errors above");
        return 1;
    }

    match app.as_mut() {
        Some(app) => app.exec(),
        None => 1,
    }
}
