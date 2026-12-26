// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Errors a provider can report.

use serde::{Deserialize, Serialize};

use crate::Capability;

/// Shorthand for results from provider calls.
pub type Result<T, E = ProviderError> = std::result::Result<T, E>;

/// Why a provider call failed.
///
/// The variants are what the UI needs to react differently: prompt for
/// sign-in, offer a retry, or tell the user the resolver needs updating.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
pub enum ProviderError {
    /// The provider does not implement this feature at all.
    #[error("this provider does not support {0:?}")]
    Unsupported(Capability),
    /// The call needs a signed-in account.
    #[error("sign in to use this")]
    AuthRequired,
    /// The stored credentials were rejected. The user must sign in again.
    #[error("the saved sign-in is no longer valid")]
    AuthExpired,
    /// The item does not exist, or is not visible to this account.
    #[error("not found: {0}")]
    NotFound(String),
    /// The service is unreachable or timed out. Retrying may help.
    #[error("network problem: {0}")]
    Network(String),
    /// The service asked us to slow down.
    #[error("the service is rate limiting requests")]
    RateLimited,
    /// The service answered in a shape we could not read. This usually means
    /// the service changed and the provider, or its stream resolver, needs
    /// an update.
    #[error("unexpected response from the service: {0}")]
    Incompatible(String),
    /// The track exists but cannot be played here (region, age gate, paid).
    #[error("this track cannot be played: {0}")]
    Unplayable(String),
    /// Anything else.
    #[error("{0}")]
    Other(String),
}

impl ProviderError {
    /// Whether trying the same call again later could succeed without the
    /// user doing anything.
    pub fn is_transient(&self) -> bool {
        matches!(self, Self::Network(_) | Self::RateLimited)
    }
}
