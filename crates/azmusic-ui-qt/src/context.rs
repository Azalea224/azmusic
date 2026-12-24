// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the bridge objects need to reach the core.
//!
//! QML creates the bridge objects itself, so they cannot be handed the core
//! through a constructor. [`crate::run`] stores it here before any QML loads.

use std::path::PathBuf;
use std::sync::OnceLock;

use azmusic_core::{App, LogBuffer};
use azmusic_model::ProviderId;
use tokio::runtime::Handle;

/// Everything the interface needs from the rest of the application.
#[derive(Debug, Clone)]
pub struct Context {
    /// The application core.
    pub app: App,
    /// Where async work runs, so the Qt thread never blocks.
    pub runtime: Handle,
    /// The provider the window shows where the core names none, which
    /// it only does with no provider at all. Use [`Context::source`].
    pub provider: ProviderId,
    /// Where the user puts plugins, to tell them; `None` when there is
    /// no such place.
    pub plugins_folder: Option<PathBuf>,
    /// The recent lines of the log, which whoever set logging up writes
    /// to. The diagnostics page shows them.
    pub log: LogBuffer,
    /// The files and folders azmusic uses, each with what it is, for the
    /// diagnostics page to list.
    pub places: Vec<(String, PathBuf)>,
}

impl Context {
    /// The music source the window is showing: whose home, search,
    /// library and account it is. The core keeps which.
    pub fn source(&self) -> ProviderId {
        self.app.source().unwrap_or_else(|| self.provider.clone())
    }
}

static CONTEXT: OnceLock<Context> = OnceLock::new();

/// Stores the context. Only the first call has any effect.
pub(crate) fn set(context: Context) {
    let _ = CONTEXT.set(context);
}

/// The context, or `None` when a bridge object is created outside
/// [`crate::run`], as QML tooling does.
pub(crate) fn get() -> Option<&'static Context> {
    CONTEXT.get()
}
