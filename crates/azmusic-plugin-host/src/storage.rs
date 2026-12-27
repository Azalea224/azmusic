// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! A plugin's own key-value store: one small JSON file under the state
//! directory, read when the plugin starts and written whenever it changes.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// The most a plugin may keep, counted as the bytes of its keys and values.
pub(crate) const MAX_TOTAL_BYTES: usize = 256 * 1024;
/// The longest key.
pub(crate) const MAX_KEY_BYTES: usize = 256;

/// Why something was not stored.
#[derive(Debug, thiserror::Error)]
pub(crate) enum StorageError {
    #[error("the key is empty or longer than {MAX_KEY_BYTES} bytes")]
    BadKey,
    #[error("the plugin's storage is full ({MAX_TOTAL_BYTES} bytes)")]
    Full,
    #[error("the storage file could not be written: {0}")]
    Write(#[from] std::io::Error),
}

/// The storage of one plugin, shared by all its runs there are: one that
/// was told to stop and is slow about it may still be there when the next
/// begins. Both change the same values, so that what the one stores leaves
/// alone every key it did not touch itself. A key that both store has what
/// was stored last, and that may be the older run's, from its `stop`. Empty
/// until the first of them has read the file.
pub(crate) type Shared = OnceLock<Mutex<Storage>>;

#[derive(Debug)]
pub(crate) struct Storage {
    file: PathBuf,
    values: BTreeMap<String, String>,
    bytes: usize,
    /// Whether the last write failed, so that the file is behind.
    unwritten: bool,
}

impl Storage {
    /// Opens the store kept in `folder`, which need not exist yet. A file
    /// that cannot be read starts the plugin with nothing kept rather than
    /// not at all.
    pub(crate) fn open(folder: &Path) -> Self {
        let file = folder.join("storage.json");
        let values: BTreeMap<String, String> = match std::fs::read(&file) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
                tracing::warn!(file = %file.display(), %error, "a plugin's storage could not be read; starting it empty");
                BTreeMap::new()
            }),
            Err(_) => BTreeMap::new(),
        };
        let bytes = values.iter().map(|(k, v)| k.len() + v.len()).sum();
        Self {
            file,
            values,
            bytes,
            unwritten: false,
        }
    }

    pub(crate) fn get(&self, key: &str) -> Option<String> {
        self.values.get(key).cloned()
    }

    pub(crate) fn set(&mut self, key: &str, value: &str) -> Result<(), StorageError> {
        if key.is_empty() || key.len() > MAX_KEY_BYTES {
            return Err(StorageError::BadKey);
        }
        let old = self.values.get(key);
        if old.is_some_and(|old| old == value) && !self.unwritten {
            return Ok(());
        }
        let without = self.bytes - old.map_or(0, |old| key.len() + old.len());
        let with = without + key.len() + value.len();
        if with > MAX_TOTAL_BYTES {
            return Err(StorageError::Full);
        }
        self.values.insert(key.to_owned(), value.to_owned());
        self.bytes = with;
        self.save()
    }

    pub(crate) fn remove(&mut self, key: &str) -> Result<(), StorageError> {
        match self.values.remove(key) {
            Some(old) => self.bytes -= key.len() + old.len(),
            None if self.unwritten => {}
            None => return Ok(()),
        }
        self.save()
    }

    /// Writes everything. What could not be written counts for this run
    /// all the same, and goes with the next change or the same one again.
    fn save(&mut self) -> Result<(), StorageError> {
        let written = self.write();
        self.unwritten = written.is_err();
        written
    }

    /// Writes everything to a file beside the real one and moves it into
    /// place, so a crash leaves the old contents or the new, never half.
    fn write(&self) -> Result<(), StorageError> {
        let folder = self.file.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(folder)?;
        let text = serde_json::to_vec_pretty(&self.values).map_err(std::io::Error::other)?;
        let scratch = self.file.with_extension("json.new");
        let written = (|| {
            let mut file = std::fs::File::create(&scratch)?;
            file.write_all(&text)?;
            file.sync_all()?;
            std::fs::rename(&scratch, &self.file)
        })();
        if written.is_err() {
            let _ = std::fs::remove_file(&scratch);
        }
        Ok(written?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Scratch;

    #[test]
    fn keeps_values_between_openings() {
        let scratch = Scratch::new();
        let folder = scratch.path().join("state/a-plugin");
        let mut storage = Storage::open(&folder);
        assert_eq!(storage.get("colour"), None);
        storage.set("colour", "blue").expect("stored");
        storage.set("gone", "soon").expect("stored");
        storage.remove("gone").expect("removed");
        storage.remove("never-there").expect("nothing to do");

        let again = Storage::open(&folder);
        assert_eq!(again.get("colour").as_deref(), Some("blue"));
        assert_eq!(again.get("gone"), None);
        assert!(!folder.join("storage.json.new").exists());
    }

    #[test]
    fn refuses_more_than_its_share() {
        let scratch = Scratch::new();
        let mut storage = Storage::open(&scratch.path().join("p"));
        let big = "x".repeat(MAX_TOTAL_BYTES - 10);
        storage.set("big", &big).expect("it just fits");
        assert!(matches!(
            storage.set("more", "0123456789"),
            Err(StorageError::Full)
        ));
        // Making a value smaller is always allowed, and frees the room.
        storage.set("big", "small").expect("stored");
        storage
            .set("more", "0123456789")
            .expect("there is room now");
        assert!(matches!(storage.set("", "v"), Err(StorageError::BadKey)));
        assert!(matches!(
            storage.set(&"k".repeat(MAX_KEY_BYTES + 1), "v"),
            Err(StorageError::BadKey)
        ));
    }

    #[test]
    fn a_damaged_file_starts_empty() {
        let scratch = Scratch::new();
        let folder = scratch.path().join("p");
        std::fs::create_dir_all(&folder).expect("made");
        std::fs::write(folder.join("storage.json"), b"{ not json").expect("written");
        let mut storage = Storage::open(&folder);
        assert_eq!(storage.get("anything"), None);
        storage.set("k", "v").expect("stored over the damage");
        assert_eq!(Storage::open(&folder).get("k").as_deref(), Some("v"));
    }

    #[test]
    fn what_could_not_be_written_is_written_the_next_time() {
        let scratch = Scratch::new();
        let folder = scratch.path().join("p");
        let mut storage = Storage::open(&folder);
        storage.set("gone", "soon").expect("stored");
        storage.set("k", "old").expect("stored");
        let kept = |key: &str| Storage::open(&folder).get(key);

        // A folder where the scratch file goes makes every write fail.
        let in_the_way = folder.join("storage.json.new");
        std::fs::create_dir(&in_the_way).expect("made");
        assert!(storage.set("k", "new").is_err());
        assert!(storage.set("k", "new").is_err(), "nor is it said to be");
        assert!(storage.remove("gone").is_err());
        assert!(storage.remove("gone").is_err());
        assert_eq!(storage.get("k").as_deref(), Some("new"), "for this run");
        assert_eq!(kept("k").as_deref(), Some("old"));

        std::fs::remove_dir(&in_the_way).expect("removed");
        storage.remove("gone").expect("removed");
        storage.set("k", "new").expect("stored");
        assert_eq!(kept("gone"), None);
        assert_eq!(kept("k").as_deref(), Some("new"));
    }
}
