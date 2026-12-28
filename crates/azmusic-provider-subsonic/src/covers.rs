// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Covers, fetched here and handed out as files.
//!
//! The API gives a cover only to a request with the sign-in in its
//! address, and a cover's address travels: the window loads it, MPRIS
//! tells it to every program on the session bus, and a desktop may write
//! it to its log. So the address of a cover on the server never leaves
//! this crate. The picture is fetched while the page it is on is built,
//! kept in a folder only the user can read, and what the page gets is the
//! address of that file.
//!
//! A page does not wait for its pictures without end ([`MOST_WAIT`]), and
//! one that could not be had by then is left out: the next time the page
//! is built it goes on from there. One the server says it does not have is
//! not asked for again in this run, and one that went wrong in another way
//! not for a while ([`LET_BE_FOR`]). A cover is kept for a month and then
//! fetched afresh, since not every server gives a changed picture a new
//! id, and the folder is kept to [`MOST_KEPT`] by removing what was
//! fetched longest ago.

use std::collections::HashMap;
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use azmusic_provider::{ProviderError, Result};
use openssl::hash::{Hasher, MessageDigest};
use tokio::sync::Semaphore;
use tokio::task::{JoinSet, spawn_blocking};
use tokio::time::{Instant, timeout};
use url::Url;

use crate::api::{Http, Picture, Session, hex};
use crate::save::Cover;

/// How many covers are fetched at once. Navidrome refuses more than a few
/// and suggests this many.
const AT_ONCE: usize = 4;

/// How long a page waits for covers that are not at hand.
const MOST_WAIT: Duration = Duration::from_secs(4);

/// How long a song being saved waits for its cover. It has only this one
/// chance of having it.
const MOST_WAIT_TO_SAVE: Duration = Duration::from_secs(30);

/// How long a cover is good for.
const FRESH_FOR: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// The most the covers may take up, in bytes: some thousands of them.
const MOST_KEPT: u64 = 256 * 1024 * 1024;

/// How much may be added before the folder is looked over again.
const LOOK_AFTER: u64 = MOST_KEPT / 8;

/// How long a cover that could not be had, for a reason that may pass, is
/// not asked for again.
const LET_BE_FOR: Duration = Duration::from_secs(10 * 60);

/// How many covers are remembered as not to be asked for.
const MOST_ABSENT: usize = 4096;

/// How a kept picture's name can end.
const ENDINGS: [&str; 4] = ["jpg", "png", "webp", "avif"];

/// The provider's covers.
pub(crate) struct Covers {
    /// Where they are kept. With nowhere to keep them there are none.
    folder: Option<PathBuf>,
    turns: Arc<Semaphore>,
    absent: Mutex<Absent>,
    /// How much was added since the folder was looked over. It starts out
    /// as enough to look.
    added: AtomicU64,
}

/// The covers that are not to be asked for, by name.
#[derive(Default)]
struct Absent {
    /// Until when. Nothing for one the server says it does not have.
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

/// What came of asking for one cover.
struct Fetched {
    id: String,
    name: String,
    got: Got,
}

enum Got {
    /// Where it is now, and its size.
    File(PathBuf, u64),
    /// The server has no such picture.
    Nothing,
    /// Something else came, which may be another the next time.
    Trouble,
}

impl Covers {
    /// Covers kept in a folder of their own inside `cache`.
    pub(crate) fn new(cache: Option<PathBuf>) -> Self {
        Self {
            folder: cache.map(|cache| cache.join("covers")),
            turns: Arc::new(Semaphore::new(AT_ONCE)),
            absent: Mutex::default(),
            added: AtomicU64::new(LOOK_AFTER),
        }
    }

    fn absent(&self) -> MutexGuard<'_, Absent> {
        self.absent.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The `file://` address of each cover that can be had, by its id. The
    /// files are there when this returns. The ids are taken in the order
    /// they come in. Nothing here fails: a page without its pictures is
    /// still the page.
    pub(crate) async fn at_hand(
        &self,
        http: &Http,
        session: &Arc<Session>,
        ids: Vec<String>,
    ) -> HashMap<String, String> {
        self.files(http, session, ids, MOST_WAIT)
            .await
            .into_iter()
            .filter_map(|(id, file)| Some((id, Url::from_file_path(file).ok()?.into())))
            .collect()
    }

    /// One cover for a song that is being saved, with the ending its file
    /// gets. It comes from the file kept here, fetched now if need be.
    pub(crate) async fn to_save(
        &self,
        http: &Http,
        session: &Arc<Session>,
        id: String,
    ) -> Option<Cover> {
        let files = self.files(http, session, vec![id], MOST_WAIT_TO_SAVE).await;
        let file = files.into_values().next()?;
        let bytes = spawn_blocking(move || fs::read(file)).await.ok()?.ok()?;
        let ending = ending_of(&bytes)?;
        Some((bytes, ending))
    }

    /// The file of each cover that can be had within `wait`, by its id.
    async fn files(
        &self,
        http: &Http,
        session: &Arc<Session>,
        ids: Vec<String>,
        wait: Duration,
    ) -> HashMap<String, PathBuf> {
        let Some(folder) = self.folder.clone().filter(|_| !ids.is_empty()) else {
            return HashMap::new();
        };
        let named: Vec<(String, String)> = ids
            .into_iter()
            .filter_map(|id| Some((name_of(&session.base, &id)?, id)))
            .collect();
        let look_over = self.added.load(Ordering::Relaxed) >= LOOK_AFTER;
        if look_over {
            self.added.store(0, Ordering::Relaxed);
        }
        let looked = spawn_blocking({
            let folder = folder.clone();
            move || {
                if look_over {
                    keep_to(&folder, MOST_KEPT);
                }
                look(&folder, named)
            }
        })
        .await;
        let Ok((mut files, wanted)) = looked else {
            return HashMap::new();
        };

        let mut fetching = JoinSet::new();
        for (name, id) in wanted {
            if self.absent().has(&name, Instant::now()) {
                continue;
            }
            let (http, session) = (http.clone(), Arc::clone(session));
            let (folder, turns) = (folder.clone(), Arc::clone(&self.turns));
            let late = Fetched {
                id: id.clone(),
                name: name.clone(),
                got: Got::Trouble,
            };
            fetching.spawn(async move {
                let _turn = turns.acquire_owned().await;
                // A server may go and look for a picture on the internet.
                // One that takes most of the wait is let be, or a few of
                // them would have every turn at every visit, and what comes
                // after them on the page would never be asked for.
                timeout(wait * 3 / 4, fetch(&http, &session, folder, name, id))
                    .await
                    .unwrap_or(Ok(late))
            });
        }
        let deadline = Instant::now() + wait;
        // Leaving this drops what is still being fetched, which ends it.
        while let Ok(Some(done)) = tokio::time::timeout_at(deadline, fetching.join_next()).await {
            match done {
                Ok(Ok(Fetched { id, name, got })) => {
                    let now = Instant::now();
                    match got {
                        Got::File(file, size) => {
                            self.added.fetch_add(size, Ordering::Relaxed);
                            files.insert(id, file);
                        }
                        Got::Nothing => self.absent().note(name, None, now),
                        Got::Trouble => {
                            self.absent().note(name, Some(now + LET_BE_FOR), now);
                        }
                    }
                }
                // The server is away or has had enough: more of the same
                // would not help it.
                Ok(Err(error)) => {
                    tracing::debug!(%error, "stopped fetching covers for a page");
                    break;
                }
                Err(_) => {}
            }
        }
        files
    }
}

/// Fetches one cover and keeps it.
async fn fetch(
    http: &Http,
    session: &Session,
    folder: PathBuf,
    name: String,
    id: String,
) -> Result<Fetched> {
    let got = match http.picture(session, &id).await {
        Ok(Picture::Here(bytes)) => ending_of(&bytes)
            .map(|ending| (bytes, ending))
            .ok_or(Got::Trouble),
        Ok(Picture::None) => Err(Got::Nothing),
        // One that is too long. The others may be fine.
        Ok(Picture::Failed) | Err(ProviderError::Incompatible(_)) => Err(Got::Trouble),
        Err(error) => return Err(error),
    };
    let (bytes, ending) = match got {
        Ok(picture) => picture,
        Err(got) => return Ok(Fetched { id, name, got }),
    };
    let size = bytes.len() as u64;
    let file = format!("{name}.{ending}");
    let kept = spawn_blocking(move || keep(&folder, &file, &bytes)).await;
    match kept {
        Ok(Ok(path)) => Ok(Fetched {
            id,
            name,
            got: Got::File(path, size),
        }),
        Ok(Err(error)) => Err(ProviderError::Other(format!(
            "a cover could not be kept: {error}"
        ))),
        Err(_) => Err(ProviderError::Other("a cover could not be kept".into())),
    }
}

/// What a cover is kept as: a digest of the server and the cover's id. No
/// part of either is in it, so nothing a server sends is used as a path,
/// and nothing of the sign-in goes into it.
fn name_of(server: &Url, id: &str) -> Option<String> {
    let mut hasher = Hasher::new(MessageDigest::sha256()).ok()?;
    let server = server.as_str();
    // The length first, or the two could be cut elsewhere and still give
    // the same name.
    hasher.update(&(server.len() as u64).to_le_bytes()).ok()?;
    hasher.update(server.as_bytes()).ok()?;
    hasher.update(id.as_bytes()).ok()?;
    Some(hex(&hasher.finish().ok()?))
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
    } else if matches!(bytes.get(4..12), Some(b"ftypavif" | b"ftypavis")) {
        // Koel makes all of its covers these. Qt shows them where it has
        // the plugin for it, and nothing in their place where it has not.
        Some("avif")
    } else {
        None
    }
}

/// Which covers are kept, by id, and which are to be fetched, in order. An
/// old one is both: it does until there is a new one.
fn look(
    folder: &Path,
    named: Vec<(String, String)>,
) -> (HashMap<String, PathBuf>, Vec<(String, String)>) {
    let mut files = HashMap::new();
    let mut wanted = Vec::new();
    for (name, id) in named {
        let newest = ENDINGS
            .iter()
            .filter_map(|ending| {
                let path = folder.join(format!("{name}.{ending}"));
                let changed = fs::metadata(&path).ok()?.modified().ok()?;
                Some((changed, path))
            })
            .max();
        let fresh = newest.as_ref().is_some_and(|(changed, _)| {
            // One from the future is from before the clock was put right.
            changed.elapsed().is_ok_and(|age| age < FRESH_FOR)
        });
        if let Some((_, path)) = newest {
            files.insert(id.clone(), path);
        }
        if !fresh {
            wanted.push((name, id));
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
/// bytes, and what an earlier run left unfinished. Touches no file this
/// module could not have made.
fn keep_to(folder: &Path, most: u64) {
    let mut kept: Vec<(SystemTime, u64, PathBuf)> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name().into_string().ok()?;
            let about = entry.metadata().ok()?;
            let changed = about.modified().ok()?;
            let unfinished = name.strip_suffix(".part");
            if !is_cover_name(unfinished.unwrap_or(&name)) {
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
    let mut total = 0_u64;
    for (_, size, path) in kept {
        total = total.saturating_add(size);
        if total > most {
            let _ = fs::remove_file(path);
        }
    }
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

    fn server() -> Url {
        Url::parse("https://music.example").expect("an address")
    }

    #[test]
    fn a_name_is_a_digest_and_holds_nothing_of_the_id() {
        let name = name_of(&server(), "../../etc/passwd").expect("a name");
        assert_eq!(name.len(), 64);
        assert!(name.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(Some(name), name_of(&server(), "al-1"));
        let other = Url::parse("https://other.example").expect("an address");
        assert_ne!(name_of(&other, "al-1"), name_of(&server(), "al-1"));
    }

    #[test]
    fn what_is_absent_is_remembered_for_a_while_and_not_without_end() {
        let mut absent = Absent::default();
        let now = Instant::now();
        let later = now + LET_BE_FOR;
        absent.note("none".into(), None, now);
        absent.note("trouble".into(), Some(later), now);
        assert!(absent.has("none", now) && absent.has("trouble", now));
        assert!(absent.has("none", later) && !absent.has("trouble", later));
        assert!(!absent.has("another", now));

        // What has run out goes first, and then all of it.
        for number in 0..MOST_ABSENT - 1 {
            absent.note(number.to_string(), None, later);
        }
        assert_eq!(absent.names.len(), MOST_ABSENT);
        assert!(absent.has("none", later) && !absent.names.contains_key("trouble"));
        absent.note("one more".into(), None, later);
        assert!(absent.has("one more", later) && absent.names.len() <= MOST_ABSENT);
    }

    #[test]
    fn only_a_picture_is_taken_for_one() {
        assert_eq!(ending_of(b"\xff\xd8\xff\xe0rest"), Some("jpg"));
        assert_eq!(ending_of(b"\x89PNG\r\n\x1a\nrest"), Some("png"));
        assert_eq!(ending_of(b"RIFF\0\0\0\0WEBPrest"), Some("webp"));
        // How a cover from Koel 10.0.0 begins.
        let avif = b"\0\0\0\x20ftypavif\0\0\0\0avifmif1miafMA1B";
        assert_eq!(ending_of(avif), Some("avif"));
        for other in [
            &b""[..],
            b"\0\0\0\x20ftypM4A ",
            b"<svg>",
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
        keep_to(folder, 250);
        assert!(!old.exists() && !left.exists());
        assert!(newer.exists() && newest.exists() && stranger.exists());
        // A folder that is not there is no trouble.
        keep_to(&folder.join("nowhere"), 0);
    }

    #[test]
    fn an_old_cover_does_until_there_is_a_new_one() {
        let scratch = Scratch::new();
        let name = "e".repeat(64);
        let path = keep(scratch.path(), &format!("{name}.png"), b"old").expect("it is kept");
        let named = || vec![(name.clone(), "al-1".to_owned())];
        let (files, wanted) = look(scratch.path(), named());
        assert_eq!((files.get("al-1"), wanted.len()), (Some(&path), 0));
        let file = fs::File::options().write(true).open(&path).expect("there");
        file.set_modified(SystemTime::now() - 2 * FRESH_FOR)
            .expect("dated");
        let (files, wanted) = look(scratch.path(), named());
        assert_eq!((files.get("al-1"), wanted.len()), (Some(&path), 1));
    }
}
