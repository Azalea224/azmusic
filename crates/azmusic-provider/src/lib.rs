// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The contract between azmusic and a music service.
//!
//! A [`Provider`] is one service: YouTube Music today, others later. The core
//! never calls a service directly; it calls this trait. The WebAssembly
//! `provider` world in `azmusic-plugin-api` mirrors it, so a third-party
//! provider plugin and the built-in one answer the same questions.
//!
//! Most methods are optional. A provider advertises what it can do through
//! [`Provider::capabilities`], and every optional method has a default that
//! returns [`ProviderError::Unsupported`]. Callers check capabilities first
//! and hide what is not available.

mod capability;
mod error;
mod later;
mod listening;
mod playback;
mod provider;
mod requirement;
mod resolver;
mod save;
mod secrets;

#[cfg(any(test, feature = "testkit"))]
pub mod testkit;

pub use capability::{Capabilities, Capability};
pub use error::{ProviderError, Result};
pub use later::Later;
pub use listening::{Imported, Listened};
pub use playback::{
    OwnServer, Playback, PlayerSession, SessionCommand, SessionEvent, StreamDescriptor,
    StreamPiece, StreamPieces, is_plain_header,
};
pub use provider::{
    Account, Application, AuthState, Browser, Credentials, LibraryPart, LibrarySection, LinkSignIn,
    LinkTarget, Needed, NewPlaylist, PlaylistPrivacy, Provider, ServerSignIn, SignInChoice,
    SignInMethod, SourceKind,
};
pub use requirement::{Requirement, RequirementState, find_program};
pub use resolver::{AudioQuality, ResolveOptions, StreamResolver};
pub use save::{SaveTarget, SavedFile, is_extension};
pub use secrets::{MemorySecrets, SecretError, SecretStore};
