// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Walking the folders and reading what is new in them.
//!
//! Every path here is a real one, with no symbolic link left in it. A file
//! that can be reached in several ways, through a link or through two
//! folders one of which is inside the other, is then one file with one id,
//! and a link that leads back to where the walk has been ends there.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read as _};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use url::Url;

use crate::cache::Art;
use crate::tags::{self, Tags, Unreadable, has_ending, is_audio};
use crate::text::clean;

/// The names a cover goes by beside the tracks, the likeliest first.
const COVER_NAMES: [&str; 5] = ["cover", "folder", "front", "album", "albumart"];
const COVER_ENDINGS: [&str; 3] = ["jpg", "jpeg", "png"];
const PLAYLIST_ENDINGS: [&str; 2] = ["m3u", "m3u8"];

/// As much of a playlist file as is read. Lists of tens of thousands of
/// tracks fit.
const LONGEST_PLAYLIST: u64 = 8 * 1024 * 1024;

/// How many files go by between two reports of how far a scan is.
const REPORT_EVERY: usize = 50;

/// What tells that a file has not changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Stamp {
    size: u64,
    pub(crate) seconds: i64,
    nanoseconds: i64,
}

impl Stamp {
    fn of(metadata: &fs::Metadata) -> Self {
        Self {
            size: metadata.size(),
            seconds: metadata.mtime(),
            nanoseconds: metadata.mtime_nsec(),
        }
    }
}

/// Whether there is a cover inside a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Inside {
    /// Nobody looked: there was a cover beside the file, or nowhere to
    /// keep one from inside it.
    NotLooked,
    /// There is none.
    Nothing,
    /// There is, kept under this name.
    Kept(String),
}

/// One file that was read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Record {
    pub(crate) path: PathBuf,
    pub(crate) stamp: Stamp,
    /// `None` for a file that turned out not to be music. It is remembered
    /// so that it is not read again at every scan.
    pub(crate) tags: Option<Tags>,
    /// The picture beside the file.
    pub(crate) cover: Option<PathBuf>,
    pub(crate) inside: Inside,
}

/// A playlist file and those of its tracks that are in the folders.
#[derive(Debug)]
pub(crate) struct PlaylistFile {
    pub(crate) path: PathBuf,
    pub(crate) title: Option<String>,
    pub(crate) tracks: Vec<PathBuf>,
}

/// The folders to look through, as they are on the disk right now.
#[derive(Debug, Default)]
pub(crate) struct Folders {
    /// The real paths of those that can be read.
    pub(crate) there: Vec<PathBuf>,
    /// Those that cannot, as they were given.
    pub(crate) missing: Vec<PathBuf>,
}

impl Folders {
    pub(crate) fn find(given: &[PathBuf]) -> Self {
        let mut folders = Self::default();
        for folder in given {
            // A path that is not absolute would mean another folder with
            // each place azmusic is started from.
            let real = Some(folder)
                .filter(|folder| folder.is_absolute())
                .and_then(|folder| fs::canonicalize(folder).ok())
                .filter(|real| fs::read_dir(real).is_ok());
            match real {
                Some(real) if folders.there.contains(&real) => {}
                Some(real) => folders.there.push(real),
                None => folders.missing.push(folder.clone()),
            }
        }
        folders
    }

    /// Whether a real path is inside one of the folders.
    pub(crate) fn hold(&self, path: &Path) -> bool {
        self.there.iter().any(|folder| path.starts_with(folder))
    }
}

/// A music file the walk came by.
#[derive(Debug)]
struct Found {
    path: PathBuf,
    stamp: Stamp,
    cover: Option<PathBuf>,
}

/// Everything the walk came by.
#[derive(Debug, Default)]
struct Walk {
    files: Vec<Found>,
    playlists: Vec<PathBuf>,
    /// Folders inside the folders that could not be read.
    closed: usize,
    /// Those, and the ones with nothing in them.
    away: Vec<PathBuf>,
}

/// What a finished scan found.
#[derive(Debug)]
pub(crate) struct Outcome {
    /// The music files, by path. Each has a record.
    pub(crate) files: Vec<PathBuf>,
    pub(crate) playlists: Vec<PlaylistFile>,
    /// How many files were read, the others being unchanged.
    pub(crate) read: usize,
    /// Whether anything in `known` is not as it was.
    pub(crate) changed: bool,
    /// How many files and folders could not be read or were not music.
    pub(crate) unreadable: usize,
    /// Folders that could not be read or had nothing at all in them. What
    /// was known of files in there says nothing about where those are now.
    pub(crate) away: Vec<PathBuf>,
}

/// Looks through the folders and brings `known` up to date. `None` when
/// `go_on` said to stop, in which case what was read until then is in
/// `known` for the next scan.
///
/// `keep` gets `known` after each file that was read.
pub(crate) fn scan(
    folders: &Folders,
    known: &mut HashMap<PathBuf, Record>,
    mut art: Option<&mut Art>,
    go_on: &dyn Fn() -> bool,
    report: &dyn Fn(usize),
    keep: &mut dyn FnMut(&HashMap<PathBuf, Record>),
) -> Option<Outcome> {
    let walk = walk(folders, go_on)?;
    let mut outcome = Outcome {
        files: Vec::with_capacity(walk.files.len()),
        playlists: Vec::new(),
        read: 0,
        changed: false,
        unreadable: walk.closed,
        away: walk.away,
    };
    for (at, found) in walk.files.into_iter().enumerate() {
        if !go_on() {
            return None;
        }
        if at % REPORT_EVERY == 0 {
            report(at);
        }
        if let Some(record) = known.get_mut(&found.path)
            && is_up_to_date(record, &found, art.as_deref())
        {
            outcome.changed |= record.cover != found.cover;
            record.cover = found.cover;
        } else {
            outcome.read += 1;
            match read(&found, art.as_deref_mut()) {
                Ok(record) => {
                    outcome.changed = true;
                    known.insert(found.path.clone(), record);
                    keep(known);
                }
                Err(error) => {
                    // At debug, since the path says a good deal about the
                    // user and the log is what goes into bug reports.
                    tracing::debug!(path = %found.path.display(), %error, "a file cannot be read");
                    outcome.changed |= known.remove(&found.path).is_some();
                    outcome.unreadable += 1;
                    continue;
                }
            }
        }
        if known
            .get(&found.path)
            .is_some_and(|record| record.tags.is_some())
        {
            outcome.files.push(found.path);
        } else {
            tracing::debug!(path = %found.path.display(), "a file is not music");
            outcome.unreadable += 1;
        }
    }

    let tracks: HashSet<&Path> = outcome.files.iter().map(PathBuf::as_path).collect();
    for path in walk.playlists {
        if !go_on() {
            return None;
        }
        match read_playlist(&path, &tracks) {
            Ok(playlist) if playlist.tracks.is_empty() => {}
            Ok(playlist) => outcome.playlists.push(playlist),
            Err(error) => {
                tracing::debug!(path = %path.display(), %error, "a playlist cannot be read");
                outcome.unreadable += 1;
            }
        }
    }
    Some(outcome)
}

fn is_up_to_date(record: &Record, found: &Found, art: Option<&Art>) -> bool {
    record.stamp == found.stamp
        && match (&record.inside, art) {
            // Nothing from inside is wanted, or nothing could be kept.
            _ if found.cover.is_some() || record.tags.is_none() => true,
            (_, None) | (Inside::Nothing, _) => true,
            (Inside::NotLooked, Some(_)) => false,
            // The cache may have been emptied.
            (Inside::Kept(name), Some(art)) => art.has(name),
        }
}

fn read(found: &Found, art: Option<&mut Art>) -> io::Result<Record> {
    let art = art.filter(|_| found.cover.is_none());
    let (tags, inside) = match tags::read(&found.path, art.is_some()) {
        Ok((tags, picture)) => {
            let inside = match (picture, art) {
                (_, None) => Inside::NotLooked,
                (None, Some(_)) => Inside::Nothing,
                (Some(picture), Some(art)) => {
                    art.keep(&picture).map_or(Inside::NotLooked, Inside::Kept)
                }
            };
            (Some(tags), inside)
        }
        Err(Unreadable::NotMusic) => (None, Inside::NotLooked),
        Err(Unreadable::Io(error)) => return Err(error),
    };
    Ok(Record {
        path: found.path.clone(),
        stamp: found.stamp,
        tags,
        cover: found.cover.clone(),
        inside,
    })
}

fn walk(folders: &Folders, go_on: &dyn Fn() -> bool) -> Option<Walk> {
    let mut walk = Walk::default();
    let mut been: HashSet<PathBuf> = HashSet::new();
    let mut files: HashSet<PathBuf> = HashSet::new();
    // The folders still to look through, each with the cover of the one
    // above it.
    let mut ahead: Vec<(PathBuf, Option<PathBuf>)> = folders
        .there
        .iter()
        .map(|folder| (folder.clone(), None))
        .collect();
    while let Some((folder, cover_above)) = ahead.pop() {
        if !go_on() {
            return None;
        }
        if !been.insert(folder.clone()) {
            continue;
        }
        let Ok(entries) = fs::read_dir(&folder) else {
            walk.closed += 1;
            walk.away.push(folder);
            continue;
        };
        let mut entries = entries.flatten().peekable();
        if entries.peek().is_none() {
            walk.away.push(folder);
            continue;
        }
        let mut inside = Vec::new();
        let mut found = Vec::new();
        let mut covers = Vec::new();
        for entry in entries {
            let name = PathBuf::from(entry.file_name());
            if is_hidden(name.as_os_str()) {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                inside.push(entry.path());
                continue;
            }
            // A link may lead to a folder, whatever it is called.
            let cover_rank = cover_rank(&name);
            let is_playlist = has_ending(&name, &PLAYLIST_ENDINGS);
            let wanted = is_audio(&name) || is_playlist || cover_rank.is_some();
            if !wanted && !kind.is_symlink() {
                continue;
            }
            let Some((path, metadata)) = real_file(&entry.path(), kind.is_symlink()) else {
                continue;
            };
            if metadata.is_dir() {
                inside.push(path);
            } else if !wanted || !metadata.is_file() {
                // Not a file one could read: opening a pipe that is called
                // like a song would wait for ever.
            } else if is_audio(&name) {
                if files.insert(path.clone()) {
                    found.push((path, Stamp::of(&metadata)));
                }
            } else if is_playlist {
                walk.playlists.push(path);
            } else if let Some(rank) = cover_rank
                // The picture's address goes to the interface, so it must
                // really be in the user's folders and not be a link to
                // somewhere else. Qt only opens names that are UTF-8.
                && folders.hold(&path)
                && path.to_str().is_some()
            {
                covers.push((rank, path));
            }
        }
        // One disc of an album has its cover in the folder above.
        let cover = covers
            .into_iter()
            .min()
            .map(|(_, path)| path)
            .or_else(|| cover_above.filter(|_| disc_of(&folder).is_some()));
        walk.files
            .extend(found.into_iter().map(|(path, stamp)| Found {
                path,
                stamp,
                cover: cover.clone(),
            }));
        ahead.extend(inside.into_iter().map(|folder| (folder, cover.clone())));
    }
    // The order folders are listed in is the file system's own.
    walk.files.sort_by(|a, b| a.path.cmp(&b.path));
    walk.playlists.sort();
    walk.playlists.dedup();
    Some(walk)
}

fn real_file(path: &Path, link: bool) -> Option<(PathBuf, fs::Metadata)> {
    let real = if link {
        fs::canonicalize(path).ok()?
    } else {
        path.to_owned()
    };
    let metadata = fs::metadata(&real).ok()?;
    Some((real, metadata))
}

/// Whether a name is one programs hide: the wastebasket's, a synchroniser's
/// or the `._` files macOS leaves. A name that starts with dots because the
/// title does, as in `...and Justice`, is not.
fn is_hidden(name: &OsStr) -> bool {
    let name = name.as_bytes();
    name.starts_with(b".") && !name.starts_with(b"..")
}

fn cover_rank(name: &Path) -> Option<usize> {
    let stem = name.file_stem()?.to_str()?;
    let rank = COVER_NAMES
        .iter()
        .position(|cover| cover.eq_ignore_ascii_case(stem))?;
    has_ending(name, &COVER_ENDINGS).then_some(rank)
}

/// Which disc of an album a folder is, if it is one, as `CD1` or `Disc 2`.
pub(crate) fn disc_of(folder: &Path) -> Option<u32> {
    let name = folder.file_name()?.to_str()?.to_ascii_lowercase();
    ["cd", "disc", "disk"].iter().find_map(|word| {
        let number = name.strip_prefix(word)?;
        let number = number.trim_start_matches([' ', '-', '_', '.']);
        // `parse` would take a plus sign too.
        let digits = number.bytes().all(|b| b.is_ascii_digit());
        digits.then(|| number.parse().ok())?
    })
}

fn read_playlist(path: &Path, tracks: &HashSet<&Path>) -> io::Result<PlaylistFile> {
    let mut text = Vec::new();
    fs::File::open(path)?
        .take(LONGEST_PLAYLIST)
        .read_to_end(&mut text)?;
    let folder = path.parent().unwrap_or(path);
    let text = text.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&text);
    let mut playlist = PlaylistFile {
        path: path.to_owned(),
        title: None,
        tracks: Vec::new(),
    };
    for line in text.split(|b| *b == b'\n') {
        let line = line.trim_ascii();
        if let Some(title) = line.strip_prefix(b"#PLAYLIST:") {
            playlist.title = match std::str::from_utf8(title) {
                Ok(title) => clean(title),
                Err(_) => clean(&from_windows(title)),
            };
        } else if !line.is_empty()
            && !line.starts_with(b"#")
            && let Some(track) = entry_in(folder, line, tracks).or_else(|| {
                // A name on the disk need not be UTF-8 either, so this is
                // only tried after the bytes as they are.
                std::str::from_utf8(line).is_err().then_some(())?;
                entry_in(folder, from_windows(line).as_bytes(), tracks)
            })
        {
            playlist.tracks.push(track);
        }
    }
    Ok(playlist)
}

/// What a line says in Windows-1252, the encoding an `.m3u` that is not
/// UTF-8 is in as a rule.
fn from_windows(line: &[u8]) -> String {
    // The rest is where Unicode has it. Five of these mean nothing.
    const FROM_80_TO_9F: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž',
        '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}',
        'ž', 'Ÿ',
    ];
    line.iter()
        .map(|byte| match byte {
            0x80..=0x9f => FROM_80_TO_9F[usize::from(byte - 0x80)],
            _ => char::from(*byte),
        })
        .collect()
}

/// The track a line of a playlist names, if it is one of the scanned ones.
/// Whatever else the line may name is not opened and not mentioned.
fn entry_in(folder: &Path, line: &[u8], tracks: &HashSet<&Path>) -> Option<PathBuf> {
    let look = |entry: &Path| {
        let real = fs::canonicalize(folder.join(entry)).ok()?;
        tracks.contains(real.as_path()).then_some(real)
    };
    if line.starts_with(b"file://") {
        let address = Url::parse(std::str::from_utf8(line).ok()?).ok()?;
        return look(&address.to_file_path().ok()?);
    }
    look(Path::new(OsStr::from_bytes(line))).or_else(|| {
        // Written by a program on Windows.
        let slashes: Vec<u8> = line
            .iter()
            .map(|b| if *b == b'\\' { b'/' } else { *b })
            .collect();
        look(Path::new(OsStr::from_bytes(&slashes)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A slow disk takes longer than some leave azmusic open.
    #[test]
    fn a_scan_that_is_cut_short_leaves_what_it_read_behind() {
        let folder = std::env::temp_dir().join(format!("azmusic-cut-{}", std::process::id()));
        let music = folder.join("music");
        fs::create_dir_all(&music).unwrap();
        for name in ["a.mp3", "b.mp3", "c.mp3"] {
            fs::write(music.join(name), "not music, and noted as that").unwrap();
        }
        let folders = Folders::find(&[music]);
        let left = std::cell::Cell::new(2);
        let go_on = || left.get() > 0;
        let mut known = HashMap::new();
        let cut = scan(
            &folders,
            &mut known,
            None,
            &go_on,
            &|_| {},
            &mut |records| {
                crate::cache::save(&folder, records);
                left.set(left.get() - 1);
            },
        );
        assert!(cut.is_none());
        let mut known = crate::cache::load(&folder);
        let whole = scan(&folders, &mut known, None, &|| true, &|_| {}, &mut |_| {});
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(whole.unwrap().read, 1);
    }

    #[test]
    fn hidden_names_are_told_from_titles_that_start_with_dots() {
        for hidden in [".Trash-1000", "._01 Song.mp3", ".stfolder"] {
            assert!(is_hidden(OsStr::new(hidden)), "{hidden}");
        }
        for shown in ["...And So On", "..txt", "Song.mp3"] {
            assert!(!is_hidden(OsStr::new(shown)), "{shown}");
        }
    }

    #[test]
    fn a_disc_folder_is_a_word_and_a_number() {
        for (disc, number) in [("CD1", 1), ("cd 2", 2), ("Disc-03", 3), ("disk_1", 1)] {
            assert_eq!(disc_of(Path::new(disc)), Some(number), "{disc}");
        }
        for other in ["CD", "Discovery", "cd1 extra", "Disc One", "cd +1", "/"] {
            assert_eq!(disc_of(Path::new(other)), None, "{other}");
        }
    }

    #[test]
    fn covers_go_by_a_few_names() {
        assert_eq!(cover_rank(Path::new("Cover.JPG")), Some(0));
        assert_eq!(cover_rank(Path::new("folder.png")), Some(1));
        for other in ["cover.svg", "holiday.jpg", "cover", "cover.jpg.txt"] {
            assert_eq!(cover_rank(Path::new(other)), None, "{other}");
        }
    }
}
