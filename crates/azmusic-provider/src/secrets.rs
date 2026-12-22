// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Where a provider keeps what it needs to stay signed in.
//!
//! A provider is handed a [`SecretStore`] rather than choosing a place
//! itself, so the application decides where secrets live (the desktop
//! keyring) and tests keep them in memory.

use std::collections::HashMap;
use std::sync::Mutex;

use async_trait::async_trait;

/// Why a secret could not be read or written. The text is for the user and
/// must never contain the secret.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct SecretError(pub String);

/// A place to keep secrets between runs.
///
/// A key names one secret; a provider uses its own id. Implementations
/// must not log a secret or put one in an error.
#[async_trait]
pub trait SecretStore: Send + Sync {
    /// Where secrets are kept, in words for the user, such as
    /// `the desktop keyring`.
    fn place(&self) -> String;

    /// The secret kept under `key`. `Ok(None)` when there is none.
    async fn load(&self, key: &str) -> Result<Option<String>, SecretError>;

    /// Keeps `secret` under `key`, replacing what was there.
    async fn save(&self, key: &str, secret: &str) -> Result<(), SecretError>;

    /// Forgets what is kept under `key`. Not an error when there is nothing.
    async fn clear(&self, key: &str) -> Result<(), SecretError>;
}

/// Secrets kept in memory and gone when the program ends: for tests, and
/// for running without anywhere better.
#[derive(Default)]
pub struct MemorySecrets(Mutex<HashMap<String, String>>);

impl MemorySecrets {
    /// An empty store.
    pub fn new() -> Self {
        Self::default()
    }

    fn secrets(&self) -> std::sync::MutexGuard<'_, HashMap<String, String>> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl std::fmt::Debug for MemorySecrets {
    /// Never prints a secret.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "MemorySecrets({} kept)", self.secrets().len())
    }
}

#[async_trait]
impl SecretStore for MemorySecrets {
    fn place(&self) -> String {
        "memory, until azmusic closes".into()
    }

    async fn load(&self, key: &str) -> Result<Option<String>, SecretError> {
        Ok(self.secrets().get(key).cloned())
    }

    async fn save(&self, key: &str, secret: &str) -> Result<(), SecretError> {
        self.secrets().insert(key.to_owned(), secret.to_owned());
        Ok(())
    }

    async fn clear(&self, key: &str) -> Result<(), SecretError> {
        self.secrets().remove(key);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn keeps_replaces_and_forgets() {
        let store = MemorySecrets::new();
        assert_eq!(store.load("a").await, Ok(None));
        store.save("a", "one").await.unwrap();
        store.save("a", "two").await.unwrap();
        assert_eq!(store.load("a").await, Ok(Some("two".into())));
        store.clear("a").await.unwrap();
        store.clear("a").await.unwrap();
        assert_eq!(store.load("a").await, Ok(None));
    }

    #[test]
    fn debug_does_not_print_secrets() {
        let store = MemorySecrets::new();
        store.secrets().insert("a".into(), "hunter2".into());
        assert!(!format!("{store:?}").contains("hunter2"));
    }
}
