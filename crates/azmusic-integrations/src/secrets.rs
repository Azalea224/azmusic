// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Where azmusic keeps what a provider needs to stay signed in.
//!
//! Three places, in order of preference:
//!
//! - [`Keyring`]: the desktop keyring, through the freedesktop
//!   [Secret Service] on the session bus. GNOME Keyring, KWallet and
//!   KeePassXC all offer it.
//! - [`PrivateFile`]: a file only the user can read, for a desktop with no
//!   keyring.
//! - [`MemorySecrets`]: nothing kept between runs, when there is not even
//!   a home directory.
//!
//! [`default_store`] picks the first that works.
//!
//! The keyring is spoken to with the `plain` session algorithm: the secret
//! crosses the session bus as it is. The bus is a local socket that only
//! the user's own programs can open, and those can ask the keyring for the
//! secret anyway, so encrypting it on the way would protect nothing.
//!
//! [Secret Service]: https://specifications.freedesktop.org/secret-service-spec/latest/

use std::collections::HashMap;
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use azmusic_provider::{MemorySecrets, SecretError, SecretStore};
use zbus::proxy::SignalStream;
use zbus::{Connection, DynamicType, Message, OwnedObjectPath, OwnedVariant, Proxy, Variant};

const SERVICE: &str = "org.freedesktop.secrets";
const SERVICE_PATH: &str = "/org/freedesktop/secrets";
const SERVICE_INTERFACE: &str = "org.freedesktop.Secret.Service";
const COLLECTION_INTERFACE: &str = "org.freedesktop.Secret.Collection";
const ITEM_INTERFACE: &str = "org.freedesktop.Secret.Item";
const PROMPT_INTERFACE: &str = "org.freedesktop.Secret.Prompt";
const SESSION_INTERFACE: &str = "org.freedesktop.Secret.Session";
const PROPERTIES_INTERFACE: &str = "org.freedesktop.DBus.Properties";

/// The collection used when the keyring names no default one. It is the
/// one desktops unlock at login.
const LOGIN_COLLECTION: &str = "/org/freedesktop/secrets/collection/login";

/// What the keyring answers in place of a path when there is nothing to
/// point at: no prompt to show, or no collection behind an alias.
const NO_OBJECT: &str = "/";

/// How long [`Keyring::connect`] waits for the keyring to show it is
/// there. Short, because the application is starting and has a fallback.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// How long the keyring gets to answer anything else. Long, because some
/// keyrings ask the user for a password before they answer at all, and a
/// prompt stays up until the user deals with it.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(120);

/// The desktop keyring, reached through the freedesktop Secret Service.
///
/// Each secret is one item in the keyring's default collection, labelled
/// `azmusic: <key>` and found again by its attributes
/// (`application = azmusic`, `key = <key>`).
///
/// A locked keyring is asked to unlock, which shows the desktop's own
/// password prompt. A prompt the user dismisses, or leaves for two
/// minutes, is an error.
pub struct Keyring {
    connection: Connection,
}

impl std::fmt::Debug for Keyring {
    /// There is nothing secret in here, and nothing worth printing.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Keyring").finish_non_exhaustive()
    }
}

impl Keyring {
    /// Finds the desktop keyring on the session bus.
    ///
    /// Fails, within a few seconds, when there is no session bus, when
    /// nothing on it offers the Secret Service, or when the keyring has no
    /// collection a secret could go in.
    pub async fn connect() -> Result<Self, SecretError> {
        let connecting = async {
            let connection = Connection::session().await.map_err(|error| {
                SecretError(format!("the session bus could not be used: {error}"))
            })?;
            let keyring = Self { connection };
            // Asking for the collection starts the keyring if the bus knows
            // how to, and shows whether a later save has somewhere to go.
            keyring.collection().await?;
            Ok(keyring)
        };
        match tokio::time::timeout(CONNECT_TIMEOUT, connecting).await {
            Ok(result) => result,
            Err(_) => Err(SecretError(format!(
                "the desktop keyring did not answer within {} seconds",
                CONNECT_TIMEOUT.as_secs()
            ))),
        }
    }

    /// Calls a method of the keyring and waits for its answer.
    async fn call<B>(
        &self,
        path: &str,
        interface: &str,
        method: &str,
        body: &B,
    ) -> Result<Message, SecretError>
    where
        B: serde::Serialize + DynamicType,
    {
        let call = self
            .connection
            .call_method(Some(SERVICE), path, Some(interface), method, body);
        match tokio::time::timeout(ANSWER_TIMEOUT, call).await {
            Ok(Ok(reply)) => Ok(reply),
            Ok(Err(error)) => Err(refused(&error)),
            Err(_) => Err(SecretError(format!(
                "the desktop keyring did not answer within {} seconds",
                ANSWER_TIMEOUT.as_secs()
            ))),
        }
    }

    /// The collection new secrets go in: the keyring's default one, or the
    /// login collection when it names none. An error when it has neither.
    async fn collection(&self) -> Result<OwnedObjectPath, SecretError> {
        let reply = self
            .call(SERVICE_PATH, SERVICE_INTERFACE, "ReadAlias", &("default",))
            .await?;
        let collection: OwnedObjectPath = reply.body().deserialize().map_err(unreadable)?;
        if collection.as_str() != NO_OBJECT {
            return Ok(collection);
        }
        let login = OwnedObjectPath::try_from(LOGIN_COLLECTION).map_err(unreadable)?;
        // Reading anything from it shows whether it is there.
        match self.is_locked(&login).await {
            Ok(_) => Ok(login),
            Err(_) => Err(SecretError(
                "the desktop keyring has no collection to keep secrets in".into(),
            )),
        }
    }

    /// Whether a collection needs unlocking before it can be used.
    async fn is_locked(&self, collection: &OwnedObjectPath) -> Result<bool, SecretError> {
        let reply = self
            .call(
                collection.as_str(),
                PROPERTIES_INTERFACE,
                "Get",
                &(COLLECTION_INTERFACE, "Locked"),
            )
            .await?;
        let locked: OwnedVariant = reply.body().deserialize().map_err(unreadable)?;
        locked.downcast_ref::<bool>().map_err(unreadable)
    }

    /// The items kept under `key`: those that can be read now, and those
    /// that need unlocking first.
    async fn find(
        &self,
        key: &str,
    ) -> Result<(Vec<OwnedObjectPath>, Vec<OwnedObjectPath>), SecretError> {
        let reply = self
            .call(
                SERVICE_PATH,
                SERVICE_INTERFACE,
                "SearchItems",
                &(attributes(key),),
            )
            .await?;
        reply.body().deserialize().map_err(unreadable)
    }

    /// Asks the keyring to unlock items or collections, showing its
    /// password prompt if it wants one.
    async fn unlock(&self, objects: &[OwnedObjectPath]) -> Result<(), SecretError> {
        let reply = self
            .call(SERVICE_PATH, SERVICE_INTERFACE, "Unlock", &(objects,))
            .await?;
        let (_unlocked, prompt): (Vec<OwnedObjectPath>, OwnedObjectPath) =
            reply.body().deserialize().map_err(unreadable)?;
        if self.prompt(&prompt).await? {
            Ok(())
        } else {
            Err(SecretError("the desktop keyring was not unlocked".into()))
        }
    }

    /// Shows a prompt the keyring handed back and waits for the user.
    ///
    /// `true` when the user went through with it, or when there was nothing
    /// to show; `false` when they dismissed it.
    async fn prompt(&self, prompt: &OwnedObjectPath) -> Result<bool, SecretError> {
        if prompt.as_str() == NO_OBJECT {
            return Ok(true);
        }
        let proxy = Proxy::new(&self.connection, SERVICE, prompt, PROMPT_INTERFACE)
            .await
            .map_err(|error| refused(&error))?;
        // Listening starts before the prompt is shown, so an answer that
        // comes at once is not missed.
        let mut completed = proxy
            .receive_signal("Completed")
            .await
            .map_err(|error| refused(&error))?;
        // The argument is the window the prompt belongs to; azmusic's
        // integrations do not know the window, so it is left empty.
        self.call(prompt.as_str(), PROMPT_INTERFACE, "Prompt", &("",))
            .await?;
        match tokio::time::timeout(ANSWER_TIMEOUT, next_signal(&mut completed)).await {
            Ok(Some(signal)) => {
                let (dismissed, _result): (bool, OwnedVariant) =
                    signal.body().deserialize().map_err(unreadable)?;
                Ok(!dismissed)
            }
            Ok(None) => Err(SecretError(
                "the desktop keyring went away while it was asking".into(),
            )),
            Err(_) => {
                // Take the prompt off the screen; nobody is waiting for it
                // any more. It does not matter if that fails.
                let _ = self
                    .call(prompt.as_str(), PROMPT_INTERFACE, "Dismiss", &())
                    .await;
                Err(SecretError(format!(
                    "the desktop keyring's prompt was not answered within {} seconds",
                    ANSWER_TIMEOUT.as_secs()
                )))
            }
        }
    }

    /// Opens the session a secret is passed in. Close it afterwards with
    /// [`Self::close_session`], or the keyring keeps it until azmusic exits.
    async fn open_session(&self) -> Result<OwnedObjectPath, SecretError> {
        let reply = self
            .call(
                SERVICE_PATH,
                SERVICE_INTERFACE,
                "OpenSession",
                &("plain", Variant::from("")),
            )
            .await?;
        let (_output, session): (OwnedVariant, OwnedObjectPath) =
            reply.body().deserialize().map_err(unreadable)?;
        Ok(session)
    }

    /// Closes a session. Nothing depends on it working.
    async fn close_session(&self, session: &OwnedObjectPath) {
        let _ = self
            .call(session.as_str(), SESSION_INTERFACE, "Close", &())
            .await;
    }

    /// Reads the secret an unlocked item holds.
    async fn secret_of(
        &self,
        item: &OwnedObjectPath,
        session: &OwnedObjectPath,
    ) -> Result<String, SecretError> {
        let reply = self
            .call(item.as_str(), ITEM_INTERFACE, "GetSecret", &(session,))
            .await?;
        // The session it came through, the parameters of the encryption
        // (none), the secret, and what kind of thing the secret is.
        let (_session, _parameters, value, _content_type): (
            OwnedObjectPath,
            Vec<u8>,
            Vec<u8>,
            String,
        ) = reply.body().deserialize().map_err(unreadable)?;
        // The error must not carry the bytes, so it is not built from the
        // conversion's own.
        String::from_utf8(value)
            .map_err(|_| SecretError("what the desktop keyring holds is not text".into()))
    }

    /// Writes an item for `key` into an unlocked collection, replacing the
    /// one already there.
    async fn create_item(
        &self,
        collection: &OwnedObjectPath,
        session: &OwnedObjectPath,
        key: &str,
        secret: &str,
    ) -> Result<(), SecretError> {
        let label = format!("azmusic: {key}");
        let mut properties: HashMap<&str, Variant<'_>> = HashMap::new();
        properties.insert(
            "org.freedesktop.Secret.Item.Label",
            Variant::from(label.as_str()),
        );
        properties.insert(
            "org.freedesktop.Secret.Item.Attributes",
            Variant::from(attributes(key)),
        );
        let no_parameters: &[u8] = &[];
        let secret = (session, no_parameters, secret.as_bytes(), "text/plain");
        // The last argument asks for an item with the same attributes to be
        // replaced, so a key never has two.
        let reply = self
            .call(
                collection.as_str(),
                COLLECTION_INTERFACE,
                "CreateItem",
                &(properties, secret, true),
            )
            .await?;
        let (_item, prompt): (OwnedObjectPath, OwnedObjectPath) =
            reply.body().deserialize().map_err(unreadable)?;
        if self.prompt(&prompt).await? {
            Ok(())
        } else {
            Err(SecretError(
                "the desktop keyring was not allowed to keep the secret".into(),
            ))
        }
    }
}

#[async_trait]
impl SecretStore for Keyring {
    fn place(&self) -> String {
        "the desktop keyring".into()
    }

    async fn load(&self, key: &str) -> Result<Option<String>, SecretError> {
        let (mut readable, locked) = self.find(key).await?;
        if readable.is_empty() {
            if locked.is_empty() {
                return Ok(None);
            }
            self.unlock(&locked).await?;
            readable = locked;
        }
        // Saving replaces, so there is one item unless another program
        // made more; the first is as good as any.
        let Some(item) = readable.first() else {
            return Ok(None);
        };
        let session = self.open_session().await?;
        let secret = self.secret_of(item, &session).await;
        self.close_session(&session).await;
        secret.map(Some)
    }

    async fn save(&self, key: &str, secret: &str) -> Result<(), SecretError> {
        let collection = self.collection().await?;
        if self.is_locked(&collection).await? {
            self.unlock(std::slice::from_ref(&collection)).await?;
        }
        let session = self.open_session().await?;
        let saved = self.create_item(&collection, &session, key, secret).await;
        self.close_session(&session).await;
        if saved.is_ok() {
            tracing::debug!(key, "kept a secret in the desktop keyring");
        }
        saved
    }

    async fn clear(&self, key: &str) -> Result<(), SecretError> {
        let (mut items, locked) = self.find(key).await?;
        if !locked.is_empty() {
            self.unlock(&locked).await?;
            items.extend(locked);
        }
        for item in &items {
            let reply = self
                .call(item.as_str(), ITEM_INTERFACE, "Delete", &())
                .await?;
            let prompt: OwnedObjectPath = reply.body().deserialize().map_err(unreadable)?;
            if !self.prompt(&prompt).await? {
                return Err(SecretError(
                    "the desktop keyring was not allowed to forget the secret".into(),
                ));
            }
        }
        if !items.is_empty() {
            tracing::debug!(key, "removed a secret from the desktop keyring");
        }
        Ok(())
    }
}

/// What marks an item as azmusic's secret for `key`.
fn attributes(key: &str) -> HashMap<&'static str, &str> {
    HashMap::from([("application", "azmusic"), ("key", key)])
}

/// The keyring, or the bus, turned a request down. The text comes from
/// them and describes the request, never the secret.
fn refused(error: &zbus::Error) -> SecretError {
    SecretError(format!("the desktop keyring could not be used: {error}"))
}

/// The keyring answered with something other than what the Secret Service
/// specification says. Nothing of the answer goes in the error.
fn unreadable<E>(_error: E) -> SecretError {
    SecretError("the desktop keyring gave an answer that could not be understood".into())
}

/// Waits for the next signal on a stream. `None` when the stream has ended.
///
/// zbus hands signals out as a `Stream` and leaves the waiting to a
/// futures crate. This is the one place that waits for one, so the trait
/// is used as zbus re-exports it instead of adding a dependency for it.
async fn next_signal(stream: &mut SignalStream<'_>) -> Option<Message> {
    use zbus::export::futures_core::Stream;
    std::future::poll_fn(|context| Pin::new(&mut *stream).poll_next(context)).await
}

/// Secrets in files only the user can read: the fallback for a desktop
/// with no keyring.
///
/// One file per key, in a directory nobody else can open. The secret is
/// not encrypted: anything running as the user can read it, which is also
/// true of an unlocked keyring, but a keyring is locked when the user is
/// not logged in and these files are not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivateFile {
    dir: PathBuf,
}

/// Sets temporary files written at the same moment apart.
static WRITES: AtomicU64 = AtomicU64::new(0);

impl PrivateFile {
    /// Secrets kept in `dir`, which is made when first written to.
    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// `azmusic/secrets` in the user's state directory: under
    /// `$XDG_STATE_HOME` when that is set to an absolute path, as the XDG
    /// specification asks, and otherwise under `~/.local/state`. `None`
    /// when neither can be worked out.
    pub fn in_user_state() -> Option<Self> {
        Self::in_state_dir(
            std::env::var_os("XDG_STATE_HOME").map(PathBuf::from),
            std::env::var_os("HOME").map(PathBuf::from),
        )
    }

    fn in_state_dir(xdg_state_home: Option<PathBuf>, home: Option<PathBuf>) -> Option<Self> {
        let base = xdg_state_home.filter(|dir| dir.is_absolute()).or_else(|| {
            home.filter(|dir| dir.is_absolute())
                .map(|dir| dir.join(".local").join("state"))
        })?;
        Some(Self::at(base.join("azmusic").join("secrets")))
    }

    /// The directory the files are in.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The file for `key`. A key becomes a file name, so only keys that
    /// are plainly safe as one are accepted: nothing with a slash or a dot
    /// can name a file outside the directory.
    fn file_for(&self, key: &str) -> Result<PathBuf, SecretError> {
        let plain = (1..=64).contains(&key.len())
            && key
                .bytes()
                .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'));
        if plain {
            Ok(self.dir.join(key))
        } else {
            Err(SecretError(format!(
                "{key:?} cannot name a secret: a name is 1 to 64 of a-z, 0-9, _ and -"
            )))
        }
    }

    /// Makes the directory, closed to everyone but the user.
    fn make_dir(&self) -> io::Result<()> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.dir)?;
        // One that was already there may have been made more open.
        let permissions = fs::metadata(&self.dir)?.permissions();
        if permissions.mode() & 0o777 != 0o700 {
            fs::set_permissions(&self.dir, fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
    }

    /// Writes `secret` to `file` so that a reader sees the old secret or
    /// the new one, never half of either: it goes to a temporary file
    /// beside it, which then takes its name.
    fn write(&self, file: &Path, key: &str, secret: &str) -> io::Result<()> {
        self.make_dir()?;
        // A leading dot keeps it from being a key's file: no key has one.
        let temporary = self.dir.join(format!(
            ".{key}.{}.{}.tmp",
            std::process::id(),
            WRITES.fetch_add(1, Ordering::Relaxed)
        ));
        // Left behind only by an azmusic that died mid-write.
        match fs::remove_file(&temporary) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        let written = (|| {
            // Private from the moment it exists, not made so afterwards.
            let mut out = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&temporary)?;
            out.write_all(secret.as_bytes())?;
            out.sync_all()?;
            fs::rename(&temporary, file)
        })();
        if written.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        written
    }

    fn failed(&self, doing: &str, error: &io::Error) -> SecretError {
        SecretError(format!(
            "the secret could not be {doing} {}: {error}",
            self.dir.display()
        ))
    }
}

#[async_trait]
impl SecretStore for PrivateFile {
    fn place(&self) -> String {
        format!("a private file in {}", self.dir.display())
    }

    async fn load(&self, key: &str) -> Result<Option<String>, SecretError> {
        let file = self.file_for(key)?;
        match fs::read(&file) {
            // As with the keyring, the error must not carry the bytes.
            Ok(bytes) => String::from_utf8(bytes)
                .map(Some)
                .map_err(|_| SecretError(format!("what {} holds is not text", file.display()))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(self.failed("read from", &error)),
        }
    }

    async fn save(&self, key: &str, secret: &str) -> Result<(), SecretError> {
        let file = self.file_for(key)?;
        self.write(&file, key, secret)
            .map_err(|error| self.failed("written to", &error))
    }

    async fn clear(&self, key: &str) -> Result<(), SecretError> {
        let file = self.file_for(key)?;
        match fs::remove_file(&file) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                Err(self.failed("removed from", &error))
            }
            _ => Ok(()),
        }
    }
}

/// The environment variable that says where secrets are kept: `keyring`
/// (the default: the desktop keyring, with the private file behind it),
/// `file` (the private file only) or `memory` (nowhere that outlives the
/// run, which is what a test wants).
pub const SECRETS_ENV: &str = "AZMUSIC_SECRETS";

/// Several places for secrets, in order of preference.
///
/// A secret is saved to the first that takes it and removed from those
/// after it. So one found further down was saved later than any before it,
/// on a run where the keyring was not there or refused, and they are
/// looked in from the last to the first. It moves to the keyring the next
/// time it is saved.
///
/// An empty secret is none. One in the last place says that the secret was
/// forgotten while a place before it could not be told: whatever that one
/// still holds counts no more.
struct InOrder {
    stores: Vec<Arc<dyn SecretStore>>,
    /// Whether there may be a place before them all that is out of reach
    /// for this whole run, and so is told nothing.
    unasked: bool,
}

#[async_trait]
impl SecretStore for InOrder {
    fn place(&self) -> String {
        match self.stores.first() {
            Some(first) => first.place(),
            None => "nowhere".to_owned(),
        }
    }

    async fn load(&self, key: &str) -> Result<Option<String>, SecretError> {
        let mut answered = false;
        let mut failure = None;
        for store in self.stores.iter().rev() {
            match store.load(key).await {
                Ok(Some(secret)) if secret.is_empty() => return Ok(None),
                Ok(Some(secret)) => return Ok(Some(secret)),
                Ok(None) => answered = true,
                Err(error) => {
                    tracing::warn!(key, %error, "a place for secrets could not be looked in");
                    failure = Some(error);
                }
            }
        }
        match failure {
            // Nothing was found, and nowhere could even be asked.
            Some(error) if !answered => Err(error),
            _ => Ok(None),
        }
    }

    async fn save(&self, key: &str, secret: &str) -> Result<(), SecretError> {
        let mut failure = None;
        for (at, store) in self.stores.iter().enumerate() {
            match store.save(key, secret).await {
                Ok(()) => {
                    // An older copy somewhere less preferred would be
                    // found in place of this one.
                    for other in self.stores.iter().skip(at + 1) {
                        if let Err(error) = other.clear(key).await {
                            tracing::warn!(key, %error, "an older copy of a secret could not be removed");
                        }
                    }
                    return Ok(());
                }
                Err(error) => {
                    tracing::warn!(key, %error, "a secret could not be kept in {}", store.place());
                    failure = Some(error);
                }
            }
        }
        Err(failure.unwrap_or_else(|| SecretError("there is nowhere to keep a secret".into())))
    }

    /// Forgets a secret everywhere. Where a place refuses, that is an
    /// error, though what it holds is not found again.
    async fn clear(&self, key: &str) -> Result<(), SecretError> {
        let Some((last, before)) = self.stores.split_last() else {
            return Ok(());
        };
        let mut behind = self.unasked;
        // Noted before the others are asked: a keyring may take minutes
        // over it, and azmusic be closed meanwhile.
        let noted = if behind || !before.is_empty() {
            last.save(key, "").await
        } else {
            Ok(())
        };
        let mut failure = None;
        for store in before {
            if let Err(error) = store.clear(key).await {
                behind = true;
                failure = Some(error);
            }
        }
        if behind && let Err(error) = &noted {
            tracing::warn!(key, %error, "a forgotten secret may be found again");
        }
        if !behind || noted.is_err() {
            let removed = last.clear(key).await;
            // A note that stays there does no harm.
            if noted.is_err() || before.is_empty() {
                failure = failure.or(removed.err());
            }
        }
        match failure {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

/// The places this desktop has for secrets: the keyring if there is one,
/// then a private file, and memory when there is no home directory to put
/// a file in. [`SECRETS_ENV`] narrows the choice.
pub async fn default_store() -> Arc<dyn SecretStore> {
    let wanted = std::env::var(SECRETS_ENV).unwrap_or_default();
    if wanted == "memory" {
        tracing::info!("secrets are kept until azmusic closes, as {SECRETS_ENV} asks");
        return Arc::new(MemorySecrets::new());
    }
    let mut stores: Vec<Arc<dyn SecretStore>> = Vec::new();
    let mut unasked = true;
    if wanted != "file" {
        match Keyring::connect().await {
            Ok(keyring) => {
                tracing::info!("secrets are kept in the desktop keyring");
                stores.push(Arc::new(keyring));
                unasked = false;
            }
            Err(reason) => tracing::info!(%reason, "no desktop keyring"),
        }
    }
    match PrivateFile::in_user_state() {
        Some(file) => {
            if stores.is_empty() {
                tracing::info!("secrets are kept in {}", file.place());
            }
            stores.push(Arc::new(file));
        }
        None if stores.is_empty() => {
            tracing::info!("no home directory, so secrets are kept until azmusic closes");
            stores.push(Arc::new(MemorySecrets::new()));
        }
        None => {}
    }
    Arc::new(InOrder { stores, unasked })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A directory of the test's own, removed when the test ends.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "azmusic-secrets-{name}-{}-{}",
                std::process::id(),
                WRITES.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&dir);
            Self(dir)
        }

        /// Where the store goes: not made yet, and two levels down, so the
        /// store has to make it.
        fn store(&self) -> PrivateFile {
            PrivateFile::at(self.0.join("state").join("secrets"))
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[tokio::test]
    async fn a_private_file_keeps_replaces_and_forgets() {
        let scratch = Scratch::new("round-trip");
        let store = scratch.store();
        assert_eq!(store.load("ytmusic").await, Ok(None));
        store.save("ytmusic", "one").await.unwrap();
        assert_eq!(store.load("ytmusic").await, Ok(Some("one".into())));
        store
            .save("ytmusic", "two\nlines, and ünïcödé")
            .await
            .unwrap();
        assert_eq!(
            store.load("ytmusic").await,
            Ok(Some("two\nlines, and ünïcödé".into()))
        );
        // Another key is another secret.
        assert_eq!(store.load("other").await, Ok(None));
        store.clear("ytmusic").await.unwrap();
        store.clear("ytmusic").await.unwrap();
        assert_eq!(store.load("ytmusic").await, Ok(None));
    }

    #[tokio::test]
    async fn clearing_before_anything_was_saved_is_fine() {
        let scratch = Scratch::new("clear-first");
        let store = scratch.store();
        store.clear("ytmusic").await.unwrap();
        // Nothing was written, so nothing was made.
        assert!(!scratch.0.exists());
    }

    #[tokio::test]
    async fn only_the_user_can_read_a_private_file() {
        let scratch = Scratch::new("modes");
        let store = scratch.store();
        store.save("ytmusic", "one").await.unwrap();
        assert_eq!(mode(store.dir()), 0o700);
        assert_eq!(mode(&store.dir().join("ytmusic")), 0o600);

        // Replacing keeps it so, and leaves no temporary file behind.
        store.save("ytmusic", "two").await.unwrap();
        assert_eq!(mode(&store.dir().join("ytmusic")), 0o600);
        let names: Vec<_> = fs::read_dir(store.dir())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, ["ytmusic"]);
    }

    #[tokio::test]
    async fn a_directory_left_open_is_closed_again() {
        let scratch = Scratch::new("open-dir");
        let store = scratch.store();
        fs::create_dir_all(store.dir()).unwrap();
        fs::set_permissions(store.dir(), fs::Permissions::from_mode(0o755)).unwrap();
        store.save("ytmusic", "one").await.unwrap();
        assert_eq!(mode(store.dir()), 0o700);
    }

    #[tokio::test]
    async fn a_key_that_is_not_a_plain_name_is_refused() {
        let scratch = Scratch::new("bad-key");
        let store = scratch.store();
        let too_long = "a".repeat(65);
        for key in [
            "",
            ".",
            "..",
            "../escape",
            "/etc/passwd",
            "a/b",
            "a.b",
            "YtMusic",
            "yt music",
            "ünï",
            "a\0b",
            too_long.as_str(),
        ] {
            assert!(store.save(key, "hunter2").await.is_err(), "saved {key:?}");
            assert!(store.load(key).await.is_err(), "loaded {key:?}");
            assert!(store.clear(key).await.is_err(), "cleared {key:?}");
        }
        // Refused before anything touched the disk.
        assert!(!scratch.0.exists());
        // The longest and oddest names that are allowed.
        store.save(&"a".repeat(64), "one").await.unwrap();
        store.save("a_b-9", "one").await.unwrap();
    }

    #[tokio::test]
    async fn errors_and_debug_do_not_carry_the_secret() {
        let scratch = Scratch::new("no-leak");
        let store = scratch.store();
        let refused = store.save("../escape", "hunter2").await.unwrap_err();
        assert!(!refused.to_string().contains("hunter2"));

        // A file where the directory should be makes the write fail.
        fs::create_dir_all(store.dir().parent().unwrap()).unwrap();
        fs::write(store.dir(), "in the way").unwrap();
        let failed = store.save("ytmusic", "hunter2").await.unwrap_err();
        assert!(!failed.to_string().contains("hunter2"));
        fs::remove_file(store.dir()).unwrap();

        // Bytes that are not text are not quoted back.
        fs::create_dir_all(store.dir()).unwrap();
        fs::write(store.dir().join("ytmusic"), b"hunter2\xff").unwrap();
        let not_text = store.load("ytmusic").await.unwrap_err();
        assert!(!not_text.to_string().contains("hunter2"));

        store.save("ytmusic", "hunter2").await.unwrap();
        assert!(!format!("{store:?}").contains("hunter2"));
    }

    #[test]
    fn the_state_directory_follows_the_xdg_specification() {
        let home = Some(PathBuf::from("/home/x"));
        assert_eq!(
            PrivateFile::in_state_dir(Some("/state".into()), home.clone()),
            Some(PrivateFile::at("/state/azmusic/secrets"))
        );
        assert_eq!(
            PrivateFile::in_state_dir(None, home.clone()),
            Some(PrivateFile::at("/home/x/.local/state/azmusic/secrets"))
        );
        // A relative XDG_STATE_HOME is to be ignored, says the specification.
        assert_eq!(
            PrivateFile::in_state_dir(Some("state".into()), home),
            Some(PrivateFile::at("/home/x/.local/state/azmusic/secrets"))
        );
        assert_eq!(PrivateFile::in_state_dir(None, None), None);
        assert_eq!(
            PrivateFile::at("/home/x/.local/state/azmusic/secrets").place(),
            "a private file in /home/x/.local/state/azmusic/secrets"
        );
    }

    /// The tests below talk to whatever keyring is on the session bus, so
    /// they only run when told they are on a bus of their own. Build the
    /// tests (`cargo test -p azmusic-integrations --no-run` says where the
    /// program is) and run that program with nothing of the real session
    /// in its environment:
    ///
    /// ```sh
    /// S=$(mktemp -d) && mkdir -m 700 $S/run
    /// env -i PATH="$PATH" HOME=$S XDG_DATA_HOME=$S/data XDG_STATE_HOME=$S/state \
    ///     XDG_RUNTIME_DIR=$S/run dbus-run-session -- sh -c '
    ///         printf test | gnome-keyring-daemon --unlock --foreground \
    ///             --components=secrets --control-directory=$XDG_RUNTIME_DIR/keyring &
    ///         sleep 1
    ///         AZMUSIC_TEST_KEYRING=present "$0" secrets --ignored
    ///         kill $!' target/debug/.../azmusic_integrations-...
    /// ```
    ///
    /// The scratch `HOME` and `XDG_RUNTIME_DIR` keep the real keyring out
    /// of it: a keyring daemon keeps its secrets under the first and looks
    /// for one already running under the second. `env -i` also takes the
    /// display away, so no password prompt can reach the screen. Leave out
    /// the three lines that start and stop the daemon and say
    /// `AZMUSIC_TEST_KEYRING=absent` to try a desktop with no usable
    /// keyring.
    ///
    /// Never run them on the real session bus: they would write to the
    /// developer's own keyring, and could make it ask for its password.
    fn keyring_expected(what: &str) -> bool {
        let told = std::env::var("AZMUSIC_TEST_KEYRING").unwrap_or_default();
        if told != what {
            eprintln!("skipped: AZMUSIC_TEST_KEYRING is not {what:?}");
        }
        told == what
    }

    #[tokio::test]
    #[ignore = "needs a private session bus with a keyring; see keyring_expected"]
    async fn the_keyring_keeps_replaces_and_forgets() {
        if !keyring_expected("present") {
            return;
        }
        let keyring = Keyring::connect().await.unwrap();
        assert_eq!(keyring.place(), "the desktop keyring");
        assert!(!format!("{keyring:?}").contains("hunter2"));

        keyring.clear("azmusic-test").await.unwrap();
        assert_eq!(keyring.load("azmusic-test").await, Ok(None));
        keyring.save("azmusic-test", "hunter2").await.unwrap();
        assert_eq!(
            keyring.load("azmusic-test").await,
            Ok(Some("hunter2".into()))
        );
        keyring
            .save("azmusic-test", "two\nlines, and ünïcödé")
            .await
            .unwrap();
        assert_eq!(
            keyring.load("azmusic-test").await,
            Ok(Some("two\nlines, and ünïcödé".into()))
        );
        // Replaced, not added to.
        let (readable, locked) = keyring.find("azmusic-test").await.unwrap();
        assert_eq!((readable.len(), locked.len()), (1, 0));
        // Another key is another secret.
        assert_eq!(keyring.load("azmusic-other").await, Ok(None));

        keyring.clear("azmusic-test").await.unwrap();
        keyring.clear("azmusic-test").await.unwrap();
        assert_eq!(keyring.load("azmusic-test").await, Ok(None));

        // With a keyring there, it is the one chosen.
        assert_eq!(default_store().await.place(), "the desktop keyring");
    }

    #[tokio::test]
    #[ignore = "needs a private session bus with no keyring; see keyring_expected"]
    async fn no_keyring_is_found_out_quickly() {
        if !keyring_expected("absent") {
            return;
        }
        let started = std::time::Instant::now();
        let error = Keyring::connect().await.unwrap_err();
        assert!(started.elapsed() <= CONNECT_TIMEOUT + Duration::from_secs(1));
        eprintln!("without a keyring: {error}");

        // The fallback is the private file, under whatever XDG_STATE_HOME
        // the run was given.
        let store = default_store().await;
        assert!(
            store.place().starts_with("a private file in "),
            "{}",
            store.place()
        );
    }
    /// A place that cannot be reached.
    struct Broken;

    #[async_trait]
    impl SecretStore for Broken {
        fn place(&self) -> String {
            "a broken place".into()
        }

        async fn load(&self, _key: &str) -> Result<Option<String>, SecretError> {
            Err(SecretError("out of reach".into()))
        }

        async fn save(&self, _key: &str, _secret: &str) -> Result<(), SecretError> {
            Err(SecretError("out of reach".into()))
        }

        async fn clear(&self, _key: &str) -> Result<(), SecretError> {
            Err(SecretError("out of reach".into()))
        }
    }

    /// Places that can all be asked.
    fn in_order(stores: Vec<Arc<dyn SecretStore>>) -> InOrder {
        InOrder {
            stores,
            unasked: false,
        }
    }

    #[tokio::test]
    async fn a_secret_is_found_wherever_an_earlier_run_put_it() {
        let first = Arc::new(MemorySecrets::new());
        let second = Arc::new(MemorySecrets::new());
        second.save("k", "old").await.expect("saved");
        let both = in_order(vec![first.clone(), second.clone()]);
        assert_eq!(both.load("k").await.expect("read"), Some("old".into()));

        // Saved again, it moves to the preferred place and the old copy
        // goes.
        both.save("k", "new").await.expect("saved");
        assert_eq!(first.load("k").await.expect("read"), Some("new".into()));
        assert_eq!(second.load("k").await.expect("read"), None);

        both.clear("k").await.expect("cleared");
        assert_eq!(both.load("k").await.expect("read"), None);
    }

    #[tokio::test]
    async fn a_place_out_of_reach_is_passed_over() {
        let file = Arc::new(MemorySecrets::new());
        let both = in_order(vec![Arc::new(Broken), file.clone()]);
        assert_eq!(both.load("k").await.expect("read"), None);
        both.save("k", "s").await.expect("saved");
        assert_eq!(file.load("k").await.expect("read"), Some("s".into()));
        assert_eq!(both.load("k").await.expect("read"), Some("s".into()));
        assert_eq!(both.place(), "a broken place");

        // With nowhere to ask at all, that is an error, not "nothing".
        let none = in_order(vec![Arc::new(Broken)]);
        assert!(none.load("k").await.is_err());
        assert!(none.save("k", "s").await.is_err());
        assert!(in_order(Vec::new()).save("k", "s").await.is_err());
    }

    /// A keyring that can be put out of reach and brought back.
    #[derive(Default)]
    struct Fickle {
        inner: MemorySecrets,
        away: std::sync::atomic::AtomicBool,
        /// How often it was asked for anything.
        asked: AtomicU64,
    }

    impl Fickle {
        fn away(&self, away: bool) {
            self.away.store(away, Ordering::Relaxed);
        }

        fn there(&self) -> Result<&MemorySecrets, SecretError> {
            self.asked.fetch_add(1, Ordering::Relaxed);
            if self.away.load(Ordering::Relaxed) {
                Err(SecretError("the desktop keyring was not unlocked".into()))
            } else {
                Ok(&self.inner)
            }
        }
    }

    #[async_trait]
    impl SecretStore for Fickle {
        fn place(&self) -> String {
            "a keyring".into()
        }

        async fn load(&self, key: &str) -> Result<Option<String>, SecretError> {
            self.there()?.load(key).await
        }

        async fn save(&self, key: &str, secret: &str) -> Result<(), SecretError> {
            self.there()?.save(key, secret).await
        }

        async fn clear(&self, key: &str) -> Result<(), SecretError> {
            self.there()?.clear(key).await
        }
    }

    #[tokio::test]
    async fn the_sign_in_made_last_is_the_one_found() {
        let scratch = Scratch::new("made-last");
        let (keyring, file) = (Arc::new(Fickle::default()), Arc::new(scratch.store()));
        let both = in_order(vec![keyring.clone(), file.clone()]);
        both.save("k", "old").await.expect("saved");
        // Its prompt is dismissed, and the user signs in again.
        keyring.away(true);
        both.save("k", "new").await.expect("saved to the file");
        keyring.away(false);
        let asked = keyring.asked.load(Ordering::Relaxed);
        assert_eq!(both.load("k").await, Ok(Some("new".into())));
        assert_eq!(
            keyring.asked.load(Ordering::Relaxed),
            asked,
            "a keyring that is not needed is not asked, and prompts for nothing"
        );
        // Kept again with the keyring there, it is in one place only.
        both.save("k", "newer").await.expect("saved");
        assert_eq!(file.load("k").await, Ok(None));
        assert_eq!(both.load("k").await, Ok(Some("newer".into())));
        both.clear("k").await.expect("cleared");
        assert_eq!(both.load("k").await, Ok(None));
        assert_eq!(file.load("k").await, Ok(None), "with nothing to note");
    }

    #[tokio::test]
    async fn signed_out_with_the_keyring_out_of_reach_stays_signed_out() {
        let scratch = Scratch::new("signed-out");
        let (keyring, file) = (Arc::new(Fickle::default()), Arc::new(scratch.store()));
        let both = in_order(vec![keyring.clone(), file.clone()]);
        both.save("k", "old").await.expect("saved");
        // A run in which it did not answer at all has only the file.
        let without = InOrder {
            stores: vec![file.clone()],
            unasked: true,
        };
        without.clear("k").await.expect("cleared");
        assert_eq!(without.load("k").await, Ok(None));
        assert_eq!(both.load("k").await, Ok(None), "the keyring did not answer");
        // One in which it refuses says so.
        both.save("k", "old").await.expect("saved");
        keyring.away(true);
        assert!(both.clear("k").await.is_err());
        keyring.away(false);
        assert_eq!(both.load("k").await, Ok(None), "the keyring refused");
        // Signing in again is as ever, and so is signing out.
        both.save("k", "new").await.expect("saved");
        assert_eq!(both.load("k").await, Ok(Some("new".into())));
        assert_eq!(file.load("k").await, Ok(None));
        both.clear("k").await.expect("cleared");
        assert_eq!(keyring.load("k").await, Ok(None));
    }

    /// A keyring whose prompt is left standing.
    struct Waiting;

    #[async_trait]
    impl SecretStore for Waiting {
        fn place(&self) -> String {
            "a keyring that waits".into()
        }

        async fn load(&self, _key: &str) -> Result<Option<String>, SecretError> {
            Ok(Some("old".into()))
        }

        async fn save(&self, _key: &str, _secret: &str) -> Result<(), SecretError> {
            std::future::pending().await
        }

        async fn clear(&self, _key: &str) -> Result<(), SecretError> {
            std::future::pending().await
        }
    }

    #[tokio::test]
    async fn a_sign_out_given_up_while_the_keyring_waits_counts() {
        let scratch = Scratch::new("given-up");
        let both = in_order(vec![Arc::new(Waiting), Arc::new(scratch.store())]);
        tokio::select! {
            biased;
            _ = both.clear("k") => panic!("the keyring never answers"),
            () = std::future::ready(()) => {}
        }
        assert_eq!(both.load("k").await, Ok(None));
    }

    #[tokio::test]
    async fn a_keyring_that_refuses_is_asked_once_and_never_to_keep_a_note() {
        // With no home directory it is the only place there is.
        let keyring = Arc::new(Fickle::default());
        let only = in_order(vec![keyring.clone()]);
        only.save("k", "s").await.expect("saved");
        keyring.away(true);
        let asked = keyring.asked.load(Ordering::Relaxed);
        assert!(only.clear("k").await.is_err());
        assert_eq!(keyring.asked.load(Ordering::Relaxed), asked + 1);
        keyring.away(false);
        assert_eq!(only.load("k").await, Ok(Some("s".into())));
    }

    #[tokio::test]
    async fn what_can_be_removed_is_removed_where_nothing_can_be_written() {
        /// A full disk: what is there can go, and nothing can come.
        struct Full(MemorySecrets);

        #[async_trait]
        impl SecretStore for Full {
            fn place(&self) -> String {
                "a full disk".into()
            }

            async fn load(&self, key: &str) -> Result<Option<String>, SecretError> {
                self.0.load(key).await
            }

            async fn save(&self, _key: &str, _secret: &str) -> Result<(), SecretError> {
                Err(SecretError("no space left".into()))
            }

            async fn clear(&self, key: &str) -> Result<(), SecretError> {
                self.0.clear(key).await
            }
        }

        let disk = MemorySecrets::new();
        disk.save("k", "s").await.expect("saved");
        let keyring = Arc::new(Fickle::default());
        let both = in_order(vec![keyring.clone(), Arc::new(Full(disk))]);
        both.clear("k").await.expect("cleared");
        assert_eq!(both.load("k").await, Ok(None));
        // On a desktop with no keyring it is the only place there is.
        let disk = MemorySecrets::new();
        disk.save("k", "s").await.expect("saved");
        let alone = InOrder {
            stores: vec![Arc::new(Full(disk))],
            unasked: true,
        };
        alone.clear("k").await.expect("cleared");
        assert_eq!(alone.load("k").await, Ok(None));
    }
}
