// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What is kept between runs, in the one folder the provider is given.
//!
//! - `subscriptions.json`: the shows the user follows, where their feeds
//!   are and how each was last heard from. This is what cannot be had
//!   again: one that cannot be understood is put aside, never written over.
//! - `shows/<id>.json`: what a show's feed said last. Losing one costs a
//!   request.
//! - `marks.json`: how far into an episode the listener got, and which
//!   were played.
//!
//! Every file is for the user alone and written whole or not at all. A
//! second azmusic on the same folder reads it and writes nothing.

use std::collections::{HashMap, HashSet};
use std::fs::{self, DirBuilder, File, OpenOptions, TryLockError};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::address::{self, Place};
use crate::feed::{Show, is_false};
use crate::http::{LONGEST_WAIT, Marks};
use crate::text::is_digest;

const SUBSCRIPTIONS: &str = "subscriptions.json";
const PLAYED: &str = "marks.json";
const SHOWS: &str = "shows";
const LOCK: &str = "lock";

/// Raised when an older azmusic could not make sense of a file any more. A
/// file of an older version is read; what it lacks is filled in.
const VERSION: u32 = 1;

/// The most that is read of one file. The largest show azmusic keeps is a
/// tenth of it.
const LARGEST: u64 = 64 * 1024 * 1024;

/// How many shows can be followed. Someone with more has imported a
/// catalogue.
pub(crate) const MOST_SHOWS: usize = 500;

/// How many episodes' marks are kept, the ones touched last.
pub(crate) const MOST_MARKS: usize = 2000;

/// A show the user follows, or has only looked at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Entry {
    /// The part of its id after `podcasts:`. It stays when the feed moves.
    pub(crate) id: String,
    /// Where the feed is now.
    pub(crate) address: Url,
    /// Whether a stranger named that address: a redirect, a page, the feed
    /// itself or a link. Its name may then not lead to the user's own
    /// network.
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) strangers: bool,
    /// What it is called, for when nothing else of it is at hand.
    #[serde(default)]
    pub(crate) title: String,
    /// When its server was last asked, in seconds since 1970. Zero for
    /// never.
    #[serde(default)]
    pub(crate) asked: i64,
    /// How many seconds it is left alone after that.
    #[serde(default)]
    pub(crate) wait: u64,
    #[serde(default)]
    pub(crate) marks: Marks,
    /// Why the last request brought nothing, in azmusic's words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) trouble: Option<String>,
}

impl Entry {
    pub(crate) fn new(id: String, address: Place, title: String) -> Self {
        Self {
            id,
            strangers: !address.own,
            address: address.url,
            title,
            asked: 0,
            wait: 0,
            marks: Marks::default(),
            trouble: None,
        }
    }

    /// Where the feed is, and on whose word.
    pub(crate) fn place(&self) -> Place {
        Place {
            url: self.address.clone(),
            own: !self.strangers,
        }
    }

    pub(crate) fn moved_to(&mut self, place: Place) {
        self.strangers = !place.own;
        self.address = place.url;
    }

    /// Whether the feed may be asked again. A time that is yet to come was
    /// written by a clock that was wrong.
    pub(crate) fn is_due(&self, now: i64) -> bool {
        now < self.asked
            || now.saturating_sub(self.asked).unsigned_abs()
                >= self.wait.min(LONGEST_WAIT.as_secs())
    }

    pub(crate) fn heard(&mut self, now: i64, wait: Duration, trouble: Option<String>) {
        self.asked = now;
        self.wait = wait.as_secs();
        self.trouble = trouble;
    }
}

/// What the listener did with an episode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Mark {
    /// When it was touched last, in seconds since 1970.
    pub(crate) at: i64,
    /// How far they got, in seconds.
    pub(crate) seconds: u64,
    /// Whether they once got to its end. It stays so while they listen to
    /// it again, which is when there is a place in it as well.
    pub(crate) played: bool,
}

impl Mark {
    /// Whether they are in the middle of it, for the first time or again:
    /// at its end the place is taken back to the beginning.
    pub(crate) fn is_begun(&self) -> bool {
        self.seconds > 0
    }
}

#[derive(Serialize, Deserialize)]
struct Subscriptions<S> {
    version: u32,
    shows: S,
}

#[derive(Serialize, Deserialize)]
struct Played<M> {
    version: u32,
    marks: M,
}

/// What was found in the folder.
#[derive(Debug, Default)]
pub(crate) struct Loaded {
    pub(crate) shows: Vec<(Entry, Show)>,
    pub(crate) marks: HashMap<String, Mark>,
}

/// Why nothing is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Closed {
    /// Another azmusic has the folder.
    InUse,
    /// It cannot be used, or something in it cannot be read that writing
    /// would destroy.
    Broken,
}

/// The folder, for as long as the provider lives.
#[derive(Debug)]
pub(crate) struct Store {
    folder: PathBuf,
    /// Locked, where the file system has locks to give.
    _lock: Option<File>,
    closed: Option<Closed>,
}

impl Store {
    /// Takes the folder and reads what is in it. It is made if it is not
    /// there. Nothing fails here: what cannot be read is logged and gone
    /// without, and a folder that cannot be used is not written to.
    pub(crate) fn open(folder: PathBuf) -> (Self, Loaded) {
        let (lock, closed) = match take(&folder) {
            Ok(lock) => (lock, None),
            Err(TryLockError::WouldBlock) => {
                tracing::info!("another azmusic has the podcasts; changes to them are off");
                (None, Some(Closed::InUse))
            }
            Err(TryLockError::Error(error)) => {
                tracing::warn!(%error, "the folder of podcasts cannot be used");
                (None, Some(Closed::Broken))
            }
        };
        let mut store = Self {
            folder,
            _lock: lock,
            closed,
        };
        let loaded = store.load();
        (store, loaded)
    }

    fn load(&mut self) -> Loaded {
        let index = self.folder.join(SUBSCRIPTIONS);
        let entries = match read::<Subscriptions<Vec<Entry>>>(&index) {
            Ok(Some(kept)) if kept.version <= VERSION => kept.shows,
            Ok(None) => Vec::new(),
            Ok(Some(_)) => self.put_aside(&index, "it is of a newer azmusic"),
            Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                self.put_aside(&index, "it cannot be understood")
            }
            Err(error) => {
                tracing::warn!(%error, "the list of podcasts cannot be read");
                self.closed = self.closed.or(Some(Closed::Broken));
                Vec::new()
            }
        };
        let mut seen = HashSet::new();
        let shows: Vec<(Entry, Show)> = entries
            .into_iter()
            // Only what azmusic could have written itself.
            .filter(|entry| is_digest(&entry.id) && address::kept(entry.address.as_str()).is_some())
            .filter(|entry| seen.insert(entry.id.clone()))
            .take(MOST_SHOWS)
            .map(|entry| {
                let show = self.load_show(&entry.id);
                (entry, show)
            })
            .collect();
        if self.closed.is_none() {
            self.sweep(&seen);
        }
        let marks = match read::<Played<HashMap<String, Mark>>>(&self.folder.join(PLAYED)) {
            Ok(Some(kept)) => kept.marks,
            Ok(None) => HashMap::new(),
            Err(error) => {
                tracing::warn!(%error, "how far podcasts were heard cannot be read");
                HashMap::new()
            }
        };
        Loaded { shows, marks }
    }

    fn load_show(&self, id: &str) -> Show {
        let mut show = read::<Show>(&self.show_path(id))
            .unwrap_or_else(|error| {
                tracing::debug!(%error, "a podcast's kept episodes cannot be read");
                None
            })
            .unwrap_or_default();
        show.episodes.retain(|episode| is_digest(&episode.id));
        show
    }

    /// Moves a list that cannot be taken up out of the way, under a name
    /// nothing has. With none to be had it stays, and nothing is written.
    fn put_aside(&mut self, index: &Path, why: &str) -> Vec<Entry> {
        if self.closed.is_none() {
            let aside = (0..100)
                .map(|n| match n {
                    0 => format!("{SUBSCRIPTIONS}.unreadable"),
                    n => format!("{SUBSCRIPTIONS}.unreadable.{n}"),
                })
                .map(|name| self.folder.join(name))
                .find(|aside| fs::symlink_metadata(aside).is_err());
            let moved = aside.is_some_and(|aside| fs::rename(index, aside).is_ok());
            tracing::warn!(why, moved, "the list of podcasts was put aside");
            if !moved {
                self.closed = Some(Closed::Broken);
            }
        }
        Vec::new()
    }

    /// Removes the episodes of shows that are not followed, which a run
    /// that was ended in the middle can leave.
    fn sweep(&self, followed: &HashSet<String>) {
        let files = fs::read_dir(self.folder.join(SHOWS)).into_iter().flatten();
        for file in files.flatten() {
            let name = file.file_name();
            let id = name.to_str().and_then(|name| name.strip_suffix(".json"));
            if id.is_some_and(|id| is_digest(id) && !followed.contains(id)) {
                let _ = fs::remove_file(file.path());
            }
        }
    }

    fn show_path(&self, id: &str) -> PathBuf {
        self.folder.join(SHOWS).join(format!("{id}.json"))
    }

    /// Whether changes can be kept, and why not, in words for the user.
    pub(crate) fn takes_changes(&self) -> Result<(), &'static str> {
        match self.closed {
            None => Ok(()),
            Some(Closed::InUse) => {
                Err("Another azmusic is open and has the podcasts. Make the change there.")
            }
            Some(Closed::Broken) => Err(
                "azmusic cannot use the folder it keeps podcasts in, so the change was not made.",
            ),
        }
    }

    pub(crate) fn write_subscriptions(&self, shows: &[Entry]) -> io::Result<()> {
        let version = VERSION;
        self.write(
            &self.folder.join(SUBSCRIPTIONS),
            &Subscriptions { version, shows },
        )
    }

    pub(crate) fn write_show(&self, id: &str, show: &Show) -> io::Result<()> {
        self.write(&self.show_path(id), show)
    }

    pub(crate) fn remove_show(&self, id: &str) {
        if self.closed.is_none() {
            let _ = fs::remove_file(self.show_path(id));
        }
    }

    pub(crate) fn write_marks(&self, marks: &HashMap<String, Mark>) -> io::Result<()> {
        let version = VERSION;
        self.write(&self.folder.join(PLAYED), &Played { version, marks })
    }

    /// Writes a file whole or not at all. Whoever calls this is the only
    /// one that writes just then.
    fn write(&self, path: &Path, what: &impl Serialize) -> io::Result<()> {
        if let Err(why) = self.takes_changes() {
            return Err(io::Error::other(why));
        }
        let text = serde_json::to_vec(what)?;
        if let Some(folder) = path.parent() {
            make_folder(folder)?;
        }
        let partial = path.with_extension("json.part");
        let written = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&partial)
            .and_then(|mut file| {
                file.write_all(&text)?;
                file.sync_all()
            })
            .and_then(|()| fs::rename(&partial, path));
        if written.is_err() {
            let _ = fs::remove_file(&partial);
        }
        written
    }
}

/// Makes the folder, for the user alone, and takes its lock. `None` where
/// the file system has none to give.
fn take(folder: &Path) -> Result<Option<File>, TryLockError> {
    make_folder(folder).map_err(TryLockError::Error)?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(folder.join(LOCK))
        .map_err(TryLockError::Error)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Err(TryLockError::WouldBlock),
        Err(TryLockError::Error(error)) => {
            tracing::debug!(%error, "the folder of podcasts cannot be locked");
            Ok(None)
        }
    }
}

fn make_folder(folder: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(folder)
}

/// Reads a file. `None` when there is none.
fn read<T: DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut text = Vec::new();
    file.take(LARGEST).read_to_end(&mut text)?;
    serde_json::from_slice(&text)
        .map(Some)
        // Its own words would repeat what is in the file, addresses
        // included.
        .map_err(|error| {
            let place = format!("line {}, column {}", error.line(), error.column());
            io::Error::new(io::ErrorKind::InvalidData, place)
        })
}
