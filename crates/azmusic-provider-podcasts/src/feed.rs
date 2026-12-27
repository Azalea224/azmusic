// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reading a feed: RSS 2.0 with what Apple's podcast directory added to
//! it, and Atom.
//!
//! The document comes from a stranger. The reader goes over it once and
//! keeps what it knows, each piece up to a length. What a document type
//! declares is passed over: an entity of its own stays the few letters it
//! is written with, however much it is said to stand for, and nothing a
//! document names is opened or fetched.
//!
//! Elements are known by the prefixes everyone uses (`itunes:`,
//! `content:`, `dc:`), not by the namespaces those are declared to be,
//! which a good many feeds get wrong. Nothing of the `podcast:` namespace
//! is needed for what azmusic shows. A document that is broken in one
//! place is read up to there, and an end tag that is missing or one too
//! many costs nothing else.

use std::collections::{HashMap, HashSet};

use encoding_rs::Encoding;
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::text::{digest, line, plain, reference, unescape};
use crate::{address, dates};

/// How many episodes of a show are kept: what a daily show brings out in
/// nearly three years, and all there is of nearly every other.
pub(crate) const MOST_EPISODES: usize = 1000;

/// How many are read before the newest of them are picked. One element of
/// a hostile feed can be a few bytes.
const MOST_READ: usize = 10_000;

/// How deep elements may stand in each other.
const DEEPEST: usize = 64;

/// The most that is kept of an element's text while it is read, in bytes.
const MOST_TEXT: usize = 16 * 1024;

/// The most that is kept of a title or a name, in characters.
pub(crate) const LONGEST_TITLE: usize = 300;

/// The same of what a show says about itself.
const LONGEST_ABOUT_SHOW: usize = 2000;

/// The same of what an episode is about. A list shows one line of it, and
/// a show can have a thousand episodes in memory.
const LONGEST_ABOUT_EPISODE: usize = 400;

/// One episode, as it is kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Episode {
    /// The part of its id after `podcasts:`.
    pub(crate) id: String,
    pub(crate) title: String,
    /// Where its audio is.
    pub(crate) audio: String,
    /// When it came out, in seconds since 1970.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) at: Option<i64>,
    /// Minutes east of Greenwich that was written in.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub(crate) offset: i32,
    /// How long it runs, in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) seconds: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) about: Option<String>,
    /// A picture of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) picture: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) explicit: bool,
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde hands over a reference
fn is_zero(number: &i32) -> bool {
    *number == 0
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde hands over a reference
pub(crate) fn is_false(flag: &bool) -> bool {
    !*flag
}

/// A show and its episodes, as they are kept.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Show {
    pub(crate) title: String,
    pub(crate) author: Option<String>,
    pub(crate) about: Option<String>,
    pub(crate) picture: Option<String>,
    /// Newest first.
    pub(crate) episodes: Vec<Episode>,
}

/// An episode as a feed has it. Its id takes the whole feed to work out.
#[derive(Debug)]
struct Found {
    guid: String,
    episode: Episode,
}

/// What a feed says.
#[derive(Debug, Default)]
pub(crate) struct Feed {
    show: Show,
    found: Vec<Found>,
    /// Where the feed says it is from now on.
    pub(crate) moved: Option<Url>,
    /// Whether it was read to its end.
    pub(crate) whole: bool,
}

impl Feed {
    pub(crate) fn has_episodes(&self) -> bool {
        !self.found.is_empty()
    }

    /// The show, its episodes under ids that begin at the show's own.
    ///
    /// An episode is known by what the feed calls it (`guid`). A feed that
    /// calls several the same has each known by its audio's address as
    /// well, and one that has no name for it by that address alone.
    pub(crate) fn into_show(self, show_id: &str) -> Show {
        let mut times: HashMap<&str, usize> = HashMap::new();
        let mut same = HashSet::new();
        let found: Vec<&Found> = self
            .found
            .iter()
            .filter(|found| same.insert((found.guid.as_str(), found.episode.audio.as_str())))
            .collect();
        for found in &found {
            *times.entry(&found.guid).or_default() += 1;
        }
        let episodes = found
            .iter()
            .map(|found| {
                let audio = found.episode.audio.as_str();
                let id = match found.guid.as_str() {
                    "" => digest(&["audio", show_id, audio]),
                    guid if times[guid] > 1 => digest(&["both", show_id, guid, audio]),
                    guid => digest(&["guid", show_id, guid]),
                };
                Episode {
                    id,
                    ..found.episode.clone()
                }
            })
            .collect();
        let mut show = Show {
            episodes,
            ..self.show
        };
        newest_first(&mut show.episodes);
        show
    }
}

/// Puts episodes in order and lets go of the oldest that are too many.
/// Where one has no date the order they are in is all there is to go by.
pub(crate) fn newest_first(episodes: &mut Vec<Episode>) {
    if episodes.iter().all(|episode| episode.at.is_some()) {
        episodes.sort_by_key(|episode| std::cmp::Reverse(episode.at));
    }
    episodes.truncate(MOST_EPISODES);
}

/// The text of a document, whatever it is encoded in.
///
/// What is valid UTF-8 is taken for that, since a good many servers name
/// an encoding they do not use. `cut` says that the end may be in the
/// middle of a character.
pub(crate) fn decode(bytes: Vec<u8>, charset: Option<&str>, cut: bool) -> String {
    if let Some((encoding, _)) = Encoding::for_bom(&bytes) {
        return encoding.decode(&bytes).0.into_owned();
    }
    let bytes = match String::from_utf8(bytes) {
        Ok(text) => return text,
        Err(error) => {
            let valid = error.utf8_error();
            let mut bytes = error.into_bytes();
            if cut && valid.error_len().is_none() {
                bytes.truncate(valid.valid_up_to());
                return String::from_utf8(bytes).unwrap_or_default();
            }
            bytes
        }
    };
    let encoding = declared_encoding(&bytes)
        .or_else(|| Encoding::for_label(charset?.as_bytes()))
        .unwrap_or(encoding_rs::WINDOWS_1252);
    encoding.decode_without_bom_handling(&bytes).0.into_owned()
}

/// The encoding a document's first line names.
fn declared_encoding(bytes: &[u8]) -> Option<&'static Encoding> {
    let start = String::from_utf8_lossy(&bytes[..bytes.len().min(200)]);
    let line = &start[..start.find("?>")?];
    let named = line.split_once("encoding")?.1.trim_start();
    let named = named.strip_prefix('=')?.trim_start();
    let quote = named.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    Encoding::for_label(named[1..].split(quote).next()?.as_bytes())
}

/// What an element is to the reader, given what it stands in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum At {
    /// `rss`, `rdf:RDF`.
    Root,
    /// `channel`, or an Atom `feed`.
    Show,
    /// `item`, `entry`.
    Episode,
    /// A show's `image`, which has its address in an element.
    Picture,
    /// Atom's `author`, which has the name in an element.
    Author,
    /// An element whose text is wanted.
    Text(Field),
    /// Anything else, and all that is in it.
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Field {
    Title,
    OtherTitle,
    Author,
    Name,
    Date,
    OtherDate,
    Length,
    About,
    Summary,
    Whole,
    Subtitle,
    Explicit,
    Picture,
    NewAddress,
}

/// What an element called `name` is inside `parent`. `None` for a first
/// element that begins no feed.
fn place(parent: Option<At>, name: &str) -> Option<At> {
    let at = match (parent, name) {
        (None, "rss" | "rdf:RDF" | "RDF") => At::Root,
        (None, "feed" | "atom:feed") => At::Show,
        (None, _) => return None,
        (Some(At::Root), "channel") => At::Show,
        (Some(At::Root | At::Show), "item") | (Some(At::Show), "entry" | "atom:entry") => {
            At::Episode
        }
        (Some(At::Show), "image") => At::Picture,
        (Some(At::Picture), "url") | (Some(At::Show), "logo") => At::Text(Field::Picture),
        (Some(At::Show | At::Episode), "author") => At::Author,
        (Some(At::Author), "name") => At::Text(Field::Author),
        // Markup that nobody escaped: its words belong to the text.
        (Some(At::Text(field)), _) => At::Text(field),
        (Some(At::Show | At::Episode), name) => match name {
            "title" => At::Text(Field::Title),
            "itunes:title" => At::Text(Field::OtherTitle),
            "itunes:author" => At::Text(Field::Author),
            "guid" | "id" => At::Text(Field::Name),
            "pubDate" | "published" => At::Text(Field::Date),
            "dc:date" | "updated" => At::Text(Field::OtherDate),
            "itunes:duration" => At::Text(Field::Length),
            "description" => At::Text(Field::About),
            "itunes:summary" | "summary" => At::Text(Field::Summary),
            "content:encoded" | "content" => At::Text(Field::Whole),
            "itunes:subtitle" | "subtitle" => At::Text(Field::Subtitle),
            "itunes:explicit" => At::Text(Field::Explicit),
            "itunes:new-feed-url" => At::Text(Field::NewAddress),
            _ => At::Other,
        },
        _ => At::Other,
    };
    Some(at)
}

/// What has been read of a show or of an episode.
#[derive(Debug, Default)]
struct Told {
    texts: HashMap<Field, String>,
    picture: Option<String>,
    /// The audio, and whether its kind says that it is audio.
    audio: Option<(Url, bool)>,
}

impl Told {
    /// The first text in a field stands.
    fn hear(&mut self, field: Field, text: String) {
        if !text.trim().is_empty() {
            self.texts.entry(field).or_insert(text);
        }
    }

    fn text(&self, field: Field) -> &str {
        self.texts.get(&field).map_or("", |text| text.trim())
    }

    /// The first of some fields that says anything once it is plain.
    fn plain(&self, fields: &[Field], most: usize) -> Option<String> {
        fields
            .iter()
            .map(|field| plain(self.text(*field), most))
            .find(|text| !text.is_empty())
    }

    fn line(&self, fields: &[Field]) -> Option<String> {
        fields
            .iter()
            .map(|field| line(self.text(*field), LONGEST_TITLE))
            .find(|text| !text.is_empty())
    }

    /// Hears of a file that goes with an episode.
    fn file(&mut self, base: &Url, address: &str, kind: &str) {
        let Some(url) = address::led_to(base, address) else {
            return;
        };
        let kind = kind.trim().to_ascii_lowercase();
        let Some(is_audio) = plays(&kind, &url) else {
            return;
        };
        if self.audio.as_ref().is_none_or(|(_, was)| is_audio && !was) {
            self.audio = Some((url, is_audio));
        }
    }

    /// The episode this was. `None` for one with nothing to play, as the
    /// entries of a feed that is no podcast's are.
    fn into_found(self) -> Option<Found> {
        let title = self.line(&[Field::Title, Field::OtherTitle]);
        let date = dates::read(self.text(Field::Date))
            .or_else(|| dates::read(self.text(Field::OtherDate)));
        let about = self.plain(
            &[Field::About, Field::Summary, Field::Whole, Field::Subtitle],
            LONGEST_ABOUT_EPISODE,
        );
        let (audio, _) = self.audio.as_ref()?;
        Some(Found {
            guid: self.text(Field::Name).to_owned(),
            episode: Episode {
                id: String::new(),
                title: title.unwrap_or_else(|| "Untitled episode".into()),
                audio: audio.to_string(),
                at: date.map(|date| date.at),
                offset: date.map_or(0, |date| date.offset),
                seconds: dates::length(self.text(Field::Length)),
                about,
                explicit: self.is_explicit(),
                picture: self.picture,
            },
        })
    }

    fn is_explicit(&self) -> bool {
        ["yes", "true", "explicit"]
            .iter()
            .any(|word| self.text(Field::Explicit).eq_ignore_ascii_case(word))
    }
}

/// Whether a file of this kind can be played: `Some(true)` for what is
/// called audio, `Some(false)` for what may have some in it, and `None`
/// for a picture, a document or a list of other addresses.
fn plays(kind: &str, url: &Url) -> Option<bool> {
    if kind.contains("mpegurl") || kind.contains("scpls") {
        return None;
    }
    if kind.starts_with("audio/") {
        return Some(true);
    }
    let path = url.path().to_ascii_lowercase();
    let sounds = [
        ".mp3", ".m4a", ".m4b", ".aac", ".ogg", ".oga", ".opus", ".flac", ".wav",
    ];
    if sounds.iter().any(|end| path.ends_with(end)) {
        return Some(true);
    }
    (kind.starts_with("video/") || kind == "application/ogg").then_some(false)
}

/// Reads a feed that came from `base`. `None` when it is not one.
pub(crate) fn read(document: &str, base: &Url) -> Option<Feed> {
    let mut reader = Reader::from_str(document.trim_start_matches('\u{feff}').trim_start());
    let config = reader.config_mut();
    config.allow_dangling_amp = true;
    config.allow_unmatched_ends = true;
    config.check_end_names = false;

    let mut feed = Feed::default();
    let mut show = Told::default();
    let mut episode = None::<Told>;
    let mut open: Vec<(String, At)> = Vec::new();
    let mut text = String::new();
    loop {
        let event = match reader.read_event() {
            Ok(event) => event,
            Err(error) => {
                tracing::debug!(at = reader.error_position(), kind = %kind_of(&error),
                    "a podcast's feed is broken and was read up to there");
                break;
            }
        };
        match event {
            Event::Start(start) | Event::Empty(start) if open.len() >= DEEPEST => {
                tracing::debug!(open = start.name().0.len(), "a podcast's feed is too deep");
                break;
            }
            Event::Start(ref start) | Event::Empty(ref start) => {
                let name = start.name().0;
                let parent = open.last().map(|(_, at)| *at);
                let at = place(parent, name)?;
                if at == At::Episode {
                    episode = Some(Told::default());
                }
                let told = episode.as_mut().unwrap_or(&mut show);
                if matches!(parent, Some(At::Show | At::Episode)) {
                    attributes(told, base, start);
                }
                match (parent, at) {
                    (Some(At::Text(_)), At::Text(_)) => push(&mut text, " "),
                    (_, At::Text(_)) => text.clear(),
                    _ => {}
                }
                if matches!(event, Event::Start(_)) {
                    open.push((name.to_owned(), at));
                } else if at == At::Episode {
                    episode = None;
                }
            }
            Event::End(end) => {
                let Some(from) = open.iter().rposition(|(name, _)| name == end.name().0) else {
                    continue;
                };
                // Whatever was left open inside ends with it.
                while open.len() > from {
                    let Some((_, at)) = open.pop() else { break };
                    let inside = open.last().map(|(_, at)| *at);
                    match at {
                        At::Text(field) if !matches!(inside, Some(At::Text(_))) => {
                            let told = episode.as_mut().unwrap_or(&mut show);
                            told.hear(field, std::mem::take(&mut text));
                        }
                        At::Text(_) => push(&mut text, " "),
                        At::Episode => {
                            feed.found.extend(episode.take().and_then(Told::into_found));
                        }
                        _ => {}
                    }
                }
                if open.is_empty() {
                    feed.whole = true;
                    break;
                }
                if feed.found.len() >= MOST_READ {
                    break;
                }
            }
            Event::Text(words) if is_text(&open) => push(&mut text, &words),
            Event::CData(words) if is_text(&open) => push(&mut text, &words),
            Event::GeneralRef(named) if is_text(&open) => match reference(&named) {
                Some(letter) => push(&mut text, letter.encode_utf8(&mut [0; 4])),
                // Not looked up, whatever the document says it stands for.
                None => push(&mut text, &format!("&{};", &*named)),
            },
            Event::Eof => break,
            _ => {}
        }
    }
    if open.is_empty() && !feed.whole {
        return None;
    }
    feed.moved = address::led_to(base, show.text(Field::NewAddress));
    let picture = address::picture(base, show.text(Field::Picture));
    feed.show = Show {
        title: show
            .line(&[Field::Title, Field::OtherTitle])
            .unwrap_or_default(),
        author: show.line(&[Field::Author]),
        about: show.plain(
            &[Field::About, Field::Summary, Field::Subtitle],
            LONGEST_ABOUT_SHOW,
        ),
        picture: show.picture.or(picture),
        episodes: Vec::new(),
    };
    Some(feed)
}

/// What went wrong with a document, and nothing of what it says.
fn kind_of(error: &quick_xml::Error) -> &'static str {
    match error {
        quick_xml::Error::Syntax(_) => "syntax",
        quick_xml::Error::IllFormed(_) => "ill-formed",
        _ => "other",
    }
}

fn is_text(open: &[(String, At)]) -> bool {
    matches!(open.last(), Some((_, At::Text(_))))
}

/// Adds to a text, up to the most that is kept of one.
fn push(text: &mut String, more: &str) {
    let left = MOST_TEXT.saturating_sub(text.len());
    let end = (0..=left.min(more.len()))
        .rev()
        .find(|end| more.is_char_boundary(*end))
        .unwrap_or(0);
    text.push_str(&more[..end]);
}

/// What an element says in its attributes: the audio and the pictures.
fn attributes(told: &mut Told, base: &Url, start: &BytesStart<'_>) {
    let name = start.name().0;
    match name {
        "itunes:image" => {
            if let Some(address) = attribute(start, "href") {
                let picture = address::picture(base, &address);
                told.picture = told.picture.take().or(picture);
            }
        }
        "enclosure" => {
            let kind = attribute(start, "type").unwrap_or_default();
            if let Some(address) = attribute(start, "url") {
                told.file(base, &address, &kind);
            }
        }
        "link" | "atom:link" if attribute(start, "rel").as_deref() == Some("enclosure") => {
            let kind = attribute(start, "type").unwrap_or_default();
            if let Some(address) = attribute(start, "href") {
                told.file(base, &address, &kind);
            }
        }
        _ => {}
    }
}

/// An attribute's value, its references replaced as in a text.
pub(crate) fn attribute(start: &BytesStart<'_>, name: &str) -> Option<String> {
    start
        .html_attributes()
        .with_checks(false)
        .flatten()
        .find(|attribute| attribute.key.0.eq_ignore_ascii_case(name))
        .map(|attribute| unescape(&attribute.value))
}
