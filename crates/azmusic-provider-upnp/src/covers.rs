// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Covers, fetched here and handed out as files.
//!
//! A media server's covers are at plain `http` addresses on the user's
//! network, and the window loads a picture only from an `https` address
//! or a file. So, as the Subsonic source does for a reason of its own,
//! a cover is fetched while the page it is on is built, kept in a folder
//! only the user can read, and what the page gets is the address of that
//! file. A cover's address has been held to the server's own number
//! before it gets here (`didl`); it is fetched like everything else of
//! the server's, with a time limit, a size limit and no redirect, and it
//! is kept only if it begins as a picture does.
//!
//! A page does not wait for its pictures without end ([`MOST_WAIT`]),
//! and no more than [`MOST_OF_PAGE`] are asked for at a time: what could
//! not be had is left out, and the next time the page is built it goes
//! on from there. One the server says it does not have is not asked for
//! again in this run, and one that went wrong in another way not for a
//! while ([`LET_BE_FOR`]). A cover is kept for a month and then fetched
//! afresh.
//! The folder is kept to [`MOST_KEPT`]: when it is nearly full, the next
//! page first has what was fetched longest ago removed, and a page whose
//! own covers would fill it gets no more of them. Nothing a server sends
//! is part of a file's name.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;
use tokio::task::{JoinSet, spawn_blocking};
use tokio::time::Instant;
use url::Url;

use crate::http::{Http, MOST_OF_PICTURE};

/// How many covers are fetched at once. A media server is often a small
/// box.
const AT_ONCE: usize = 4;

/// How long a page waits for covers that are not at hand.
const MOST_WAIT: Duration = Duration::from_secs(4);

/// How many covers one page asks for that are not at hand.
pub(crate) const MOST_OF_PAGE: usize = 200;

/// How long a cover is good for.
const FRESH_FOR: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// The most the covers may take up, in bytes.
const MOST_KEPT: u64 = 128 * 1024 * 1024;

/// How long a cover that could not be had, for a reason that may pass, is
/// not asked for again.
const LET_BE_FOR: Duration = Duration::from_secs(10 * 60);

/// How many covers are remembered as not to be asked for.
const MOST_ABSENT: usize = 4_096;

/// How a kept picture's name can end.
const ENDINGS: [&str; 3] = ["jpg", "png", "webp"];

/// The provider's covers.
pub(crate) struct Covers {
    /// Where they are kept. With nowhere to keep them there are none.
    folder: Option<PathBuf>,
    turns: Arc<Semaphore>,
    absent: Mutex<Absent>,
    room: Arc<Room>,
}

/// The covers that are not to be asked for, by name.
#[derive(Default)]
struct Absent {
    /// Until when. Nothing for one a server says it does not have.
    names: HashMap<String, Option<Instant>>,
}

impl Absent {
    fn has(&self, name: &str, now: Instant) -> bool {
        self.names
            .get(name)
            .is_some_and(|until| until.is_none_or(|until| now < until))
    }

    fn note(&mut self, name: String, until: Option<Instant>, now: Instant) {
        if self.names.len() >= MOST_ABSENT {
            self.names
                .retain(|_, until| until.is_none_or(|until| now < until));
        }
        // Beginning afresh costs no more than a request for each.
        if self.names.len() >= MOST_ABSENT {
            self.names.clear();
        }
        self.names.insert(name, until);
    }
}

/// How full the folder is, as far as is known without looking: what was
/// there when it was looked over last, and what was written since.
struct Room {
    most: u64,
    taken: Mutex<u64>,
}

impl Room {
    /// Full until the folder has been looked over.
    fn new(most: u64) -> Self {
        Self {
            most,
            taken: Mutex::new(most),
        }
    }

    fn taken(&self) -> MutexGuard<'_, u64> {
        self.taken.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether to look the folder over before more is put in it: there
    /// is little room left.
    fn is_scarce(&self) -> bool {
        *self.taken() >= self.most - self.most / 16
    }

    /// Looks the folder over and makes room in it.
    fn look_over(&self, folder: &Path) {
        let before = *self.taken();
        // Some room to spare, or the folder would be looked over again
        // for every few covers.
        let kept = keep_to(folder, self.most - self.most / 8);
        let mut taken = self.taken();
        // What another page has written meanwhile may have been counted
        // or not. It is taken to be more.
        *taken = taken.saturating_sub(before).saturating_add(kept);
    }

    /// Takes room for a cover, if there is enough.
    fn take(&self, size: u64) -> bool {
        let mut taken = self.taken();
        let then = taken.saturating_add(size);
        let fits = then <= self.most;
        // Full, where it does not fit, so that the next page makes some.
        *taken = if fits { then } else { self.most.max(*taken) };
        fits
    }

    /// Gives back what was taken for a cover that was not kept after all.
    fn give_back(&self, size: u64) {
        let mut taken = self.taken();
        *taken = taken.saturating_sub(size);
    }
}

/// What came of asking for one cover.
struct Fetched {
    address: String,
    name: String,
    got: Got,
}

enum Got {
    /// Where it is now.
    File(PathBuf),
    /// The server has no such picture.
    Nothing,
    /// Something else came, which may be another the next time.
    Trouble,
}

impl Covers {
    /// Covers kept in a folder of their own inside `cache`.
    pub(crate) fn new(cache: Option<PathBuf>) -> Self {
        Self::holding(cache, MOST_KEPT)
    }

    /// The same, of `most` bytes in all.
    pub(crate) fn holding(cache: Option<PathBuf>, most: u64) -> Self {
        Self {
            folder: cache.map(|cache| cache.join("covers")),
            turns: Arc::new(Semaphore::new(AT_ONCE)),
            absent: Mutex::default(),
            room: Arc::new(Room::new(most)),
        }
    }

    fn absent(&self) -> MutexGuard<'_, Absent> {
        self.absent.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The `file://` address of each cover that can be had, by the
    /// address the server gave it. The files are there when this returns.
    /// Nothing here fails: a page without its pictures is still the page.
    pub(crate) async fn at_hand(
        &self,
        http: &Http,
        udn: &str,
        addresses: Vec<Url>,
    ) -> HashMap<String, String> {
        let Some(folder) = self.folder.clone().filter(|_| !addresses.is_empty()) else {
            return HashMap::new();
        };
        let mut seen = HashSet::new();
        let named: Vec<(String, Url)> = addresses
            .into_iter()
            .filter(|address| seen.insert(address.to_string()))
            .map(|address| (name_of(udn, address.as_str()), address))
            .collect();
        let looked = spawn_blocking({
            let (folder, room) = (folder.clone(), Arc::clone(&self.room));
            move || {
                if room.is_scarce() {
                    room.look_over(&folder);
                }
                look(&folder, named)
            }
        })
        .await;
        let Ok((mut files, wanted)) = looked else {
            return HashMap::new();
        };

        let mut fetching = JoinSet::new();
        for (name, address) in wanted.into_iter().take(MOST_OF_PAGE) {
            if self.absent().has(&name, Instant::now()) {
                continue;
            }
            let (http, folder) = (http.clone(), folder.clone());
            let (turns, room) = (Arc::clone(&self.turns), Arc::clone(&self.room));
            fetching.spawn(async move {
                let _turn = turns.acquire_owned().await;
                fetch(&http, folder, &room, name, address).await
            });
        }
        let deadline = Instant::now() + MOST_WAIT;
        // Leaving this drops what is still being fetched, which ends it.
        while let Ok(Some(done)) = tokio::time::timeout_at(deadline, fetching.join_next()).await {
            match done {
                Ok(Some(Fetched { address, name, got })) => {
                    let now = Instant::now();
                    match got {
                        Got::File(file) => {
                            files.insert(address, file);
                        }
                        Got::Nothing => self.absent().note(name, None, now),
                        Got::Trouble => {
                            self.absent().note(name, Some(now + LET_BE_FOR), now);
                        }
                    }
                }
                // The server is away, or the folder is full: more of the
                // same would not help. What has come by now is still
                // taken.
                Ok(None) => fetching.abort_all(),
                Err(_) => {}
            }
        }
        files
            .into_iter()
            .filter_map(|(address, file)| Some((address, Url::from_file_path(file).ok()?.into())))
            .collect()
    }
}

/// Fetches one cover and keeps it. `None` when the server could not be
/// asked at all, or there is no room left to keep it.
async fn fetch(
    http: &Http,
    folder: PathBuf,
    room: &Room,
    name: String,
    address: Url,
) -> Option<Fetched> {
    let shown = address.to_string();
    let picture = match http.get(address, MOST_OF_PICTURE).await {
        Ok(got) => match got.status.as_u16() {
            200 => ending_of(&got.body)
                .map(|ending| (got.body, ending))
                .ok_or(Got::Trouble),
            404 | 410 => Err(Got::Nothing),
            _ => Err(Got::Trouble),
        },
        // One that is too long. The others may be fine.
        Err(azmusic_provider::ProviderError::Incompatible(_)) => Err(Got::Trouble),
        Err(error) => {
            tracing::debug!(%error, "stopped fetching covers for a page");
            return None;
        }
    };
    let (bytes, ending) = match picture {
        Ok(picture) => picture,
        Err(got) => {
            return Some(Fetched {
                address: shown,
                name,
                got,
            });
        }
    };
    let size = bytes.len() as u64;
    if !room.take(size) {
        tracing::debug!("the folder for covers is full: a page goes without the rest");
        return None;
    }
    let file = format!("{name}.{ending}");
    match spawn_blocking(move || keep(&folder, &file, &bytes)).await {
        Ok(Ok(path)) => Some(Fetched {
            address: shown,
            name,
            got: Got::File(path),
        }),
        // Nowhere to keep it now; asked for again another time.
        _ => {
            room.give_back(size);
            None
        }
    }
}

/// What a cover is kept as: a digest of the server's id and the cover's
/// address. No part of either is in it, so nothing a server sends is
/// used as a path.
fn name_of(udn: &str, address: &str) -> String {
    let mut digest = Sha256::new();
    digest.update((udn.len() as u64).to_le_bytes());
    digest.update(udn.as_bytes());
    digest.update(address.as_bytes());
    digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// What kind of picture this is, by how it begins. `None` for anything
/// else, whatever the server called it.
fn ending_of(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\xff\xd8\xff") {
        Some("jpg")
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("webp")
    } else {
        None
    }
}

/// Which covers are kept, by address, and which are to be fetched, in
/// order. An old one is both: it does until there is a new one.
fn look(
    folder: &Path,
    named: Vec<(String, Url)>,
) -> (HashMap<String, PathBuf>, Vec<(String, Url)>) {
    let mut files = HashMap::new();
    let mut wanted = Vec::new();
    for (name, address) in named {
        let newest = ENDINGS
            .iter()
            .filter_map(|ending| {
                let path = folder.join(format!("{name}.{ending}"));
                let about = fs::symlink_metadata(&path).ok()?;
                // Only a file this module could have written.
                if !about.is_file() {
                    return None;
                }
                Some((about.modified().ok()?, path))
            })
            .max();
        let fresh = newest.as_ref().is_some_and(|(changed, _)| {
            // One from the future is from before the clock was put right.
            changed.elapsed().is_ok_and(|age| age < FRESH_FOR)
        });
        if let Some((_, path)) = newest {
            files.insert(address.to_string(), path);
        }
        if !fresh {
            wanted.push((name, address));
        }
    }
    (files, wanted)
}

/// Writes a picture whole or not at all, for the user alone.
fn keep(folder: &Path, name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    static WRITTEN: AtomicU64 = AtomicU64::new(0);
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)?;
    // One that was there already may have been open to others.
    fs::set_permissions(folder, fs::Permissions::from_mode(0o700))?;
    let unfinished = folder.join(format!(
        "{name}.{}-{}.part",
        std::process::id(),
        WRITTEN.fetch_add(1, Ordering::Relaxed)
    ));
    let path = folder.join(name);
    let result = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&unfinished)
        .and_then(|mut file| file.write_all(bytes))
        .and_then(|()| fs::rename(&unfinished, &path));
    if result.is_err() {
        // What is left of it is of no use, and there may be nothing left.
        let _ = fs::remove_file(&unfinished);
    }
    result.map(|()| path)
}

/// Removes the covers fetched longest ago until the rest fit in `most`
/// bytes, and what an earlier run left unfinished, and says how much is
/// left. Touches no file this module could not have made.
fn keep_to(folder: &Path, most: u64) -> u64 {
    let mut kept: Vec<(SystemTime, u64, PathBuf)> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name().into_string().ok()?;
            let about = entry.metadata().ok()?;
            let changed = about.modified().ok()?;
            let unfinished = name.strip_suffix(".part");
            if !about.is_file() || !is_cover_name(unfinished.unwrap_or(&name)) {
                return None;
            }
            if unfinished.is_some() {
                // One of another azmusic's may be on its way.
                if changed.elapsed().is_ok_and(|age| age > MOST_WAIT * 100) {
                    let _ = fs::remove_file(entry.path());
                }
                return None;
            }
            Some((changed, about.len(), entry.path()))
        })
        .collect();
    kept.sort_unstable_by(|a, b| b.cmp(a));
    let (mut total, mut left) = (0_u64, 0_u64);
    for (_, size, path) in kept {
        total = total.saturating_add(size);
        if total <= most || fs::remove_file(path).is_err() {
            left = left.saturating_add(size);
        }
    }
    left
}

/// Whether a name is one [`name_of`] gave, whatever its ending.
fn is_cover_name(name: &str) -> bool {
    name.split_once('.').is_some_and(|(stem, ending)| {
        stem.len() == 64
            && stem.bytes().all(|b| b.is_ascii_hexdigit())
            && ENDINGS.contains(&ending.split('.').next().unwrap_or_default())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Scratch;

    const UDN: &str = "uuid:4d696e69-444c-164e-9d41-000000000001";

    #[test]
    fn a_name_is_a_digest_and_holds_nothing_of_the_address() {
        let name = name_of(UDN, "http://192.168.1.20:8200/../../etc/passwd");
        assert_eq!(name.len(), 64);
        assert!(name.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(is_cover_name(&format!("{name}.jpg")));
        assert_ne!(
            name,
            name_of(UDN, "http://192.168.1.20:8200/AlbumArt/1.jpg")
        );
        assert_ne!(
            name_of("uuid:other", "http://192.168.1.20:8200/AlbumArt/1.jpg"),
            name_of(UDN, "http://192.168.1.20:8200/AlbumArt/1.jpg")
        );
    }

    #[test]
    fn only_a_picture_is_taken_for_one() {
        assert_eq!(ending_of(b"\xff\xd8\xff\xe0rest"), Some("jpg"));
        assert_eq!(ending_of(b"\x89PNG\r\n\x1a\nrest"), Some("png"));
        assert_eq!(ending_of(b"RIFF\0\0\0\0WEBPrest"), Some("webp"));
        for other in [
            &b""[..],
            b"<svg onload=\"x\">",
            b"<html>",
            b"{\"a\":1}",
            b"RIFF\0\0\0\0WAVE",
        ] {
            assert_eq!(ending_of(other), None);
        }
    }

    #[test]
    fn the_folder_and_what_is_in_it_are_the_users_alone() {
        let scratch = Scratch::new();
        let folder = scratch.path().join("deep/covers");
        fs::create_dir_all(&folder).expect("a folder");
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).expect("opened up");
        let path = keep(&folder, "a.jpg", b"picture").expect("it is kept");
        let mode = |path: &Path| fs::metadata(path).expect("there").permissions().mode() & 0o777;
        assert_eq!((mode(&folder), mode(&path)), (0o700, 0o600));
        // Nothing unfinished is left lying about.
        assert_eq!(fs::read_dir(&folder).expect("a folder").count(), 1);
    }

    #[test]
    fn the_folder_is_kept_to_its_size_the_oldest_going_first() {
        let scratch = Scratch::new();
        let folder = scratch.path();
        let now = SystemTime::now();
        let write = |name: String, days: u64| {
            let path = keep(folder, &name, &[0; 100]).expect("it is kept");
            let then = now - Duration::from_secs(days * 24 * 60 * 60);
            let file = fs::File::options().write(true).open(&path).expect("there");
            file.set_modified(then).expect("dated");
            path
        };
        let cover = |digit: &str| format!("{}.jpg", digit.repeat(64));
        let (old, newer, newest) = (
            write(cover("a"), 9),
            write(cover("b"), 5),
            write(cover("c"), 1),
        );
        let left = write(format!("{}.png.1-1.part", "d".repeat(64)), 2);
        let stranger = write("notes.txt".into(), 90);
        assert_eq!(keep_to(folder, 250), 200);
        assert!(!old.exists() && !left.exists());
        assert!(newer.exists() && newest.exists() && stranger.exists());
        // A folder that is not there is no trouble.
        assert_eq!(keep_to(&folder.join("nowhere"), 0), 0);
    }

    #[test]
    fn an_old_cover_does_until_there_is_a_new_one() {
        let scratch = Scratch::new();
        let name = "e".repeat(64);
        let address = Url::parse("http://192.168.1.20:8200/AlbumArt/1.jpg").expect("an address");
        let path = keep(scratch.path(), &format!("{name}.png"), b"old").expect("it is kept");
        let named = || vec![(name.clone(), address.clone())];
        let (files, wanted) = look(scratch.path(), named());
        assert_eq!(
            (files.get(address.as_str()), wanted.len()),
            (Some(&path), 0)
        );
        let file = fs::File::options().write(true).open(&path).expect("there");
        file.set_modified(SystemTime::now() - 2 * FRESH_FOR)
            .expect("dated");
        let (files, wanted) = look(scratch.path(), named());
        assert_eq!(
            (files.get(address.as_str()), wanted.len()),
            (Some(&path), 1)
        );
    }

    #[test]
    fn a_link_where_a_cover_would_be_is_not_handed_out() {
        let scratch = Scratch::new();
        let name = "f".repeat(64);
        let address = Url::parse("http://192.168.1.20:8200/AlbumArt/2.jpg").expect("an address");
        std::os::unix::fs::symlink("/etc/hostname", scratch.path().join(format!("{name}.jpg")))
            .expect("a link");
        let (files, wanted) = look(scratch.path(), vec![(name, address)]);
        assert!(files.is_empty());
        assert_eq!(wanted.len(), 1);
    }
}
