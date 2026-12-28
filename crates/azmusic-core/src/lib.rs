// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The application core.
//!
//! [`App`] is the single entry point for everything that wants to drive or
//! observe azmusic: the QML interface, plugins, MPRIS, Discord presence, the
//! tray. They all do three things and nothing else:
//!
//! - **ask** for data with the async query methods (`search`, `snapshot`),
//! - **tell** the app to do something with [`App::dispatch`] and a
//!   [`Command`],
//! - **listen** for [`Event`]s from [`App::subscribe`], or with
//!   [`App::listen`], which loses no request and no failure.
//!
//! No client reaches past this API into a provider or the audio engine, which
//! is what lets services, front ends and integrations change independently.

mod activation;
mod add_ons;
mod app;
mod diagnostics;
mod extras;
mod offline;
mod persist;
mod queue;
pub mod settings;
mod streams;

pub use activation::ActivationToken;
pub use add_ons::AddOn;
pub use app::{
    App, Command, CoreError, Event, Heard, Listener, PageRef, PlayerSnapshot, PlayerStatus,
};
// What clients of the App need to name about accounts and the library,
// so they depend on the core alone.
pub use azmusic_provider::{
    Account, Application, AudioQuality, AuthState, Browser, Capability, Credentials, Imported,
    LibrarySection, LinkSignIn, Needed, PlaylistPrivacy, ProviderError, Requirement,
    RequirementState, ServerSignIn, SignInChoice, SignInMethod, SourceKind,
};
pub use diagnostics::{LOG_LINES, LogBuffer, LogLevel, LogLine};
pub use extras::{
    DiscordState, LYRICS_ROLE, PluginInfo, PluginSlot, PluginWidget, SLEEP_TIMER_ROLE, Source,
    SourceApplication, SourceNotice, UpdateState,
};
pub use offline::{FailedSave, OFFLINE_SOURCE, OfflineUsage, SaveNotice, SaveState, Saves};
pub use persist::keep_settings_saved;
pub use queue::{Queue, RepeatMode};
pub use settings::{Settings, SettingsFile};
