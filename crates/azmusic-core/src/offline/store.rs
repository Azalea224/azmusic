// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The folder saved songs and offline playlists are kept in.
//!
//! ```text
//! <folder>/library.json   what was saved, and the playlists
//! <folder>/files/         the audio and the covers
//! <folder>/lock           held while an azmusic has the folder open
//! ```
//!
//! What the store holds is in memory, and every change is written to
//! `library.json` before it counts: a change that cannot be written did
//! not happen. The file is replaced in one step, so a crash part-way
//! leaves the one from before.
//!
//! Rules kept here:
//!
//! - **Only names from the index are opened or removed, and each is
//!   checked first** ([`names::part_of`]): a single plain name, of the
//!   track it is recorded for. An index someone edited cannot make the
//!   store touch a file outside `files/` or another track's file.
//! - **Nothing a provider says is believed.** What it says it wrote must
//!   be where it was told to write, a regular file and no link, and the
//!   audio not empty ([`Store::take_in`]).
//! - **Nothing is removed that the store cannot account for.** At
//!   start-up only what an unfinished save leaves is cleared away, which
//!   is told by its name ([`names::is_unfinished`]). An index that cannot
//!   be understood is put aside, not written over, and the songs it was
//!   about stay where they are: they are ordinary files.
//!
//! Everything that reads or writes the disk says so; call those off the
//! async workers.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use azmusic_model::{
    Artwork, LikeStatus, Playlist, PlaylistId, ProviderId, Thumbnail, Track, TrackId,
};
use azmusic_provider::{ProviderError, SaveTarget, SavedFile};
use serde::{Deserialize, Serialize};
use url::Url;

use super::names::{self, Part};
use super::{OFFLINE_SOURCE, OfflineUsage};

/// The index: what was saved, and the playlists.
const INDEX: &str = "library.json";

/// The folder the audio and the covers are in.
const FILES: &str = "files";

/// The file an azmusic holds a lock on while it has the folder open.
const LOCK: &str = "lock";

/// The version of the index this build writes and reads.
const VERSION: u32 = 1;

/// How many names are tried for an index put aside before giving up.
const ASIDE_NAMES: u32 = 100;

/// One saved track.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Saved {
    /// The track as it was when it was saved.
    track: Track,
    /// The name of its audio in `files/`.
    audio: String,
    /// The name of its cover there, if one was saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cover: Option<String>,
    /// How many bytes the two take.
    bytes: u64,
    /// When it was saved, in seconds since 1970.
    saved_at: u64,
}

/// One offline playlist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct List {
    id: PlaylistId,
    title: String,
    /// Its tracks in order, each as it was when it was added.
    tracks: Vec<Track>,
    /// When it was made, in seconds since 1970.
    made_at: u64,
}

/// The index as it is written.
#[derive(Debug, Serialize, Deserialize)]
struct OnDisk {
    version: u32,
    #[serde(default)]
    saved: Vec<Saved>,
    #[serde(default)]
    playlists: Vec<List>,
}

/// What the store holds.
#[derive(Debug, Clone, Default)]
struct Library {
    /// The saved tracks, in the order they were saved.
    saved: Vec<Saved>,
    /// Where each saved track is in `saved`.
    places: HashMap<TrackId, usize>,
    /// The playlists, in the order they were made.
    playlists: Vec<List>,
}

impl Library {
    fn find_places(&mut self) {
        self.places = self
            .saved
            .iter()
            .enumerate()
            .map(|(at, saved)| (saved.track.id.clone(), at))
            .collect();
    }

    fn saved_of(&self, id: &TrackId) -> Option<&Saved> {
        self.places.get(id).and_then(|at| self.saved.get(*at))
    }

    fn is_empty(&self) -> bool {
        self.saved.is_empty() && self.playlists.is_empty()
    }

    /// A track as it was when it was saved, or else when it was put in
    /// a playlist.
    fn known(&self, id: &TrackId) -> Option<&Track> {
        let saved = self.saved_of(id).map(|saved| &saved.track);
        saved.or_else(|| {
            self.playlists
                .iter()
                .flat_map(|list| &list.tracks)
                .find(|track| &track.id == id)
        })
    }

    fn list_mut(&mut self, id: &PlaylistId) -> Result<&mut List, ProviderError> {
        self.playlists
            .iter_mut()
            .find(|list| &list.id == id)
            .ok_or_else(|| ProviderError::NotFound(id.to_string()))
    }
}

/// Why the folder could not be opened.
#[derive(Debug, thiserror::Error)]
pub(crate) enum OpenError {
    /// Another azmusic has it open.
    #[error("another azmusic has the saved songs open")]
    InUse,
    /// The folder's place is not a full path.
    #[error("the place for saved songs is not a full path")]
    Relative,
    /// It could not be read or made.
    #[error("the saved songs could not be read: {0}")]
    Io(#[from] io::Error),
}

/// Why what a provider said it saved was not taken in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Refused {
    /// A file is not where the provider was told to put it, or is no
    /// regular file.
    Elsewhere,
    /// The audio is an empty file.
    Empty,
    /// The index could not be written, and why.
    Unwritten(String),
}

/// A file a provider wrote, once it has been checked.
struct Written {
    /// What it is called in `files/`.
    name: String,
    /// Its ending, without the dot.
    ending: String,
    /// How many bytes it has.
    bytes: u64,
}

/// Where a saved track's audio is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Audio {
    /// The track is not saved.
    No,
    /// Its file is there, at this `file://` address.
    Here(String),
    /// It was saved, and the file has gone. The save has been forgotten.
    Gone,
}

/// The folder, opened.
#[derive(Debug)]
pub(crate) struct Opened {
    pub(crate) store: Store,
    /// Where an index that could not be understood was put. The store
    /// then starts with nothing.
    pub(crate) put_aside: Option<PathBuf>,
}

/// The saved songs and the offline playlists, and the folder they are
/// kept in.
#[derive(Debug)]
pub(crate) struct Store {
    files: PathBuf,
    index: PathBuf,
    library: Mutex<Arc<Library>>,
    /// Held for the length of a change, so that changes are written in
    /// the order they are made.
    writing: Mutex<()>,
    /// The lock on the folder, let go of when the store is dropped.
    _lock: Option<File>,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // As for the core's own state: what is held is plain data, and a
    // library a step out of date is better than none.
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Whether there is a regular file at `path`, and no link to one.
fn regular_file(path: &Path) -> Option<fs::Metadata> {
    match look(path) {
        At::File(found) => Some(found),
        At::Nothing | At::Unknown => None,
    }
}

/// What is at a path, as far as can be told.
enum At {
    /// A regular file, and no link to one.
    File(fs::Metadata),
    /// Nothing, or something that is no regular file.
    Nothing,
    /// It could not be looked at: a folder that may not be read just
    /// now, a disk that is not there. A saved song is not forgotten over
    /// that, since its file may be back the next time.
    Unknown,
}

fn look(path: &Path) -> At {
    match fs::symlink_metadata(path) {
        Ok(found) if found.file_type().is_file() => At::File(found),
        Ok(_) => At::Nothing,
        Err(error) if error.kind() == io::ErrorKind::NotFound => At::Nothing,
        Err(_) => At::Unknown,
    }
}

/// Removes whatever is at `path`: a file, a link (and not what it points
/// at) or a folder with what is in it.
fn remove(path: &Path) {
    let removed = match fs::symlink_metadata(path) {
        Ok(found) if found.file_type().is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(_) => return,
    };
    if let Err(error) = removed {
        tracing::debug!(%error, "could not clear away part of a save");
    }
}

fn unwritten(error: io::Error) -> ProviderError {
    ProviderError::Other(format!(
        "The offline library could not be written: {error}."
    ))
}

impl Store {
    /// Opens the folder, making it if it is not there. Reads and writes
    /// the disk.
    ///
    /// Saved tracks whose audio has gone are dropped from the index, and
    /// what an unfinished save left in `files/` is removed.
    pub(crate) fn open(folder: &Path) -> Result<Opened, OpenError> {
        if !folder.is_absolute() {
            return Err(OpenError::Relative);
        }
        let files = folder.join(FILES);
        fs::create_dir_all(&files)?;
        let lock = Self::lock(folder)?;
        let index = folder.join(INDEX);

        let (read, put_aside) = match fs::read(&index) {
            Ok(bytes) => match serde_json::from_slice::<OnDisk>(&bytes) {
                Ok(read) if read.version == VERSION => (Some(read), None),
                unreadable => {
                    let why = match unreadable {
                        Ok(read) => format!("it is of version {}", read.version),
                        Err(error) => error.to_string(),
                    };
                    let aside = Self::put_aside(folder, &index)?;
                    tracing::warn!(
                        kept_as = %aside.display(),
                        why,
                        "the list of saved songs could not be understood; starting with none"
                    );
                    (None, Some(aside))
                }
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => (None, None),
            Err(error) => return Err(error.into()),
        };

        let store = Self {
            files,
            index,
            library: Mutex::default(),
            writing: Mutex::default(),
            _lock: lock,
        };
        if let Some(read) = read {
            let (mut library, mended) = store.checked(read);
            library.find_places();
            store.sweep(&library);
            if mended && let Err(error) = store.write(&library) {
                tracing::warn!(%error, "could not write the mended list of saved songs");
            }
            *held(&store.library) = Arc::new(library);
        } else {
            store.sweep(&Library::default());
        }
        Ok(Opened { store, put_aside })
    }

    /// Takes the lock on the folder. `None` where the file system has no
    /// locks to give: the folder is then used as if nobody else had it.
    fn lock(folder: &Path) -> Result<Option<File>, OpenError> {
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(folder.join(LOCK))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(file)),
            Err(TryLockError::WouldBlock) => Err(OpenError::InUse),
            Err(TryLockError::Error(error)) => {
                tracing::debug!(%error, "the folder of saved songs cannot be locked");
                Ok(None)
            }
        }
    }

    /// Moves an index that cannot be understood out of the way, under a
    /// name nothing has yet, and says what it is called now. Nothing is
    /// written over: someone may yet mend it by hand, and an index put
    /// aside earlier may be the better one to mend.
    fn put_aside(folder: &Path, index: &Path) -> io::Result<PathBuf> {
        for attempt in 0..ASIDE_NAMES {
            let aside = folder.join(match attempt {
                0 => format!("{INDEX}.unreadable"),
                n => format!("{INDEX}.unreadable.{n}"),
            });
            if fs::symlink_metadata(&aside).is_ok() {
                continue;
            }
            fs::rename(index, &aside)?;
            return Ok(aside);
        }
        Err(io::Error::other(
            "too many lists of saved songs have been put aside already",
        ))
    }

    /// What an index that was read holds, without what cannot be used:
    /// a saved track whose audio is not there under a name of its own, a
    /// cover likewise, and a playlist that is not one of the store's.
    /// Says whether anything was left out.
    fn checked(&self, read: OnDisk) -> (Library, bool) {
        let mut library = Library::default();
        let mut mended = false;
        let mut seen = HashSet::new();
        for mut saved in read.saved {
            let stem = names::stem_of(&saved.track.id);
            // How long the audio is, or `None` where it cannot be
            // looked at just now and is believed to be as written down.
            let audio = match self
                .path_of(&stem, &saved.audio, Part::Audio)
                .map(|path| look(&path))
            {
                Some(At::File(found)) => Some(Some(found.len())),
                Some(At::Unknown) => Some(None),
                Some(At::Nothing) | None => None,
            };
            let Some(audio) = audio.filter(|_| seen.insert(saved.track.id.clone())) else {
                tracing::info!(track = %saved.track.id, "a saved song's file has gone; forgetting it");
                mended = true;
                continue;
            };
            // The cover likewise.
            let had_cover = saved.cover.is_some();
            let cover = saved.cover.take().and_then(|name| {
                match look(&self.path_of(&stem, &name, Part::Cover)?) {
                    At::File(found) => Some((name, Some(found.len()))),
                    At::Unknown => Some((name, None)),
                    At::Nothing => None,
                }
            });
            mended |= had_cover != cover.is_some();
            let cover_bytes = cover.as_ref().map_or(Some(0), |(_, bytes)| *bytes);
            if let (Some(audio), Some(cover)) = (audio, cover_bytes) {
                mended |= audio + cover != saved.bytes;
                saved.bytes = audio + cover;
            }
            saved.cover = cover.map(|(name, _)| name);
            library.saved.push(saved);
        }
        let mut ids = HashSet::new();
        for list in read.playlists {
            if list.id.provider().as_str() == OFFLINE_SOURCE && ids.insert(list.id.clone()) {
                library.playlists.push(list);
            } else {
                tracing::info!(playlist = %list.id, "left out a playlist that is not an offline one");
                mended = true;
            }
        }
        (library, mended)
    }

    /// Removes from `files/` what an unfinished save left there and the
    /// index does not know. Anything else in the folder is left alone.
    fn sweep(&self, library: &Library) {
        let known: HashSet<&str> = library
            .saved
            .iter()
            .flat_map(|saved| [Some(saved.audio.as_str()), saved.cover.as_deref()])
            .flatten()
            .collect();
        let Ok(entries) = fs::read_dir(&self.files) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if !known.contains(name) && names::is_unfinished(name) {
                tracing::debug!("clearing away what an unfinished save left");
                remove(&entry.path());
            }
        }
    }

    /// Where the file of this name is, if the name is one the track with
    /// this stem may have for that part.
    fn path_of(&self, stem: &str, name: &str, part: Part) -> Option<PathBuf> {
        names::part_of(stem, name)
            .filter(|(found, _)| *found == part)
            .map(|_| self.files.join(name))
    }

    fn snapshot(&self) -> Arc<Library> {
        held(&self.library).clone()
    }

    /// Writes the index, replacing the one before in one step.
    fn write(&self, library: &Library) -> io::Result<()> {
        let on_disk = OnDisk {
            version: VERSION,
            saved: library.saved.clone(),
            playlists: library.playlists.clone(),
        };
        let text = serde_json::to_vec(&on_disk).map_err(io::Error::other)?;
        let partial = self.index.with_extension("json.partial");
        // On the disk before it takes the old one's place: a power cut
        // must not leave an index with nothing in it, which would be put
        // aside with every playlist in it.
        let mut file = File::create(&partial)?;
        file.write_all(&text)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&partial, &self.index)
    }

    /// Makes a change and writes it. A change that cannot be written is
    /// not made, unless it is one that `must` be: forgetting a file that
    /// is no longer there, which the next start would do anyway.
    fn change<T>(
        &self,
        must: bool,
        change: impl FnOnce(&mut Library) -> Result<T, ProviderError>,
    ) -> Result<T, ProviderError> {
        let _writing = held(&self.writing);
        let mut next = Library::clone(&self.snapshot());
        let made = change(&mut next)?;
        next.find_places();
        match self.write(&next) {
            Ok(()) => {}
            Err(error) if must => {
                tracing::warn!(%error, "could not write the list of saved songs");
            }
            Err(error) => return Err(unwritten(error)),
        }
        *held(&self.library) = Arc::new(next);
        Ok(made)
    }

    /// Whether a track is saved, as far as the index knows.
    pub(crate) fn is_saved(&self, id: &TrackId) -> bool {
        held(&self.library).places.contains_key(id)
    }

    /// How much is saved.
    pub(crate) fn usage(&self) -> OfflineUsage {
        let library = self.snapshot();
        OfflineUsage {
            songs: library.saved.len(),
            bytes: library.saved.iter().map(|saved| saved.bytes).sum(),
        }
    }

    /// A track as it is listed: with its saved cover for artwork, where
    /// one was saved, so that it shows with no network.
    fn listed(&self, library: &Library, track: &Track) -> Track {
        let mut track = track.clone();
        let cover = library.saved_of(&track.id).and_then(|saved| {
            let stem = names::stem_of(&track.id);
            let path = self.path_of(&stem, saved.cover.as_deref()?, Part::Cover)?;
            Url::from_file_path(path).ok()
        });
        if let Some(url) = cover {
            track.artwork = Artwork(vec![Thumbnail {
                url: url.into(),
                width: None,
                height: None,
            }]);
        }
        track
    }

    /// A track as it is kept: with its own artwork. One that comes back
    /// from a list of this store ([`Store::listed`]) carries the address
    /// of its saved cover, a file that is removed with the saved copy;
    /// kept, it would hide the song's own picture for good.
    fn kept(&self, library: &Library, mut track: Track) -> Track {
        let Some(files) = Url::from_directory_path(&self.files).ok() else {
            return track;
        };
        let ours = |artwork: &Artwork| {
            artwork
                .0
                .iter()
                .any(|art| art.url.starts_with(files.as_str()))
        };
        if ours(&track.artwork) {
            track.artwork = library
                .known(&track.id)
                .map(|known| known.artwork.clone())
                .filter(|artwork| !ours(artwork))
                .unwrap_or_default();
        }
        track
    }

    /// [`Store::kept`], for a track about to be handed to its provider
    /// to save: the provider is to see the song's own picture too.
    pub(crate) fn as_kept(&self, track: Track) -> Track {
        self.kept(&self.snapshot(), track)
    }

    /// Notes a rating wherever the store keeps the track, so that a
    /// list of this store shows it after a restart too. Touches the
    /// disk, unless nothing changes.
    pub(crate) fn set_like(&self, id: &TrackId, like: LikeStatus) {
        let differs = |track: &Track| &track.id == id && track.like != like;
        let library = self.snapshot();
        let anywhere = library.saved.iter().any(|saved| differs(&saved.track))
            || library
                .playlists
                .iter()
                .flat_map(|list| &list.tracks)
                .any(differs);
        if !anywhere {
            return;
        }
        // Not written, it is still right until azmusic closes.
        let _ = self.change(true, |library| {
            let saved = library.saved.iter_mut().map(|saved| &mut saved.track);
            let listed = library
                .playlists
                .iter_mut()
                .flat_map(|list| &mut list.tracks);
            for track in saved.chain(listed).filter(|track| &track.id == id) {
                track.like = like;
            }
            Ok::<(), ProviderError>(())
        });
    }

    /// Every saved track, the one saved last first.
    pub(crate) fn saved_tracks(&self) -> Vec<Track> {
        let library = self.snapshot();
        library
            .saved
            .iter()
            .rev()
            .map(|saved| self.listed(&library, &saved.track))
            .collect()
    }

    /// Every track the store knows: the saved ones, the one saved last
    /// first, then the ones that are only in a playlist.
    pub(crate) fn all_tracks(&self) -> Vec<Track> {
        let library = self.snapshot();
        let mut seen: HashSet<&TrackId> = library.places.keys().collect();
        let listed_only = library
            .playlists
            .iter()
            .rev()
            .flat_map(|list| &list.tracks)
            .filter(|track| seen.insert(&track.id));
        library
            .saved
            .iter()
            .rev()
            .map(|saved| &saved.track)
            .chain(listed_only)
            .map(|track| self.listed(&library, track))
            .collect()
    }

    /// A track the store knows, saved or in a playlist, as it was when
    /// it got there.
    pub(crate) fn known(&self, id: &TrackId) -> Option<Track> {
        self.snapshot().known(id).cloned()
    }

    fn shown(&self, library: &Library, list: &List) -> Playlist {
        // The cover of its first song that has one saved.
        let artwork = list
            .tracks
            .iter()
            .map(|track| self.listed(library, track).artwork)
            .find(|artwork| artwork.0.iter().any(|art| art.url.starts_with("file:")))
            .unwrap_or_default();
        Playlist {
            id: list.id.clone(),
            title: list.title.clone(),
            owner: None,
            track_count: Some(u32::try_from(list.tracks.len()).unwrap_or(u32::MAX)),
            artwork,
            editable: true,
        }
    }

    /// The playlists, the one made last first.
    pub(crate) fn playlists(&self) -> Vec<Playlist> {
        let library = self.snapshot();
        library
            .playlists
            .iter()
            .rev()
            .map(|list| self.shown(&library, list))
            .collect()
    }

    /// One playlist and its tracks.
    pub(crate) fn playlist(&self, id: &PlaylistId) -> Option<(Playlist, Vec<Track>)> {
        let library = self.snapshot();
        let list = library.playlists.iter().find(|list| &list.id == id)?;
        let tracks = list
            .tracks
            .iter()
            .map(|track| self.listed(&library, track))
            .collect();
        Some((self.shown(&library, list), tracks))
    }

    /// Where a provider is to save a track. Makes the folder if it has
    /// gone.
    pub(crate) fn target(&self, id: &TrackId) -> io::Result<SaveTarget> {
        fs::create_dir_all(&self.files)?;
        SaveTarget::new(self.files.clone(), names::stem_of(id))
            .ok_or_else(|| io::Error::other("the folder for saved songs cannot be used"))
    }

    /// Removes whatever a save wrote for this target and nobody took in:
    /// every file and folder in `files/` whose name is the stem, a dot
    /// and anything. Touches the disk.
    pub(crate) fn clear(&self, target: &SaveTarget) {
        self.clear_but(target, &[]);
    }

    fn clear_but(&self, target: &SaveTarget, keep: &[&str]) {
        let Ok(entries) = fs::read_dir(&self.files) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if names::is_under(&target.stem, name) && !keep.contains(&name) {
                remove(&entry.path());
            }
        }
    }

    /// What a provider says it wrote for `target`, checked: the audio
    /// where it was to go, a regular file with something in it, and the
    /// cover likewise if there is one.
    fn check(
        &self,
        target: &SaveTarget,
        file: &SavedFile,
    ) -> Result<(Written, Option<Written>), Refused> {
        let found = |path: &Path, part: Part| {
            if target.folder != self.files || !target.holds(path) {
                return Err(Refused::Elsewhere);
            }
            let name = path.file_name().and_then(|name| name.to_str());
            let (name, ending) = name
                .and_then(|name| match names::part_of(&target.stem, name) {
                    Some((is, ending)) if is == part => Some((name, ending)),
                    _ => None,
                })
                .ok_or(Refused::Elsewhere)?;
            Ok(Written {
                name: name.to_owned(),
                ending: ending.to_owned(),
                bytes: regular_file(path).ok_or(Refused::Elsewhere)?.len(),
            })
        };
        let audio = found(&file.audio, Part::Audio)?;
        if audio.bytes == 0 {
            return Err(Refused::Empty);
        }
        let cover = match &file.cover {
            Some(cover) => Some(found(cover, Part::Cover)?),
            None => None,
        };
        // A cover with nothing in it is no cover, and no reason to
        // refuse the song.
        Ok((audio, cover.filter(|cover| cover.bytes > 0)))
    }

    /// Gives a checked file the name it is kept under, and says what it
    /// is called afterwards. If that cannot be done it keeps the name the
    /// provider wrote it under, which is as good to play from.
    fn settle(&self, written: &Written, front: &str, stem: &str, part: Part) -> String {
        let lasting = names::lasting(front, stem, part, &written.ending);
        match fs::rename(self.files.join(&written.name), self.files.join(&lasting)) {
            Ok(()) => lasting,
            Err(error) => {
                tracing::debug!(%error, "a saved file keeps the name it was written under");
                written.name.clone()
            }
        }
    }

    /// Takes in what a provider says it saved for `track`: checks it,
    /// gives the files names a person can read, and records them. Says
    /// whether this is the first thing the store holds.
    ///
    /// Whatever else is under the target's stem is removed, and so is
    /// everything if the save is refused. Touches the disk.
    pub(crate) fn take_in(
        &self,
        track: Track,
        target: &SaveTarget,
        file: &SavedFile,
    ) -> Result<bool, Refused> {
        let (audio, cover) = match self.check(target, file) {
            Ok(checked) => checked,
            Err(refused) => {
                self.clear(target);
                return Err(refused);
            }
        };
        let front = names::readable(&track);
        let bytes = audio.bytes + cover.as_ref().map_or(0, |cover| cover.bytes);
        let audio = self.settle(&audio, &front, &target.stem, Part::Audio);
        let cover = cover.map(|cover| self.settle(&cover, &front, &target.stem, Part::Cover));
        // What the provider had in hand and did not clear away.
        let kept: Vec<&str> = [Some(audio.as_str()), cover.as_deref()]
            .into_iter()
            .flatten()
            .collect();
        self.clear_but(target, &kept);

        let saved = Saved {
            track,
            audio,
            cover,
            bytes,
            saved_at: now(),
        };
        let files = [Some(saved.audio.clone()), saved.cover.clone()];
        let recorded = self.change(false, |library| {
            let first = library.is_empty();
            let mut saved = saved;
            saved.track = self.kept(library, saved.track);
            library
                .saved
                .retain(|other| other.track.id != saved.track.id);
            library.saved.push(saved);
            Ok(first)
        });
        recorded.map_err(|error| {
            for name in files.into_iter().flatten() {
                remove(&self.files.join(name));
            }
            Refused::Unwritten(error.to_string())
        })
    }

    /// Where a saved track's audio is. A save whose file has gone is
    /// forgotten here. Touches the disk.
    pub(crate) fn audio(&self, id: &TrackId) -> Audio {
        let library = self.snapshot();
        let Some(saved) = library.saved_of(id) else {
            return Audio::No;
        };
        let path = self.path_of(&names::stem_of(id), &saved.audio, Part::Audio);
        let url = match path.as_deref().map(look) {
            Some(At::File(_)) => path.and_then(|path| Url::from_file_path(path).ok()),
            // Not to be had just now, and perhaps back later: the song
            // stays saved, and this once it is not played from here.
            Some(At::Unknown) => return Audio::No,
            Some(At::Nothing) | None => None,
        };
        match url {
            Some(url) => Audio::Here(url.into()),
            None => {
                self.forget(std::slice::from_ref(id));
                Audio::Gone
            }
        }
    }

    /// Forgets that tracks were saved and removes their files, and says
    /// which of them were saved. A playlist that lists one keeps it.
    /// Touches the disk.
    pub(crate) fn forget(&self, ids: &[TrackId]) -> Vec<TrackId> {
        let forgotten = self.change(true, |library| {
            let (gone, kept) = std::mem::take(&mut library.saved)
                .into_iter()
                .partition(|saved| ids.contains(&saved.track.id));
            library.saved = kept;
            Ok::<Vec<Saved>, ProviderError>(gone)
        });
        let Ok(forgotten) = forgotten else {
            return Vec::new();
        };
        for saved in &forgotten {
            let stem = names::stem_of(&saved.track.id);
            let audio = self.path_of(&stem, &saved.audio, Part::Audio);
            let cover = saved
                .cover
                .as_deref()
                .and_then(|name| self.path_of(&stem, name, Part::Cover));
            for path in [audio, cover].into_iter().flatten() {
                // A file that is no longer there is what was wanted.
                if let Err(error) = fs::remove_file(&path)
                    && error.kind() != io::ErrorKind::NotFound
                {
                    tracing::warn!(%error, "could not remove a saved song's file");
                }
            }
        }
        forgotten.into_iter().map(|saved| saved.track.id).collect()
    }

    /// An id no playlist of `library` has.
    fn new_id(library: &Library) -> Result<PlaylistId, ProviderError> {
        use std::hash::{BuildHasher, Hasher};
        let provider = ProviderId::new(OFFLINE_SOURCE)
            .map_err(|error| ProviderError::Other(error.to_string()))?;
        loop {
            // Seeded by the system each time, which is all the chance
            // an id needs: it has only to differ from the others here.
            let chance = std::collections::hash_map::RandomState::new()
                .build_hasher()
                .finish();
            let id = PlaylistId::new(provider.clone(), format!("{chance:016x}"))
                .map_err(|error| ProviderError::Other(error.to_string()))?;
            if library.playlists.iter().all(|list| list.id != id) {
                return Ok(id);
            }
        }
    }

    /// Makes a playlist of these tracks, each listed once, and says what
    /// it became and whether it is the first thing the store holds.
    /// Touches the disk.
    pub(crate) fn create_playlist(
        &self,
        title: &str,
        tracks: Vec<Track>,
    ) -> Result<(Playlist, bool), ProviderError> {
        let title = title.trim();
        if title.is_empty() {
            return Err(ProviderError::Other("A playlist needs a title.".into()));
        }
        let (id, first) = self.change(false, |library| {
            let first = library.is_empty();
            let id = Self::new_id(library)?;
            let mut list = List {
                id: id.clone(),
                title: title.to_owned(),
                tracks: Vec::new(),
                made_at: now(),
            };
            let tracks = tracks.into_iter().map(|track| self.kept(library, track));
            add(&mut list, tracks.collect());
            library.playlists.push(list);
            Ok((id, first))
        })?;
        let (playlist, _) = self
            .playlist(&id)
            .ok_or_else(|| ProviderError::NotFound(id.to_string()))?;
        Ok((playlist, first))
    }

    /// Adds tracks to the end of a playlist, but for the ones it lists
    /// already, and says how many were added. Touches the disk.
    pub(crate) fn add_to_playlist(
        &self,
        id: &PlaylistId,
        tracks: Vec<Track>,
    ) -> Result<usize, ProviderError> {
        self.change(false, |library| {
            let tracks = tracks.into_iter().map(|track| self.kept(library, track));
            let tracks = tracks.collect();
            Ok(add(library.list_mut(id)?, tracks))
        })
    }

    /// Takes tracks out of a playlist. A saved one stays saved. Touches
    /// the disk.
    pub(crate) fn remove_from_playlist(
        &self,
        id: &PlaylistId,
        tracks: &[TrackId],
    ) -> Result<(), ProviderError> {
        self.change(false, |library| {
            library
                .list_mut(id)?
                .tracks
                .retain(|track| !tracks.contains(&track.id));
            Ok(())
        })
    }

    /// Gives a playlist another title. Touches the disk.
    pub(crate) fn rename_playlist(
        &self,
        id: &PlaylistId,
        title: &str,
    ) -> Result<(), ProviderError> {
        let title = title.trim();
        if title.is_empty() {
            return Err(ProviderError::Other("A playlist needs a title.".into()));
        }
        self.change(false, |library| {
            library.list_mut(id)?.title = title.to_owned();
            Ok(())
        })
    }

    /// Deletes a playlist. What it listed stays saved. Touches the disk.
    pub(crate) fn delete_playlist(&self, id: &PlaylistId) -> Result<(), ProviderError> {
        self.change(false, |library| {
            library.list_mut(id)?;
            library.playlists.retain(|list| &list.id != id);
            Ok(())
        })
    }
}

/// Adds to a playlist the tracks it does not list yet, each once, and
/// says how many.
fn add(list: &mut List, tracks: Vec<Track>) -> usize {
    let mut listed: HashSet<TrackId> = list.tracks.iter().map(|track| track.id.clone()).collect();
    let before = list.tracks.len();
    list.tracks.extend(
        tracks
            .into_iter()
            .filter(|track| listed.insert(track.id.clone())),
    );
    list.tracks.len() - before
}
