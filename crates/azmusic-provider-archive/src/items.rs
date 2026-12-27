// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the archive says of its items, turned into what azmusic plays.
//!
//! An item is a folder of files with a description, both written by
//! whoever put it there and by the archive's own programs. Nothing about
//! it is taken for granted: a field may be missing, a text, a number or a
//! list, and a row that cannot be read is passed over.
//!
//! The description also names people, by their email address even
//! (`uploader`). What is not needed is not read.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

use azmusic_provider::is_extension;
use serde::Deserialize;
use serde::de::IgnoredAny;
use serde_json::Value;
use sha2::{Digest, Sha256};

/// The Live Music Archive.
pub(crate) const BANDS: &str = "etree";
/// The netlabels.
pub(crate) const RELEASES: &str = "netlabels";
/// The collection of what may be listened to and not taken away.
const STREAM_ONLY: &str = "stream_only";

/// The longest an identifier may be, by the archive's own rule. Its rule
/// for the shortest is newer than some of its items.
const LONGEST_IDENTIFIER: usize = 100;
/// How many of a digest's bytes tell the recordings of one item apart.
const KEY_BYTES: usize = 8;
/// The most characters of a title or a name that are kept.
const LONGEST_TEXT: usize = 300;
/// The longest path of a file that is believed, in bytes.
const LONGEST_FILE_NAME: usize = 1024;
/// The most recordings of one item that are listed.
pub(crate) const MOST_SONGS: usize = 2000;
/// The most rows taken of one list, whatever was sent: twice what the
/// longest list asks for.
const MOST_ROWS: usize = 1000;
/// The most names an item is credited to.
const MOST_CREATORS: usize = 8;
/// How long a recording can be. What says more is not a length.
const LONGEST: Duration = Duration::from_secs(48 * 60 * 60);
/// How many steps lead from a file to the one it was made from.
const MOST_STEPS: usize = 4;

/// Whether a text is an identifier by the archive's rules: ASCII letters,
/// digits, `.`, `_` and `-`, beginning with a letter or a digit.
pub(crate) fn is_identifier(text: &str) -> bool {
    text.len() <= LONGEST_IDENTIFIER
        && text.starts_with(|c: char| c.is_ascii_alphanumeric())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// The two halves of a track's id: the item, and which of its recordings.
pub(crate) fn split_track(raw: &str) -> Option<(&str, &str)> {
    let (item, key) = raw.split_once('/')?;
    let is_key = key.len() == 2 * KEY_BYTES
        && key
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'));
    (is_identifier(item) && is_key).then_some((item, key))
}

/// What a recording is called in an id: a digest of the name it was put
/// in the archive under, without the ending, so that it stays the same
/// when the archive makes more copies of it.
fn key_of(stem: &str) -> String {
    let digest = Sha256::digest(stem.as_bytes());
    digest[..KEY_BYTES]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A text from outside as one line of plain text: no control characters,
/// nothing that turns the writing around, and not without end.
fn plain(text: &str) -> Option<String> {
    let kept: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .filter(|c| !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .take(4 * LONGEST_TEXT)
        .collect();
    let line = kept.split_whitespace().collect::<Vec<_>>().join(" ");
    let line: String = line.chars().take(LONGEST_TEXT).collect();
    let line = line.trim_end();
    (!line.is_empty()).then(|| line.to_owned())
}

/// Every text a field holds, which may be one, a number or a list.
fn texts(value: Option<&Value>) -> Vec<String> {
    let one = |value: &Value| match value {
        Value::String(text) => plain(text),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    };
    match value {
        Some(Value::Array(values)) => values.iter().filter_map(one).collect(),
        Some(value) => one(value).into_iter().collect(),
        None => Vec::new(),
    }
}

fn text(value: Option<&Value>) -> Option<String> {
    texts(value).into_iter().next()
}

/// Whether a field is there and does not say no.
fn is_set(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null | Value::Bool(false)) => false,
        Some(Value::String(text)) => !matches!(text.trim(), "" | "false" | "0"),
        Some(_) => true,
    }
}

/// A length as the archive writes it: `3:42`, `1:02:03` or `222.5`.
fn length(text: &str) -> Option<Duration> {
    let mut seconds = 0.0;
    let mut parts = 0;
    for part in text.trim().split(':') {
        let digits = part.bytes().all(|b| b.is_ascii_digit() || b == b'.');
        let part: f64 = part.trim().parse().ok().filter(|_| digits)?;
        seconds = seconds * 60.0 + part;
        parts += 1;
    }
    let length = Duration::try_from_secs_f64(seconds).ok()?;
    (parts <= 3 && length >= Duration::from_millis(500) && length <= LONGEST).then_some(length)
}

/// The number at the start of `7`, `07` or `7/12`.
fn track_number(text: &str) -> Option<u32> {
    let digits: String = text
        .trim()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok().filter(|number| *number > 0)
}

/// The year a date begins with.
fn year(text: &str) -> Option<u16> {
    let digits = text.trim().get(..4)?;
    digits
        .bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| digits.parse().ok())?
        .filter(|year| *year > 0)
}

/// The kinds of file azmusic plays, the best to play first.
///
/// An item has each recording several times over. MP3 with a variable
/// bitrate comes first: the archive makes one of everything it is given
/// for just this purpose, some 200 kbit/s, and it is what its own player
/// plays; every mpv plays it, it can be sought in, and it is a tenth of
/// the lossless original, which is left to those who want to keep it. In a
/// stream-only item it is all there is, with Ogg. A lossless file is
/// played only where nothing smaller is, and `64Kbps MP3` only before
/// files that are not compressed at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Format {
    VbrMp3,
    /// At a rate of its own, the highest first.
    Mp3(std::cmp::Reverse<u32>),
    Ogg,
    Opus,
    Aac,
    Flac,
    SmallMp3,
    Wave,
    Aiff,
}

impl Format {
    /// Reads the archive's name for a kind of file. Those it has for
    /// lists, fingerprints and pictures of sound are among the unknown.
    fn read(name: &str) -> Option<Self> {
        Some(match name {
            "VBR MP3" => Self::VbrMp3,
            "MP3" => Self::Mp3(std::cmp::Reverse(0)),
            "Ogg Vorbis" => Self::Ogg,
            "Opus" => Self::Opus,
            "MPEG-4 Audio" | "Advanced Audio Coding" | "AAC" => Self::Aac,
            "Flac" | "24bit Flac" => Self::Flac,
            "WAVE" => Self::Wave,
            "AIFF" => Self::Aiff,
            _ => match name.strip_suffix("Kbps MP3")?.trim().parse().ok()? {
                rate if rate > 64 => Self::Mp3(std::cmp::Reverse(rate)),
                _ => Self::SmallMp3,
            },
        })
    }

    pub(crate) fn codec(self) -> &'static str {
        match self {
            Self::VbrMp3 | Self::Mp3(_) | Self::SmallMp3 => "mp3",
            Self::Ogg => "vorbis",
            Self::Opus => "opus",
            Self::Aac => "aac",
            Self::Flac => "flac",
            Self::Wave | Self::Aiff => "pcm",
        }
    }

    /// The ending a saved file of this kind gets.
    pub(crate) fn ending(self) -> &'static str {
        match self {
            Self::VbrMp3 | Self::Mp3(_) | Self::SmallMp3 => "mp3",
            Self::Ogg => "ogg",
            Self::Opus => "opus",
            Self::Aac => "m4a",
            Self::Flac => "flac",
            Self::Wave => "wav",
            Self::Aiff => "aiff",
        }
    }
}

/// The reply that describes an item. For one that is not there it is an
/// object with nothing in it, or by the documentation a list with nothing
/// in it: both are read as this with nothing set.
#[derive(Debug, Deserialize)]
pub(crate) struct Described {
    #[serde(default)]
    metadata: Option<About>,
    #[serde(default)]
    files: Vec<Row>,
}

/// What an item or a collection says about itself, as far as it is read.
#[derive(Debug, Deserialize)]
pub(crate) struct About {
    identifier: Option<Value>,
    mediatype: Option<Value>,
    collection: Option<Value>,
    title: Option<Value>,
    creator: Option<Value>,
    date: Option<Value>,
    year: Option<Value>,
    #[serde(rename = "access-restricted-item")]
    restricted: Option<Value>,
}

/// The reply that describes a collection, asked for without its files.
#[derive(Debug, Deserialize)]
pub(crate) struct Collection {
    result: Option<About>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Row {
    File(Box<File>),
    Unreadable(IgnoredAny),
}

#[derive(Debug, Deserialize)]
struct File {
    name: String,
    format: Option<Value>,
    original: Option<Value>,
    title: Option<Value>,
    creator: Option<Value>,
    artist: Option<Value>,
    track: Option<Value>,
    length: Option<Value>,
    bitrate: Option<Value>,
    private: Option<Value>,
    old_version: Option<Value>,
}

impl File {
    fn path(&self) -> Option<Vec<&str>> {
        file_path(&self.name)
    }

    fn format(&self) -> Option<Format> {
        Format::read(&text(self.format.as_ref())?)
    }

    fn length(&self) -> Option<Duration> {
        length(&text(self.length.as_ref())?)
    }

    fn artists(&self) -> Vec<String> {
        let mut names = texts(self.artist.as_ref());
        if names.is_empty() {
            names = texts(self.creator.as_ref());
        }
        names.truncate(MOST_CREATORS);
        names
    }
}

/// The parts of a file's path within its item. `None` for one that leads
/// anywhere else.
fn file_path(name: &str) -> Option<Vec<&str>> {
    let parts: Vec<&str> = name.split('/').collect();
    let good = name.len() <= LONGEST_FILE_NAME
        && !name.contains(|c: char| c.is_control() || c == '\\')
        && parts.iter().all(|part| !matches!(*part, "" | "." | ".."));
    good.then_some(parts)
}

/// A file's name without its ending, folders included.
fn stem(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((stem, ending)) if !stem.is_empty() && !stem.ends_with('/') => {
            // Only what looks like one: `01. Intro` has none.
            if is_extension(&ending.to_ascii_lowercase()) {
                stem
            } else {
                name
            }
        }
        _ => name,
    }
}

/// A title made from a file's name, for one that has no other.
fn tidied(stem: &str) -> Option<String> {
    let name = stem.rsplit('/').next().unwrap_or(stem);
    let name = plain(&name.replace('_', " "))?;
    // A number in front counts the tracks if it is written as one that
    // does: `03 Title`, `3. Title`, `3 - Title`. `99 Balloons` stays.
    let digits = name.bytes().take_while(u8::is_ascii_digit).count();
    let rest = &name[digits..];
    let bare = rest.trim_start_matches([' ', '.', '-', ')']);
    let counts = (1..=3).contains(&digits)
        && rest.len() > bare.len()
        && (name.starts_with('0') || rest.trim_start().starts_with(['.', '-', ')']));
    if counts && !bare.is_empty() {
        Some(bare.to_owned())
    } else {
        Some(name)
    }
}

/// Why something may not be opened here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// There is no such item.
    Missing,
    /// It is not in either of the two collections, or is no item with
    /// sound: a collection, a film, a book.
    Elsewhere,
}

/// One item that is in one of the two collections. There is no other way
/// to come by a track than from one of these.
#[derive(Debug)]
pub(crate) struct Recording {
    pub(crate) identifier: String,
    pub(crate) title: String,
    pub(crate) creators: Vec<String>,
    pub(crate) year: Option<u16>,
    /// The band's collection, when its name says that it is the band's.
    pub(crate) band: Option<String>,
    /// Whether it may be listened to and not taken away.
    pub(crate) stream_only: bool,
    pub(crate) songs: Vec<Song>,
}

/// One track of an item.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Song {
    pub(crate) key: String,
    pub(crate) title: String,
    pub(crate) artists: Vec<String>,
    pub(crate) length: Option<Duration>,
    /// The file that is played, by its path within the item.
    pub(crate) file: String,
    pub(crate) format: Format,
    pub(crate) bitrate: Option<u32>,
}

impl Recording {
    /// Reads a reply about the item `asked` for, and checks on this side
    /// that it is one this source is for.
    pub(crate) fn read(asked: &str, described: Described) -> Result<Self, Refusal> {
        let about = described.metadata.ok_or(Refusal::Missing)?;
        if text(about.identifier.as_ref()).as_deref() != Some(asked) {
            return Err(Refusal::Missing);
        }
        let collections = texts(about.collection.as_ref());
        let in_collection = |name: &str| collections.iter().any(|known| known == name);
        let concert = in_collection(BANDS);
        let kind = text(about.mediatype.as_ref());
        if !(concert || in_collection(RELEASES))
            || !matches!(kind.as_deref(), Some("etree" | "audio"))
        {
            return Err(Refusal::Elsewhere);
        }
        let files: Vec<File> = described
            .files
            .into_iter()
            .filter_map(|row| match row {
                Row::File(file) => Some(*file),
                Row::Unreadable(_) => None,
            })
            .collect();
        // The archive marks such an item three ways: the collection it is
        // in, the item itself, and the originals, which it keeps to
        // itself. Any one of them is enough.
        let stream_only = in_collection(STREAM_ONLY)
            || is_set(about.restricted.as_ref())
            || files.iter().any(|file| is_set(file.private.as_ref()));
        let creators = about.creators();
        let band = concert
            .then(|| band_among(&collections, creators.first()?))
            .flatten();
        Ok(Self {
            identifier: asked.to_owned(),
            title: text(about.title.as_ref()).unwrap_or_else(|| asked.to_owned()),
            year: about.year(),
            band,
            stream_only,
            songs: songs(&files, &creators, concert),
            creators,
        })
    }

    pub(crate) fn song(&self, key: &str) -> Option<&Song> {
        self.songs.iter().find(|song| song.key == key)
    }
}

impl About {
    fn creators(&self) -> Vec<String> {
        let mut names = texts(self.creator.as_ref());
        names.truncate(MOST_CREATORS);
        names
    }

    fn year(&self) -> Option<u16> {
        [&self.year, &self.date]
            .into_iter()
            .find_map(|field| year(&text(field.as_ref())?))
    }
}

impl Collection {
    /// The name of the band whose collection this is, if it is one inside
    /// the Live Music Archive.
    pub(crate) fn band(self, asked: &str) -> Result<String, Refusal> {
        let about = self.result.ok_or(Refusal::Missing)?;
        if text(about.identifier.as_ref()).as_deref() != Some(asked) {
            return Err(Refusal::Missing);
        }
        let inside = texts(about.collection.as_ref())
            .iter()
            .any(|known| known == BANDS);
        if !inside || text(about.mediatype.as_ref()).as_deref() != Some("collection") {
            return Err(Refusal::Elsewhere);
        }
        Ok(text(about.title.as_ref()).unwrap_or_else(|| asked.to_owned()))
    }
}

/// The collection among an item's that is named after who made it. An
/// item is in others too: a taper's, a festival's, and one for everybody
/// who marked it as a favourite. A link that says a band's name must not
/// lead to any of those, so without a match there is none.
fn band_among(collections: &[String], creator: &str) -> Option<String> {
    let bare = |name: &str| {
        let letters: String = name
            .replace('&', "and")
            .chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect();
        match letters.strip_prefix("the") {
            Some(rest) if !rest.is_empty() => rest.to_owned(),
            _ => letters,
        }
    };
    let wanted = bare(creator);
    collections
        .iter()
        .find(|name| {
            is_identifier(name)
                && ![BANDS, RELEASES, STREAM_ONLY].contains(&name.as_str())
                && !wanted.is_empty()
                && bare(name) == wanted
        })
        .cloned()
}

/// The recordings among an item's files, one for each, in the order they
/// were played.
fn songs(files: &[File], creators: &[String], concert: bool) -> Vec<Song> {
    let made_from: HashMap<&str, String> = files
        .iter()
        .filter_map(|file| {
            let from = file.original.as_ref()?.as_str()?;
            Some((file.name.as_str(), from.to_owned()))
        })
        .collect();
    let root = |name: &str| {
        let mut at = name.to_owned();
        for _ in 0..MOST_STEPS {
            match made_from.get(at.as_str()) {
                Some(from) if *from != at => at.clone_from(from),
                _ => break,
            }
        }
        stem(&at).to_owned()
    };

    // Every copy of each recording, whether it can be played or not: the
    // original often has the title when the copy has none.
    let mut copies: BTreeMap<String, Vec<&File>> = BTreeMap::new();
    for file in files {
        let kept_from_before =
            is_set(file.old_version.as_ref()) || file.name.starts_with("history/");
        if !kept_from_before && file.path().is_some() {
            copies.entry(root(&file.name)).or_default().push(file);
        }
    }

    let mut found: Vec<(String, Option<u32>, Song)> = copies
        .into_iter()
        .filter_map(|(stem, copies)| {
            let (format, file) = copies
                .iter()
                .filter(|file| !is_set(file.private.as_ref()))
                .filter_map(|file| Some((file.format()?, *file)))
                .min_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.name.cmp(&b.1.name)))?;
            // What the file itself says, or else what a copy does.
            let title = std::iter::once(file)
                .chain(copies.iter().copied())
                .find_map(|file| text(file.title.as_ref()))
                .or_else(|| tidied(&stem))?;
            let number = std::iter::once(file)
                .chain(copies.iter().copied())
                .find_map(|file| track_number(&text(file.track.as_ref())?));
            // A band's concert is that band's, whatever a taper wrote in
            // the files. A label's release may be by many.
            let artists = if concert && !creators.is_empty() {
                creators.to_vec()
            } else {
                Some(file.artists())
                    .filter(|names| !names.is_empty())
                    .unwrap_or_else(|| creators.to_vec())
            };
            let song = Song {
                key: key_of(&stem),
                title,
                artists,
                // Not another copy's unless it says nothing: they differ
                // now and then, and this is the one that plays.
                length: file
                    .length()
                    .or_else(|| copies.iter().find_map(|file| file.length())),
                file: file.name.clone(),
                format,
                bitrate: text(file.bitrate.as_ref()).and_then(|rate| track_number(&rate)),
            };
            Some((stem, number, song))
        })
        .collect();

    // By the numbers in the files when they number the item through, and
    // else by name: a concert on three discs has three first tracks.
    let numbers: HashSet<u32> = found.iter().filter_map(|(_, number, _)| *number).collect();
    if numbers.len() == found.len() {
        found.sort_by_key(|(_, number, _)| *number);
    } else {
        found.sort_by(|a, b| by_name(&a.0, &b.0));
    }
    found.truncate(MOST_SONGS);
    found.into_iter().map(|(_, _, song)| song).collect()
}

/// Compares names with the numbers in them taken as numbers, so that
/// `t2` comes before `t10`.
fn by_name(a: &str, b: &str) -> Ordering {
    fn next(text: &str) -> Option<(&str, &str)> {
        let digit = text.chars().next()?.is_ascii_digit();
        let end = text
            .find(|c: char| c.is_ascii_digit() != digit)
            .unwrap_or(text.len());
        Some(text.split_at(end))
    }
    let (mut left, mut right) = (a, b);
    while let (Some((one, after_one)), Some((other, after_other))) = (next(left), next(right)) {
        let number = |part: &str| {
            let digits = part.trim_start_matches('0');
            part.starts_with(|c: char| c.is_ascii_digit())
                .then(|| (digits.len(), digits.to_owned()))
        };
        let order = match (number(one), number(other)) {
            (Some(one), Some(other)) => one.cmp(&other),
            _ => one.to_lowercase().cmp(&other.to_lowercase()),
        };
        if order != Ordering::Equal {
            return order;
        }
        (left, right) = (after_one, after_other);
    }
    left.len().cmp(&right.len()).then_with(|| a.cmp(b))
}

/// The reply to a search.
#[derive(Debug, Deserialize)]
pub(crate) struct Found {
    response: Docs,
}

#[derive(Debug, Deserialize)]
struct Docs {
    docs: Vec<Value>,
}

/// One item or collection as a search lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Listed {
    pub(crate) identifier: String,
    pub(crate) title: String,
    pub(crate) creators: Vec<String>,
    pub(crate) year: Option<u16>,
    pub(crate) kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Band,
    Concert,
    Release,
}

impl Found {
    /// The rows that can be read, each item once.
    pub(crate) fn rows(self) -> Vec<Listed> {
        let mut seen = HashSet::new();
        self.response
            .docs
            .into_iter()
            .filter_map(Listed::read)
            .filter(|row| seen.insert(row.identifier.clone()))
            .take(MOST_ROWS)
            .collect()
    }
}

impl Listed {
    fn read(doc: Value) -> Option<Self> {
        let kind = match doc.get("mediatype")?.as_str()? {
            "collection" => Kind::Band,
            "etree" => Kind::Concert,
            "audio" => Kind::Release,
            _ => return None,
        };
        let identifier = doc
            .get("identifier")?
            .as_str()
            .filter(|text| is_identifier(text))?
            .to_owned();
        let mut creators = texts(doc.get("creator"));
        creators.truncate(MOST_CREATORS);
        Some(Self {
            title: text(doc.get("title")).unwrap_or_else(|| identifier.clone()),
            creators,
            year: ["year", "date"]
                .iter()
                .find_map(|field| year(&text(doc.get(*field))?)),
            kind,
            identifier,
        })
    }
}

/// The path of a song's file, in the parts an address is built from.
pub(crate) fn parts_of(song: &Song) -> Vec<&str> {
    song.file.split('/').collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn item(collections: Value, files: Value) -> Value {
        json!({
            "metadata": {
                "identifier": "a-show", "mediatype": "etree", "title": "A Show",
                "creator": "The Placeholders", "collection": collections,
                "date": "1999-12-31",
            },
            "files": files,
        })
    }

    fn read(value: Value) -> Result<Recording, Refusal> {
        Recording::read("a-show", serde_json::from_value(value).expect("JSON"))
    }

    fn songs_of(files: Value) -> Vec<Song> {
        read(item(json!(["etree"]), files)).expect("an item").songs
    }

    #[test]
    fn identifiers_keep_to_the_archives_rules() {
        for good in [
            "moe",
            "gd1987-05-03.sbd.hinko",
            "9MileSkid",
            &"a".repeat(100),
        ] {
            assert!(is_identifier(good), "{good}");
        }
        for bad in [
            "",
            ".",
            "..",
            "-a",
            "_a",
            "a/b",
            "a b",
            "a?b",
            "a\"b",
            "é",
            "@someone",
            &"a".repeat(101),
        ] {
            assert!(!is_identifier(bad), "{bad}");
        }
    }

    #[test]
    fn a_track_id_is_short_and_names_one_recording() {
        let raw = format!("{}/{}", "a".repeat(100), key_of("d1t01"));
        assert!(raw.len() + "archive:".len() <= 256);
        assert!(split_track(&raw).is_some());
        for bad in [
            "a-show",
            "a-show/",
            "a-show/d1t01.mp3",
            "../0123456789abcdef",
            "a-show/0123456789ABCDEF",
            "a-show/0123456789abcdef/x",
            "a-show/0123456789abcdef0",
        ] {
            assert_eq!(split_track(bad), None, "{bad}");
        }
    }

    #[test]
    fn lengths_are_read_however_they_are_written() {
        for (text, seconds) in [
            ("3:42", Some(222.0)),
            ("222.5", Some(222.5)),
            ("05:03", Some(303.0)),
            (" 1:02:03 ", Some(3723.0)),
            ("0", None),
            ("", None),
            ("0:00", None),
            ("1:2:3:4", None),
            ("-5", None),
            ("1e9", None),
            ("inf", None),
            ("NaN", None),
            ("999999999", None),
            ("long", None),
        ] {
            assert_eq!(length(text).map(|l| l.as_secs_f64()), seconds, "{text:?}");
        }
    }

    #[test]
    fn a_file_name_becomes_a_title() {
        for (stem, title) in [
            ("disc1/03_Dark_Star", "Dark Star"),
            ("3. Intro", "Intro"),
            ("12 - Outro", "Outro"),
            ("99 Balloons", "99 Balloons"),
            ("1999", "1999"),
            ("07", "07"),
            ("gd1987-05-03d1t01", "gd1987-05-03d1t01"),
            ("2001-05-03 Live", "2001-05-03 Live"),
        ] {
            assert_eq!(tidied(stem).as_deref(), Some(title), "{stem}");
        }
    }

    #[test]
    fn words_from_outside_become_one_plain_line() {
        assert_eq!(
            plain(" a\n\tb\u{0}c \u{202e}d ").as_deref(),
            Some("a b c d")
        );
        assert_eq!(plain(" \n "), None);
        let long = plain(&"é".repeat(100_000)).expect("something is left");
        assert_eq!(long.chars().count(), LONGEST_TEXT);
    }

    #[test]
    fn one_file_is_picked_for_each_recording() {
        let copies = [
            ("a.wav", "WAVE"),
            ("a_64kb.mp3", "64Kbps MP3"),
            ("a.flac", "Flac"),
            ("a.ogg", "Ogg Vorbis"),
            ("a_128kb.mp3", "128Kbps MP3"),
            ("a_320kb.mp3", "320Kbps MP3"),
            ("a.mp3", "VBR MP3"),
        ];
        // Taken away one at a time, the best is always what is left.
        for left in (1..=copies.len()).rev() {
            let files: Vec<Value> = copies[..left]
                .iter()
                .rev()
                .map(|(name, format)| {
                    json!({"name": name, "format": format, "original": "a.wav", "length": "9"})
                })
                .chain([
                    json!({"name": "a.png", "format": "PNG", "original": "a.wav"}),
                    json!({"name": "a.afpk", "format": "Columbia Peaks", "original": "a.wav"}),
                    json!({"name": "a.m3u", "format": "VBR M3U"}),
                ])
                .collect();
            let songs = songs_of(json!(files));
            assert_eq!(songs.len(), 1);
            // The two at the front trade places: a small MP3 comes before
            // a file nobody compressed.
            let best = match left {
                3 => "a.flac",
                n => copies[n - 1].0,
            };
            assert_eq!(songs[0].file, best);
            assert_eq!(songs[0].key, key_of("a"), "the id does not follow the file");
        }
    }

    #[test]
    fn what_cannot_be_played_or_read_is_passed_over() {
        let songs = songs_of(json!([
            {"name": "ok.mp3", "format": "VBR MP3"},
            {"name": "../../etc/passwd.mp3", "format": "VBR MP3"},
            {"name": "/abs.mp3", "format": "VBR MP3"},
            {"name": "a/./b.mp3", "format": "VBR MP3"},
            {"name": "bell\u{7}.mp3", "format": "VBR MP3"},
            {"name": "kept.mp3", "format": "VBR MP3", "private": "true"},
            {"name": "history/files/ok.mp3.~1~", "format": "VBR MP3", "old_version": "true"},
            {"name": "notes.txt", "format": "Text"},
            {"name": 7, "format": "VBR MP3"},
            {"format": "VBR MP3"},
            "nonsense",
            null,
            {"name": "round.mp3", "format": "VBR MP3", "original": "round.mp3"},
            {"name": "x.mp3", "format": "VBR MP3", "original": "y.mp3", "length": {"a": 1}},
            {"name": "y.mp3", "format": "VBR MP3", "original": "x.mp3", "title": ["", 5]},
        ]));
        let mut names: Vec<&str> = songs.iter().map(|song| song.file.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, ["ok.mp3", "round.mp3", "x.mp3", "y.mp3"]);
    }

    #[test]
    fn tracks_come_in_the_order_they_were_played() {
        let titles = |files: Value| -> Vec<String> {
            songs_of(files).into_iter().map(|song| song.title).collect()
        };
        assert_eq!(
            titles(json!([
                {"name": "alpha.mp3", "format": "VBR MP3", "track": "2/3"},
                {"name": "beta.mp3", "format": "VBR MP3", "track": 3},
                {"name": "gamma.mp3", "format": "VBR MP3", "track": "01"},
            ])),
            ["gamma", "alpha", "beta"]
        );
        // Two discs, each numbered from one.
        assert_eq!(
            titles(json!([
                {"name": "d2t1.mp3", "format": "VBR MP3", "track": "1"},
                {"name": "d1t10.mp3", "format": "VBR MP3", "track": "10"},
                {"name": "d1t2.mp3", "format": "VBR MP3", "track": "2"},
                {"name": "d1t1.mp3", "format": "VBR MP3", "track": "1"},
            ])),
            ["d1t1", "d1t2", "d1t10", "d2t1"]
        );
    }

    #[test]
    fn only_the_two_collections_are_opened() {
        let files = json!([{"name": "a.mp3", "format": "VBR MP3"}]);
        for good in [
            json!("etree"),
            json!("netlabels"),
            json!(["somelabel", "netlabels", "fav-someone"]),
        ] {
            assert!(read(item(good, files.clone())).is_ok());
        }
        for bad in [
            json!(["opensource_audio", "community"]),
            json!("etree-fans"),
            json!("Etree"),
            json!(["fav-etree"]),
            json!([["etree"]]),
            json!({"etree": true}),
            json!(null),
        ] {
            let refused = read(item(bad.clone(), files.clone())).err();
            assert_eq!(refused, Some(Refusal::Elsewhere), "{bad}");
        }
        for kind in [json!("collection"), json!("movies"), json!(null)] {
            let mut value = item(json!(["etree"]), files.clone());
            value["metadata"]["mediatype"] = kind;
            assert_eq!(read(value).err(), Some(Refusal::Elsewhere));
        }
        let mut other = item(json!(["etree"]), files);
        other["metadata"]["identifier"] = json!("another-show");
        assert_eq!(read(other).err(), Some(Refusal::Missing));
        for nothing in [json!({}), json!([]), json!({"is_dark": true, "files": []})] {
            assert_eq!(read(nothing).err(), Some(Refusal::Missing));
        }
    }

    #[test]
    fn any_mark_makes_an_item_stream_only() {
        let open = json!([{"name": "a.mp3", "format": "VBR MP3"}]);
        let kept = json!([
            {"name": "a.mp3", "format": "VBR MP3", "original": "a.shn"},
            {"name": "a.shn", "format": "Shorten", "private": "true"},
        ]);
        let told = |value: Value| read(value).expect("an item").stream_only;
        assert!(!told(item(json!(["etree"]), open.clone())));
        assert!(told(item(json!(["etree", "stream_only"]), open.clone())));
        assert!(told(item(json!(["etree"]), kept)));
        for (mark, only) in [
            (json!("true"), true),
            (json!(true), true),
            (json!("yes"), true),
            (json!(["true"]), true),
            (json!("false"), false),
            (json!(null), false),
        ] {
            let mut value = item(json!(["etree"]), open.clone());
            value["metadata"]["access-restricted-item"] = mark.clone();
            assert_eq!(told(value), only, "{mark}");
        }
    }

    #[test]
    fn a_band_is_linked_only_to_a_collection_of_its_name() {
        let among = |collections: &[&str], creator: &str| {
            let collections: Vec<String> = collections.iter().map(|c| (*c).to_owned()).collect();
            band_among(&collections, creator)
        };
        for (collections, creator, band) in [
            (
                vec!["GratefulDead", "etree"],
                "Grateful Dead",
                Some("GratefulDead"),
            ),
            (
                vec!["DeadAndCompany", "etree"],
                "Dead & Company",
                Some("DeadAndCompany"),
            ),
            (
                vec!["etree", "Placeholders"],
                "The Placeholders",
                Some("Placeholders"),
            ),
            (vec!["a-tapers-collection", "etree"], "Grateful Dead", None),
            (vec!["fav-gratefuldead", "etree"], "Grateful Dead", None),
            (vec!["etree", "stream_only"], "etree", None),
            (vec!["etree"], "!!!", None),
        ] {
            assert_eq!(among(&collections, creator).as_deref(), band, "{creator}");
        }
    }

    #[test]
    fn no_list_is_longer_than_the_longest_asked_for() {
        let docs: Vec<Value> = (0..MOST_ROWS + 50)
            .map(|at| json!({"identifier": format!("show-{at}"), "mediatype": "etree"}))
            .collect();
        let found: Found =
            serde_json::from_value(json!({"response": {"docs": docs}})).expect("a reply");
        assert_eq!(found.rows().len(), MOST_ROWS);
    }

    #[test]
    fn a_search_keeps_the_rows_it_can_read() {
        let found: Found = serde_json::from_value(json!({"response": {"docs": [
            {"identifier": "a-show", "mediatype": "etree", "title": ["A Show", "again"],
             "creator": ["One", "Two"], "date": "1999-12-31T00:00:00Z"},
            {"identifier": "a-show", "mediatype": "etree", "title": "Twice"},
            {"identifier": "a-release", "mediatype": "audio", "year": 2010},
            {"identifier": "../x", "mediatype": "audio", "title": "Bad id"},
            {"identifier": "a-film", "mediatype": "movies", "title": "A film"},
            {"title": "No id"},
            3,
        ]}}))
        .expect("a reply");
        let rows = found.rows();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].title, "A Show");
        assert_eq!(rows[0].creators, ["One", "Two"]);
        assert_eq!(rows[0].year, Some(1999));
        assert_eq!(rows[1].title, "a-release");
        assert_eq!(rows[1].year, Some(2010));
    }
}
