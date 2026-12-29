// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Local files provider: the music in folders on this computer.
//!
//! There is no service behind it, no account and nothing to sign in to. The
//! user names folders in the settings; [`LocalFiles`] walks them (`scan`),
//! reads what each file's tags say (`tags`), groups that into albums and
//! artists (`index`) and answers everything it is asked from memory. A
//! track plays as a `file://` address.
//!
//! - **The folders are only ever read.** What is worth keeping between runs
//!   goes into the one cache folder the provider is given (`cache`).
//! - **An id is a digest and never a path.** It is looked up among the files
//!   that were scanned, so an id from anywhere else leads to no file, and
//!   no path of the user's is in one.
//! - **A picture's address** is of a file inside one of the folders, links
//!   followed, or of one the provider put into its cache itself.
//!
//! The tests write their own files, the smallest there can be: WAV, MP3,
//! FLAC, Opus and M4A go through the tag reader there. Files ffmpeg made
//! were tried by hand with the `scan` example (2026-12-24), in those
//! formats and in Ogg Vorbis, ALAC, WavPack, AIFF, AAC and MP2. It has never
//! met anyone's real music, a slow or a network drive, or tags written by
//! the programs people tag their music with.

mod cache;
mod index;
mod scan;
mod tags;
#[cfg(test)]
mod tests;
mod text;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::time::{Duration, Instant, SystemTime};

use async_trait::async_trait;
use azmusic_model::{
    Album, AlbumId, Artist, ArtistId, Item, Page, Playlist, PlaylistId, ProviderId, SearchQuery,
    SearchResults, Track, TrackId,
};
use azmusic_provider::{
    Capabilities, Capability, LibrarySection, Playback, Provider, ProviderError, ResolveOptions,
    Result, SourceKind, StreamDescriptor,
};
use tokio::sync::watch;

use cache::Art;
use index::{Index, file_url};
use scan::{Folders, Inside, PlaylistFile, Record};

/// The provider id that prefixes every local item id.
pub const PROVIDER_ID: &str = "local";

/// How often a scan that takes long keeps what it has read so far. A large
/// library on a slow disk would otherwise be begun afresh at every start,
/// for whoever never leaves azmusic open for as long as it takes.
const KEEP_EVERY: Duration = Duration::from_secs(20);

/// How far the provider has got with the folders.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanStatus {
    /// Whether the folders are being looked through right now.
    pub scanning: bool,
    /// How many files the scan that is running, or the last one, has looked
    /// at.
    pub looked_at: usize,
    /// How many tracks there are to play. While a scan runs these are still
    /// the ones from before it.
    pub tracks: usize,
    /// How many files the last finished scan read. The others had not
    /// changed.
    pub read: usize,
    /// How many files and folders inside the folders could not be read, or
    /// were called like music and are not.
    pub unreadable: usize,
    /// The folders that are not there or may not be read, as they were
    /// given. A path that is not absolute is always one of them.
    pub missing: Vec<PathBuf>,
    /// When the last scan finished. `None` until one has.
    pub finished_at: Option<SystemTime>,
}

/// The music in folders on this computer.
///
/// A scan runs on a thread of its own and not among the runtime's blocking
/// tasks: a runtime waits for those when it is shut down, and quitting must
/// not wait for a slow disk. It also means that nothing here but the
/// [`Provider`] calls needs a runtime. Dropping this ends a scan that is
/// running.
#[derive(Debug)]
pub struct LocalFiles {
    shared: Arc<Shared>,
}

#[derive(Debug)]
struct Shared {
    id: ProviderId,
    cache: Option<PathBuf>,
    folders: Mutex<Given>,
    index: RwLock<Arc<Index>>,
    /// Every file that was read. Whoever holds this is the one scan there
    /// is.
    known: Mutex<Known>,
    /// The number of the latest scan that was asked for. One with an older
    /// number stops where it is.
    latest: AtomicU64,
    status: watch::Sender<ScanStatus>,
}

/// What the settings say.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Given {
    folders: Vec<PathBuf>,
    /// Whether the source is switched on, and the folders looked through.
    on: bool,
}

#[derive(Debug, Default)]
struct Known {
    /// Whether what was known from the last run was given out.
    shown: bool,
    /// `None` while all of it is in the cache: between two scans nobody
    /// needs it, and it is as large as half the catalogue made of it.
    records: Option<HashMap<PathBuf, Record>>,
}

impl LocalFiles {
    /// A provider with no folders yet.
    ///
    /// `cache_dir` is a folder of the provider's own, where it keeps what it
    /// read from one run to the next and the covers it takes out of files.
    /// It is made when it is needed. Without one, every start reads every
    /// file and only pictures beside the tracks are shown.
    pub fn new(cache_dir: Option<PathBuf>) -> Self {
        Self {
            shared: Arc::new(Shared {
                id: ProviderId::new(PROVIDER_ID).expect("static id is valid"),
                cache: cache_dir,
                folders: Mutex::default(),
                index: RwLock::default(),
                known: Mutex::default(),
                latest: AtomicU64::new(0),
                status: watch::Sender::new(ScanStatus::default()),
            }),
        }
    }

    /// Says which folders the music is in, and starts looking through them.
    /// Nothing happens when they are the ones it has already, so this can
    /// be called whenever the settings change.
    pub fn set_folders(&self, folders: Vec<PathBuf>) {
        self.given(Given { folders, on: true });
    }

    /// Says which folders are named while the source is switched off. No
    /// folder is looked through then, there is nothing to list, and a scan
    /// that runs is ended.
    ///
    /// A song outlives that in the queue and in a playlist. Asked for one,
    /// or for its album or artist, the provider answers from what it read
    /// while it was on, of the folders named here and no others.
    pub fn switch_off(&self, folders: Vec<PathBuf>) {
        self.given(Given { folders, on: false });
    }

    /// Takes up what the settings say, if that is anything new.
    fn given(&self, given: Given) {
        let looks = given.on && !given.folders.is_empty();
        let before = std::mem::replace(&mut *lock(&self.shared.folders), given.clone());
        // With nothing to look through there may be something to end, but
        // not at a start: nothing was given out yet.
        let ends = || self.status().scanning || self.shared.index().track_count() > 0;
        if before != given && (looks || ends()) {
            self.start(true);
        }
    }

    /// Looks through the folders again. Files that have not changed are not
    /// read again.
    pub fn rescan(&self) {
        self.start(false);
    }

    /// How far the provider has got.
    pub fn status(&self) -> ScanStatus {
        self.shared.status.borrow().clone()
    }

    /// The same, to be told whenever it changes: while a scan runs and,
    /// with `scanning` off, once what can be played is up to date.
    pub fn subscribe(&self) -> watch::Receiver<ScanStatus> {
        self.shared.status.subscribe()
    }

    /// Waits until no scan is running and says how the last one went.
    pub async fn scan_finished(&self) -> ScanStatus {
        let mut status = self.subscribe();
        match status.wait_for(|status| !status.scanning).await {
            Ok(status) => status.clone(),
            // The sender lives as long as `self` does.
            Err(_) => self.status(),
        }
    }

    fn start(&self, other_folders: bool) {
        let number = self.shared.latest.fetch_add(1, Ordering::SeqCst) + 1;
        // Before the thread runs, so that whoever waits right after this
        // waits for this scan.
        self.shared.status.send_modify(|status| {
            status.scanning = true;
            status.looked_at = 0;
        });
        let shared = Arc::clone(&self.shared);
        let started = std::thread::Builder::new()
            .name("azmusic-local-scan".into())
            .spawn(move || shared.scan(number, other_folders));
        if let Err(error) = started {
            tracing::warn!(%error, "the music folders cannot be looked through");
            self.shared.tell(number, |status| status.scanning = false);
        }
    }

    /// The index to list from: there is nothing to list while the source
    /// is off, whatever is known for the sake of a song.
    fn index(&self) -> Arc<Index> {
        if lock(&self.shared.folders).on {
            self.shared.index()
        } else {
            Arc::default()
        }
    }

    /// The index to look one thing up in: while the source is off, what it
    /// knew when it was on.
    async fn index_of_known(&self) -> Arc<Index> {
        let index = self.shared.index();
        if index.track_count() > 0 || lock(&self.shared.folders).on {
            return index;
        }
        let shared = Arc::clone(&self.shared);
        tokio::task::spawn_blocking(move || shared.recall())
            .await
            .unwrap_or(index)
    }
}

impl Drop for LocalFiles {
    fn drop(&mut self) {
        self.shared.latest.fetch_add(1, Ordering::SeqCst);
    }
}

impl Shared {
    fn index(&self) -> Arc<Index> {
        Arc::clone(&self.index.read().unwrap_or_else(PoisonError::into_inner))
    }

    fn is_latest(&self, number: u64) -> bool {
        self.latest.load(Ordering::SeqCst) == number
    }

    /// Changes the status, unless another scan was asked for meanwhile: it
    /// is then that one's to say.
    fn tell(&self, number: u64, change: impl FnOnce(&mut ScanStatus)) {
        self.status.send_if_modified(|status| {
            let latest = self.is_latest(number);
            if latest {
                change(status);
            }
            latest
        });
    }

    /// One scan, on its own thread.
    fn scan(&self, number: u64, other_folders: bool) {
        let mut known = lock(&self.known);
        let go_on = || self.is_latest(number);
        if !go_on() {
            return;
        }
        let Given { folders: given, on } = lock(&self.folders).clone();
        if given.is_empty() || !on {
            // What was read stays in the cache for when there is a folder
            // again, or a song is asked for with the source off.
            let unsaved = known.records.take().filter(|records| {
                let cache = self.cache.as_deref();
                on || !cache.is_some_and(|cache| cache::save(cache, records))
            });
            *known = Known {
                shown: false,
                records: unsaved.filter(|_| !on),
            };
            self.publish(std::iter::empty(), &[], &Folders::default(), None);
            self.tell(number, |status| {
                *status = ScanStatus {
                    finished_at: Some(SystemTime::now()),
                    ..ScanStatus::default()
                };
            });
            return;
        }
        let folders = Folders::find(&given);
        let mut art = self.cache.as_deref().map(Art::open);
        // What is still held here is not in the cache, or not all of it.
        let unsaved = known.records.is_some();
        let mut records = known.records.take().unwrap_or_else(|| {
            let cache = self.cache.as_deref();
            cache.map(cache::load).unwrap_or_default()
        });
        let mut early = None;
        if !std::mem::replace(&mut known.shown, true) || other_folders {
            // What is known already can be played before the walk is over,
            // and what is in a folder that was taken out is gone at once.
            let held = records.values().filter(|record| folders.hold(&record.path));
            early = Some(self.publish(held, &[], &folders, art.as_ref()));
        }

        let mut kept = Instant::now();
        let outcome = scan::scan(
            &folders,
            &mut records,
            art.as_mut(),
            &go_on,
            &|looked_at| self.tell(number, |status| status.looked_at = looked_at),
            &mut |records| {
                if kept.elapsed() > KEEP_EVERY
                    && let Some(cache) = &self.cache
                {
                    cache::save(cache, records);
                    kept = Instant::now();
                }
            },
        );
        let Some(outcome) = outcome else {
            known.records = Some(records);
            return;
        };

        let before = records.len();
        let found: HashSet<&PathBuf> = outcome.files.iter().collect();
        records.retain(|path, record| {
            found.contains(path)
                // Not music, and remembered as that while it is there.
                || (record.tags.is_none() && folders.hold(path) && path.exists())
                // A drive that is not plugged in comes back, and is not to
                // be read from one end to the other again when it does. Its
                // folder may be a link, which now leads nowhere, or be there
                // with nothing in it.
                || (!folders.missing.is_empty() && !folders.hold(path))
                || outcome.away.iter().any(|folder| path.starts_with(folder))
        });
        let changed = unsaved || outcome.changed || records.len() != before;
        // At most starts nothing changed, and what was given out early is all
        // there is.
        let given_out = early.filter(|tracks| {
            !changed
                && outcome.playlists.is_empty()
                && outcome.files.len() == *tracks
                && outcome.files.iter().all(|path| folders.hold(path))
        });
        let tracks = given_out.unwrap_or_else(|| {
            let records = outcome.files.iter().filter_map(|path| records.get(path));
            self.publish(records, &outcome.playlists, &folders, art.as_ref())
        });
        let saved = self
            .cache
            .as_deref()
            .is_some_and(|cache| !changed || cache::save(cache, &records));
        if let Some(art) = &mut art {
            let used = records
                .values()
                .filter_map(|record| match &record.inside {
                    Inside::Kept(name) => Some(name.as_str()),
                    Inside::NotLooked | Inside::Nothing => None,
                })
                .collect();
            art.keep_only(&used);
        }
        if !saved {
            known.records = Some(records);
        }
        tracing::info!(
            tracks,
            read = outcome.read,
            unreadable = outcome.unreadable,
            missing_folders = folders.missing.len(),
            "looked through the music folders"
        );
        self.tell(number, |status| {
            *status = ScanStatus {
                scanning: false,
                looked_at: outcome.files.len() + outcome.unreadable,
                tracks,
                read: outcome.read,
                unreadable: outcome.unreadable,
                missing: folders.missing,
                finished_at: Some(SystemTime::now()),
            };
        });
    }

    /// Takes up what was read while the source was on, now that it is off
    /// and one of its songs is asked for. No folder is looked through.
    fn recall(&self) -> Arc<Index> {
        let known = lock(&self.known);
        loop {
            let given = lock(&self.folders).clone();
            let index = self.index();
            // Another song was asked for first, or it is on again.
            if given.on || index.track_count() > 0 {
                return index;
            }
            let folders = Folders::find(&given.folders);
            let art = self.cache.as_deref().map(Art::open);
            let kept;
            let records = match &known.records {
                Some(records) => records,
                None => {
                    let cache = self.cache.as_deref();
                    kept = cache.map(cache::load).unwrap_or_default();
                    &kept
                }
            };
            let held = records.values().filter(|record| folders.hold(&record.path));
            let index = Index::build(&self.id, held, &[], &folders, art.as_ref());
            let current = lock(&self.folders);
            // Not where a folder was taken out meanwhile.
            if *current == given {
                let index = Arc::new(index);
                *self.index.write().unwrap_or_else(PoisonError::into_inner) = Arc::clone(&index);
                return index;
            }
        }
    }

    /// Puts a new index in the place of the old one and says how many
    /// tracks it has.
    fn publish<'a>(
        &self,
        records: impl Iterator<Item = &'a Record>,
        playlists: &[PlaylistFile],
        folders: &Folders,
        art: Option<&Art>,
    ) -> usize {
        let index = Index::build(&self.id, records, playlists, folders, art);
        let tracks = index.track_count();
        *self.index.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(index);
        self.status.send_modify(|status| status.tracks = tracks);
        tracks
    }
}

/// A lock whose holder panicked is taken all the same: everything behind
/// one here is replaced whole or can be read again from the disk.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn not_found(id: &impl std::fmt::Display) -> ProviderError {
    ProviderError::NotFound(id.to_string())
}

#[async_trait]
impl Provider for LocalFiles {
    fn id(&self) -> &ProviderId {
        &self.shared.id
    }

    fn display_name(&self) -> &str {
        "Local files"
    }

    fn kind(&self) -> SourceKind {
        SourceKind::Folder
    }

    fn plays_folders(&self) -> bool {
        true
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::none()
            .with(Capability::Home)
            .with(Capability::Search)
            .with(Capability::Catalog)
            .with(Capability::TrackInfo)
            .with(Capability::Library)
    }

    async fn playback(&self, track: &TrackId, _options: &ResolveOptions) -> Result<Playback> {
        // Only a file that was scanned is ever opened: the id is looked up,
        // never read as a path.
        let (path, duration, bitrate_kbps) = {
            let index = self.index_of_known().await;
            let song = index.song(track).ok_or_else(|| not_found(track))?;
            (song.path.clone(), song.track.duration, song.bitrate_kbps)
        };
        let url = file_url(&path)
            .ok_or_else(|| ProviderError::Unplayable("its path cannot be opened".into()))?;
        // It may have gone since the scan, which is better said in words
        // than left to the player. On a sleeping disk this takes seconds.
        let there = tokio::task::spawn_blocking(move || path.is_file()).await;
        if !there.unwrap_or(false) {
            return Err(ProviderError::Unplayable(
                "the file is no longer there".into(),
            ));
        }
        Ok(Playback::Stream(StreamDescriptor {
            bitrate_kbps,
            duration,
            ..StreamDescriptor::from_url(url)
        }))
    }

    async fn home(&self) -> Result<Page> {
        let day = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or(Duration::ZERO)
            .as_secs()
            / (24 * 60 * 60);
        Ok(self.index().home(day))
    }

    async fn search(&self, query: &SearchQuery) -> Result<SearchResults> {
        Ok(self.index().search(query))
    }

    async fn track(&self, id: &TrackId) -> Result<Track> {
        self.index_of_known()
            .await
            .song(id)
            .map(|song| song.track.clone())
            .ok_or_else(|| not_found(id))
    }

    async fn album(&self, id: &AlbumId) -> Result<(Album, Vec<Track>)> {
        let index = self.index_of_known().await;
        index.album(id).ok_or_else(|| not_found(id))
    }

    async fn artist(&self, id: &ArtistId) -> Result<(Artist, Page)> {
        let index = self.index_of_known().await;
        index.artist(id).ok_or_else(|| not_found(id))
    }

    async fn playlist(&self, id: &PlaylistId) -> Result<(Playlist, Vec<Track>)> {
        self.index().playlist(id).ok_or_else(|| not_found(id))
    }

    /// Everything in the folders. There are no likes and there is no
    /// history: those parts say which feature is missing.
    async fn library(&self, section: LibrarySection) -> Result<Vec<Item>> {
        let missing = match section {
            LibrarySection::Tracks => return Ok(self.index().all_tracks()),
            LibrarySection::Albums => return Ok(self.index().all_albums()),
            LibrarySection::Artists => return Ok(self.index().all_artists()),
            LibrarySection::Playlists => return Ok(self.index().all_playlists()),
            LibrarySection::Liked => Capability::Rating,
            LibrarySection::History => Capability::History,
            LibrarySection::Podcasts => Capability::Podcasts,
            LibrarySection::Uploads => Capability::Uploads,
        };
        Err(ProviderError::Unsupported(missing))
    }
}
