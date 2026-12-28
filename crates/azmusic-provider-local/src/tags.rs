// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What one file says about itself.

use std::error::Error as _;
use std::fs::File;
use std::io::{self, BufRead as _, Read, Seek};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use lofty::config::{GlobalOptions, ParseOptions, apply_global_options};
use lofty::error::FileParseError;
use lofty::file::{AudioFile, TaggedFile, TaggedFileExt};
use lofty::picture::{Picture, PictureType};
use lofty::probe::Probe;
use lofty::tag::{Accessor, ItemKey, Tag};
use serde::{Deserialize, Serialize};

use crate::text::clean;

/// The endings of the files that are looked at, in lower case. Each is a
/// format both the tag reader and mpv know. `.mp4` is left out: it is a
/// film far more often than a song.
const ENDINGS: [&str; 17] = [
    "aac", "aif", "aiff", "ape", "dff", "dsf", "flac", "m4a", "m4b", "mp2", "mp3", "mpc", "oga",
    "ogg", "opus", "wav", "wv",
];

/// The largest picture taken out of a file.
const LARGEST_PICTURE: usize = 12 * 1024 * 1024;

/// The largest piece of a file that is read in one go. The words of an M4A
/// file are in one piece with all its pictures, wanted or not.
const LARGEST_PIECE: usize = 64 * 1024 * 1024;

/// Whether a file with this name is taken for music.
pub(crate) fn is_audio(name: &Path) -> bool {
    has_ending(name, &ENDINGS)
}

/// Whether the name ends in one of `endings`, whatever its case.
pub(crate) fn has_ending(name: &Path, endings: &[&str]) -> bool {
    name.extension()
        .and_then(|ending| ending.to_str())
        .is_some_and(|ending| endings.iter().any(|e| e.eq_ignore_ascii_case(ending)))
}

/// What a file's tags say. Everything may be missing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Tags {
    pub(crate) title: Option<String>,
    pub(crate) artists: Vec<String>,
    pub(crate) album: Option<String>,
    pub(crate) album_artists: Vec<String>,
    pub(crate) track: Option<u32>,
    pub(crate) disc: Option<u32>,
    pub(crate) year: Option<u16>,
    pub(crate) length_ms: Option<u64>,
    pub(crate) bitrate_kbps: Option<u32>,
}

/// A picture found inside a file.
#[derive(Debug)]
pub(crate) struct Embedded {
    pub(crate) bytes: Vec<u8>,
    /// `jpg` or `png`, by what the bytes are and not by what the tag says.
    pub(crate) ending: &'static str,
}

/// Why a file is not among the tracks.
#[derive(Debug)]
pub(crate) enum Unreadable {
    /// It could not be opened or read. It may well be readable next time.
    Io(io::Error),
    /// It was read and is not music the reader knows. It stays that way
    /// until the file changes.
    NotMusic,
}

/// Reads one file, and with `picture` the cover inside it too.
///
/// A file whose tags cannot be read but whose sound can is still a track:
/// the parts that may be broken are left out one after the other.
pub(crate) fn read(path: &Path, picture: bool) -> Result<(Tags, Option<Embedded>), Unreadable> {
    // This holds for the thread, and is no more than a note of a number.
    apply_global_options(GlobalOptions::new().allocation_limit(LARGEST_PIECE));
    let everything = ParseOptions::new().read_cover_art(picture);
    let no_picture = ParseOptions::new().read_cover_art(false);
    let no_tags = ParseOptions::new().read_cover_art(false).read_tags(false);
    for options in [everything, no_picture, no_tags] {
        // The files are whatever is on the disk, and the reader is a large
        // piece of somebody else's code: one file that makes it panic must
        // not end the scan.
        let file = catch_unwind(AssertUnwindSafe(|| {
            parse(File::open(path).map_err(Problem::Io)?, path, options)
        }));
        match file {
            Ok(Ok(Some(file))) => return Ok(describe(&file)),
            Ok(Ok(None)) => return Ok((Tags::default(), None)),
            Ok(Err(Problem::Io(error))) => return Err(Unreadable::Io(error)),
            Ok(Err(Problem::Parse)) | Err(_) => {}
        }
    }
    Err(Unreadable::NotMusic)
}

enum Problem {
    Io(io::Error),
    Parse,
}

impl From<FileParseError> for Problem {
    fn from(error: FileParseError) -> Self {
        let mut source = error.source();
        while let Some(cause) = source {
            // Only what the system says: a file that ends too early is a
            // damaged one, and so is one that sends the reader to before its
            // start, which the system calls invalid input.
            if let Some(error) = cause.downcast_ref::<io::Error>()
                && let Some(code) = error.raw_os_error()
                && error.kind() != io::ErrorKind::InvalidInput
            {
                return Self::Io(io::Error::from_raw_os_error(code));
            }
            source = cause.source();
        }
        Self::Parse
    }
}

/// `None` for a file that is music the reader does not know.
fn parse(
    file: impl Read + Seek,
    path: &Path,
    options: ParseOptions,
) -> Result<Option<TaggedFile>, Problem> {
    let mut file = io::BufReader::new(file);
    let start = file.fill_buf().map_err(Problem::Io)?;
    // FLAC in an Ogg file. mpv plays it, while the reader takes it for an
    // MP3 with rubbish in front and makes a length up.
    if start.starts_with(b"OggS") && start.get(28..33) == Some(b"\x7fFLAC") {
        return Ok(None);
    }
    let mut probe = Probe::new(file).options(options);
    if let Some(by_name) = lofty::file::FileType::from_path(path) {
        probe = probe.set_file_type(by_name);
    }
    // What the file holds goes before what it is called.
    let probe = probe.guess_file_type().map_err(Problem::Io)?;
    Ok(Some(probe.read()?))
}

fn describe(file: &TaggedFile) -> (Tags, Option<Embedded>) {
    let properties = file.properties();
    let length_ms = u64::try_from(properties.duration().as_millis())
        .ok()
        .filter(|ms| *ms > 0);
    let mut tags = Tags {
        length_ms,
        bitrate_kbps: properties
            .audio_bitrate()
            .or(properties.overall_bitrate())
            .filter(|rate| *rate > 0),
        ..Tags::default()
    };
    // A file can carry several tags, an old and a new one say. The one its
    // format prefers speaks first and the others fill in what it leaves out.
    let preferred = file.primary_tag_type();
    let mut all: Vec<&Tag> = file.tags().iter().collect();
    all.sort_by_key(|tag| tag.tag_type() != preferred);
    for tag in &all {
        fill(&mut tags, tag);
    }
    let picture = all.iter().find_map(|tag| cover_in(tag.pictures()));
    (tags, picture)
}

fn fill(tags: &mut Tags, tag: &Tag) {
    let text = |key| tag.get_string(key).and_then(clean);
    // The list of names is preferred to the credit line: "A feat. B" is
    // one name to the latter.
    let names = |list, line| {
        let named: Vec<String> = tag.get_strings(list).filter_map(clean).collect();
        if named.is_empty() {
            tag.get_strings(line).filter_map(clean).collect()
        } else {
            named
        }
    };
    if tags.title.is_none() {
        tags.title = text(ItemKey::TrackTitle);
    }
    if tags.album.is_none() {
        tags.album = text(ItemKey::AlbumTitle);
    }
    if tags.artists.is_empty() {
        tags.artists = names(ItemKey::TrackArtists, ItemKey::TrackArtist);
    }
    if tags.album_artists.is_empty() {
        tags.album_artists = names(ItemKey::AlbumArtists, ItemKey::AlbumArtist);
    }
    let number = |key| tag.get_string(key).and_then(number);
    tags.track = tags.track.or_else(|| number(ItemKey::TrackNumber));
    tags.disc = tags.disc.or_else(|| number(ItemKey::DiscNumber));
    tags.year = tags
        .year
        .or(tag.date().map(|date| date.year))
        .filter(|year| *year > 0);
}

/// The number a text starts with: some programs write `3/12` where only
/// the 3 belongs.
fn number(text: &str) -> Option<u32> {
    let text = text.trim_start();
    let end = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    text[..end].parse().ok().filter(|number| *number > 0)
}

/// The front cover, or the first picture there is.
fn cover_in(pictures: &[Picture]) -> Option<Embedded> {
    let usable = |picture: &&Picture| {
        picture.data().len() <= LARGEST_PICTURE && picture_ending(picture.data()).is_some()
    };
    let picture = pictures
        .iter()
        .filter(usable)
        .find(|picture| picture.pic_type() == PictureType::CoverFront)
        .or_else(|| pictures.iter().find(usable))?;
    Some(Embedded {
        ending: picture_ending(picture.data())?,
        bytes: picture.data().to_vec(),
    })
}

/// Which of the two kinds every Qt can draw the bytes are.
fn picture_ending(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("jpg")
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A disk or a server that stops answering part of the way through.
    struct Failing(File);

    impl Read for Failing {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            if self.0.stream_position()? > 0 {
                // EIO, as Linux says it.
                return Err(io::Error::from_raw_os_error(5));
            }
            self.0.read(buffer)
        }
    }

    impl Seek for Failing {
        fn seek(&mut self, to: io::SeekFrom) -> io::Result<u64> {
            self.0.seek(to)
        }
    }

    #[test]
    fn a_disk_that_fails_is_not_taken_for_a_file_that_is_not_music() {
        // The start of a FLAC file, and more than is read in one go.
        let format = b"fLaC\0\0\0\x22\x10\0\x10\0\0\0\0\0\0\0\x0a\xc4\x42\xf0\0\0\xac\x44";
        let blank = [b"\x01\0\x4e\x20".as_slice(), &[0; 20_000], b"\x81\0\0\0"].concat();
        let name = format!("azmusic-failing-{}.flac", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, [format.as_slice(), &[0; 16], &blank].concat()).unwrap();
        let open = || File::open(&path).unwrap();
        let whole = parse(open(), &path, ParseOptions::new());
        let failing = parse(Failing(open()), &path, ParseOptions::new());
        std::fs::remove_file(&path).unwrap();
        assert!(matches!(whole, Ok(Some(_))));
        assert!(matches!(failing, Err(Problem::Io(_))));
    }

    #[test]
    fn a_number_may_be_followed_by_how_many_there_are() {
        assert_eq!(number("3/12"), Some(3));
        assert_eq!(number(" 07"), Some(7));
        for none in ["", "0", "A1", "/12", "99999999999"] {
            assert_eq!(number(none), None, "{none:?}");
        }
    }
}
