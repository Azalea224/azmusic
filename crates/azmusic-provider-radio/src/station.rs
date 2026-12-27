// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! One station of the directory, as azmusic takes it.
//!
//! Anyone may add a station to the directory and write what they like in
//! every field of it, so nothing of a row is believed as it comes. A
//! [`Station`] is only ever made by [`tidy`]: its id has the shape of
//! one, its name is one line of a length that fits a list, its stream is
//! an `http` or `https` address somewhere on the internet, and its
//! picture an `https` one. A row that leaves no station to play is
//! dropped, and the rest of the reply is read on.
//!
//! What is kept in the favourites file goes through the same door when it
//! is read back: a file can be changed by anything.
//!
//! **The rule about a stream's address is held on the address handed to
//! the player, and no further.** The player then goes where that address
//! sends it: it follows a redirect, and opens the entries of a playlist
//! it is served, and nothing that works on every mpv azmusic runs with
//! lets the rule be asked again first (measured with mpv 0.42,
//! 2026-12-27). So a station can still have the player ask an address on
//! the listener's own network for something, as a name that leads home
//! can. It hears nothing of the answer, and it is what any page does in
//! a browser; a `file:` entry of a playlist is not opened. Do not write
//! that a station cannot reach the listener's network.

use std::net::{Ipv4Addr, Ipv6Addr};

use azmusic_model::{ArtistRef, Artwork, Category, CategoryId, ProviderId, Thumbnail, Track};
use azmusic_model::{LikeStatus, TrackId};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::{Host, Url};

/// The most stations taken from one reply.
pub(crate) const MOST_STATIONS: usize = 200;

/// The most tags or countries taken from one reply.
pub(crate) const MOST_KINDS: usize = 400;

/// How long a station's name may be, in characters.
const NAME_LIMIT: usize = 120;

/// How long a country's name or a tag may be, in characters.
const WORD_LIMIT: usize = 60;

/// How long an address may be, in bytes.
const ADDRESS_LIMIT: usize = 2048;

/// How many of a station's tags are kept.
const MOST_TAGS: usize = 6;

/// The highest bitrate that is believed, in kbit/s.
const MOST_KBPS: u64 = 10_000;

/// A radio station.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Station {
    /// The directory's id for it: the same on every server.
    pub(crate) uuid: String,
    pub(crate) name: String,
    /// Where it sends from: `http` or `https`.
    pub(crate) stream: String,
    /// Its picture, at an `https` address.
    #[serde(default)]
    pub(crate) picture: Option<String>,
    /// Its country's name, and the two letters of it.
    #[serde(default)]
    pub(crate) country: String,
    #[serde(default)]
    pub(crate) code: String,
    #[serde(default)]
    pub(crate) codec: String,
    /// In kbit/s; 0 when the directory does not know.
    #[serde(default)]
    pub(crate) bitrate: u32,
    #[serde(default)]
    pub(crate) tags: Vec<String>,
}

/// What a row or a kept record says of a station, before any of it is
/// believed.
struct Said<'a> {
    uuid: &'a str,
    name: &'a str,
    /// Where it may send from, the likeliest first.
    streams: [&'a str; 2],
    picture: &'a str,
    country: &'a str,
    code: &'a str,
    codec: &'a str,
    bitrate: u64,
    tags: Vec<&'a str>,
}

/// The station there is in what was said, if there is one to play.
///
/// `nearby` lets through a stream on this computer or in its own network.
/// The directory's stations are never there: an address of that kind in
/// the directory would have the player ask something in the listener's
/// home for whoever wrote it. Only a directory that itself runs on this
/// computer, as a stand-in does, may point there.
fn tidy(said: &Said<'_>, nearby: bool) -> Option<Station> {
    if !is_uuid(said.uuid) {
        return None;
    }
    let name = plain(said.name, NAME_LIMIT);
    if name.is_empty() {
        return None;
    }
    let stream = said
        .streams
        .iter()
        .find_map(|address| stream_address(address, nearby))?;
    let code = if said.code.len() == 2 && said.code.bytes().all(|b| b.is_ascii_alphabetic()) {
        said.code.to_ascii_uppercase()
    } else {
        String::new()
    };
    let codec = plain(said.codec, 16);
    let known = !codec.is_empty()
        && !codec.eq_ignore_ascii_case("unknown")
        && codec
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+-./, ".contains(c));
    let mut tags = Vec::new();
    for tag in &said.tags {
        let tag = plain(tag, WORD_LIMIT);
        if !tag.is_empty() && !tags.contains(&tag) {
            tags.push(tag);
        }
        if tags.len() == MOST_TAGS {
            break;
        }
    }
    Some(Station {
        uuid: said.uuid.to_owned(),
        name,
        stream,
        picture: picture_address(said.picture),
        country: plain(said.country, WORD_LIMIT),
        code,
        codec: if known { codec } else { String::new() },
        bitrate: u32::try_from(said.bitrate)
            .ok()
            .filter(|kbps| u64::from(*kbps) <= MOST_KBPS)
            .unwrap_or(0),
        tags,
    })
}

impl Station {
    /// The station in one row of a reply. `None` for a row with no
    /// station to play in it, and for one the directory found dead when
    /// it last looked.
    pub(crate) fn read(row: &Value, nearby: bool) -> Option<Self> {
        if number(row, "lastcheckok") == Some(0) {
            return None;
        }
        tidy(
            &Said {
                uuid: text(row, "stationuuid"),
                name: text(row, "name"),
                // What the directory found the stream to be when it
                // followed the address it was given, which may be a
                // playlist or lead on somewhere else.
                streams: [text(row, "url_resolved"), text(row, "url")],
                picture: text(row, "favicon"),
                country: text(row, "country"),
                code: text(row, "countrycode"),
                codec: text(row, "codec"),
                bitrate: number(row, "bitrate").unwrap_or(0),
                tags: text(row, "tags").split(',').collect(),
            },
            nearby,
        )
    }

    /// The same station with nothing believed of it: for one read back
    /// from a file.
    pub(crate) fn checked(&self, nearby: bool) -> Option<Self> {
        tidy(
            &Said {
                uuid: &self.uuid,
                name: &self.name,
                streams: [&self.stream, ""],
                picture: self.picture.as_deref().unwrap_or_default(),
                country: &self.country,
                code: &self.code,
                codec: &self.codec,
                bitrate: u64::from(self.bitrate),
                tags: self.tags.iter().map(String::as_str).collect(),
            },
            nearby,
        )
    }

    /// The line under a station's name: where it is, what it plays and
    /// how it sounds, as far as the directory says.
    pub(crate) fn line(&self) -> String {
        let mut parts = Vec::new();
        if !self.country.is_empty() {
            parts.push(self.country.clone());
        } else if !self.code.is_empty() {
            parts.push(self.code.clone());
        }
        if !self.tags.is_empty() {
            let few = &self.tags[..self.tags.len().min(2)];
            parts.push(few.join(", "));
        }
        let sound = match (self.codec.as_str(), self.bitrate) {
            ("", 0) => String::new(),
            ("", kbps) => format!("{kbps} kbps"),
            (codec, 0) => codec.to_owned(),
            (codec, kbps) => format!("{codec} {kbps} kbps"),
        };
        if !sound.is_empty() {
            parts.push(sound);
        }
        parts.join(" · ")
    }

    /// The station as a track: it plays, queues and is kept as one. It
    /// has no length.
    pub(crate) fn track(&self, provider: &ProviderId, kept: bool) -> Option<Track> {
        let line = self.line();
        Some(Track {
            id: TrackId::new(provider.clone(), self.uuid.as_str()).ok()?,
            title: self.name.clone(),
            artists: if line.is_empty() {
                Vec::new()
            } else {
                vec![ArtistRef {
                    id: None,
                    name: line,
                }]
            },
            album: None,
            duration: None,
            artwork: Artwork(
                self.picture
                    .iter()
                    .map(|url| Thumbnail {
                        url: url.clone(),
                        width: None,
                        height: None,
                    })
                    .collect(),
            ),
            explicit: false,
            like: if kept {
                LikeStatus::Liked
            } else {
                LikeStatus::Indifferent
            },
        })
    }
}

/// The stations in a reply that lists some, in its order: at most
/// [`MOST_STATIONS`], and each only once.
pub(crate) fn stations(reply: &Value, nearby: bool) -> Vec<Station> {
    let mut found: Vec<Station> = Vec::new();
    for row in reply.as_array().map(Vec::as_slice).unwrap_or_default() {
        if found.len() == MOST_STATIONS {
            break;
        }
        if let Some(station) = Station::read(row, nearby)
            && found.iter().all(|other| other.uuid != station.uuid)
        {
            found.push(station);
        }
    }
    found
}

/// What stations are sorted under: a tag, or a country.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Kind {
    Tag(String),
    /// The two letters of a country, in capitals.
    Country(String),
}

impl Kind {
    /// The kind an id stands for. `None` for anything that is not the
    /// text [`Kind::id`] writes: an id comes back from the interface, and
    /// what it says goes into a request.
    pub(crate) fn of(raw: &str) -> Option<Self> {
        if let Some(tag) = raw.strip_prefix("tag:") {
            return is_tag(tag).then(|| Self::Tag(tag.to_owned()));
        }
        let code = raw.strip_prefix("country:")?;
        (code.len() == 2 && code.bytes().all(|b| b.is_ascii_uppercase()))
            .then(|| Self::Country(code.to_owned()))
    }

    pub(crate) fn id(&self, provider: &ProviderId) -> Option<CategoryId> {
        let raw = match self {
            Self::Tag(tag) => format!("tag:{tag}"),
            Self::Country(code) => format!("country:{code}"),
        };
        CategoryId::new(provider.clone(), raw).ok()
    }
}

/// Whether a tag is one to ask the directory about: what [`plain`] would
/// leave as it is, and not long.
fn is_tag(tag: &str) -> bool {
    !tag.is_empty() && tag.len() <= 4 * WORD_LIMIT && plain(tag, WORD_LIMIT) == tag
}

/// The tags in the reply that lists them, as categories.
pub(crate) fn tags(reply: &Value, provider: &ProviderId) -> Vec<Category> {
    kinds(reply, provider, |row| {
        let name = text(row, "name");
        // The directory writes its tags in small letters; the first is
        // set in a capital for a heading.
        is_tag(name).then(|| (Kind::Tag(name.to_owned()), capitalised(name)))
    })
}

/// The countries in the reply that lists them, as categories.
pub(crate) fn countries(reply: &Value, provider: &ProviderId) -> Vec<Category> {
    kinds(reply, provider, |row| {
        let kind = Kind::of(&format!("country:{}", text(row, "iso_3166_1")))?;
        let name = plain(text(row, "name"), WORD_LIMIT);
        (!name.is_empty()).then_some((kind, name))
    })
}

fn kinds(
    reply: &Value,
    provider: &ProviderId,
    read: impl Fn(&Value) -> Option<(Kind, String)>,
) -> Vec<Category> {
    let mut found: Vec<Category> = Vec::new();
    for row in reply.as_array().map(Vec::as_slice).unwrap_or_default() {
        if found.len() == MOST_KINDS {
            break;
        }
        // One with no station that works leads to an empty page.
        if number(row, "stationcount") == Some(0) {
            continue;
        }
        let Some((kind, title)) = read(row) else {
            continue;
        };
        if let Some(id) = kind.id(provider)
            && found.iter().all(|other| other.id != id)
        {
            found.push(Category {
                id,
                title,
                color: None,
            });
        }
    }
    found
}

/// A word with its first letter in a capital.
pub(crate) fn capitalised(word: &str) -> String {
    let mut letters = word.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => String::new(),
    }
}

/// Whether a text has the shape of the directory's ids: a UUID in small
/// letters. An id goes into the path of a request.
pub(crate) fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(at, byte)| match at {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte),
        })
}

/// A value of a row as text. Empty for one that is not there or is no
/// text.
fn text<'a>(row: &'a Value, key: &str) -> &'a str {
    row.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// A value of a row as a number: the directory writes some as text.
fn number(row: &Value, key: &str) -> Option<u64> {
    match row.get(key)? {
        Value::Number(number) => number.as_u64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

/// Words on one line with nothing in them but what can be read: every
/// run of blanks and control characters is one space, the marks that
/// turn text round or hide in it are gone, and no more than `limit`
/// characters are kept, with `…` where some were cut.
pub(crate) fn plain(words: &str, limit: usize) -> String {
    let mut tidy = String::new();
    let mut kept = 0;
    let mut gap = false;
    for c in words.chars() {
        if is_hidden(c) {
            continue;
        }
        if c.is_control() || c.is_whitespace() {
            gap = !tidy.is_empty();
            continue;
        }
        if kept + usize::from(gap) >= limit {
            tidy.push('…');
            break;
        }
        if std::mem::take(&mut gap) {
            tidy.push(' ');
            kept += 1;
        }
        tidy.push(c);
        kept += 1;
    }
    tidy
}

/// A character that shows as nothing and changes how what is around it
/// reads: which way it runs, or where it breaks.
fn is_hidden(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{061C}'
            | '\u{180E}'
            | '\u{200B}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2069}'
            | '\u{FEFF}'
            | '\u{FFF9}'..='\u{FFFB}'
    )
}

/// An address the player may be sent to for a station: `http` or `https`,
/// at a named host or an address, with no sign-in in it. Most stations
/// send over plain `http`, so that is let through. Handed on as the
/// address library writes it, not as it came. Where the player is sent
/// on from there is not looked at: see the top of this file.
pub(crate) fn stream_address(text: &str, nearby: bool) -> Option<String> {
    let url = address(text)?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    if !nearby && is_nearby(&url.host()?) {
        return None;
    }
    Some(url.into())
}

/// An address a picture may be fetched from: `https`, and not in the
/// listener's own network.
pub(crate) fn picture_address(text: &str) -> Option<String> {
    // Said of the text as it came: the interface goes by the same.
    if !text.starts_with("https://") {
        return None;
    }
    let url = address(text)?;
    if url.scheme() != "https" || is_nearby(&url.host()?) {
        return None;
    }
    Some(url.into())
}

/// An address that is one: not too long, with nothing in it that an
/// address has no place for, a host, and no name or password.
fn address(text: &str) -> Option<Url> {
    if text.len() > ADDRESS_LIMIT
        || text
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\' || is_hidden(c))
    {
        return None;
    }
    let url = Url::parse(text).ok()?;
    if !url.username().is_empty() || url.password().is_some() || url.host().is_none() {
        return None;
    }
    Some(url)
}

/// Whether a host is this computer or one of its own network, going by
/// its name or its number. A name is not looked up: one that leads home
/// all the same is not caught here.
fn is_nearby(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(name) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            // A name with no dot is one the local network gives out.
            !name.contains('.')
                || [".localhost", ".local", ".internal", ".lan", ".home.arpa"]
                    .iter()
                    .any(|end| name.ends_with(end))
        }
        Host::Ipv4(ip) => is_nearby_v4(*ip),
        Host::Ipv6(ip) => is_nearby_v6(*ip),
    }
}

fn is_nearby_v4(ip: Ipv4Addr) -> bool {
    let [first, second, ..] = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        // The range providers share among their customers.
        || (first == 100 && (64..128).contains(&second))
}

fn is_nearby_v6(ip: Ipv6Addr) -> bool {
    if let Some(inner) = ip.to_ipv4_mapped() {
        return is_nearby_v4(inner);
    }
    let first = ip.segments()[0];
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        // Addresses of a site's own, and of one link.
        || (first & 0xfe00) == 0xfc00
        || (first & 0xffc0) == 0xfe80
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const UUID: &str = "0f3a1b2c-4d5e-4f60-8a7b-9c0d1e2f3a4b";

    fn row() -> Value {
        json!({
            "stationuuid": UUID,
            "name": "Harbour FM",
            "url": "http://harbour.example/listen.pls",
            "url_resolved": "http://stream.harbour.example:8000/live",
            "favicon": "https://harbour.example/icon.png",
            "tags": "jazz,soul,late night",
            "country": "Portugal",
            "countrycode": "PT",
            "codec": "MP3",
            "bitrate": 128,
            "hls": 0,
            "lastcheckok": 1,
        })
    }

    fn with(key: &str, value: Value) -> Value {
        let mut row = row();
        row[key] = value;
        row
    }

    #[test]
    fn a_row_is_a_station() {
        let station = Station::read(&row(), false).expect("a station");
        assert_eq!(station.uuid, UUID);
        assert_eq!(station.name, "Harbour FM");
        assert_eq!(station.stream, "http://stream.harbour.example:8000/live");
        assert_eq!(
            station.picture.as_deref(),
            Some("https://harbour.example/icon.png")
        );
        assert_eq!(station.line(), "Portugal · jazz, soul · MP3 128 kbps");

        let provider = ProviderId::new("radio").expect("a valid id");
        let track = station.track(&provider, false).expect("a track");
        assert_eq!(track.id.to_string(), format!("radio:{UUID}"));
        assert_eq!(track.title, "Harbour FM");
        assert_eq!(track.duration, None);
        assert_eq!(track.like, LikeStatus::Indifferent);
        assert_eq!(track.artwork.0.len(), 1);
        assert_eq!(
            station.track(&provider, true).expect("a track").like,
            LikeStatus::Liked
        );
    }

    #[test]
    fn the_recorded_replies_are_read() {
        let search: Value =
            serde_json::from_str(include_str!("fixtures/stations_search.json")).expect("JSON");
        let found = stations(&search, false);
        let names: Vec<&str> = found.iter().map(|station| station.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "101 SMOOTH JAZZ",
                "Smooth Jazz Lounge",
                "Radio Swiss Jazz (AAC 192)"
            ]
        );
        // The stream the directory resolved, not the playlist it was
        // given, and plain `http` where that is what the station has.
        assert_eq!(found[0].stream, "http://jking.cdnstream1.com/b22139_128mp3");
        // A picture that is not `https` is none.
        assert_eq!(found[0].picture, None);
        assert_eq!(
            found[1].picture.as_deref(),
            Some("https://www.vip-radios.fm/favicon.ico")
        );
        assert_eq!(
            found[2].line(),
            "Switzerland · jazz, srg ssr · AAC 176 kbps"
        );

        let top: Value =
            serde_json::from_str(include_str!("fixtures/stations_top.json")).expect("JSON");
        let found = stations(&top, false);
        assert_eq!(found.len(), 3);
        // A bitrate of nothing is not said.
        assert_eq!(found[0].line(), "Italy · 1980s, 1990s · MP3");
    }

    #[test]
    fn a_row_without_a_station_to_play_is_dropped() {
        for (key, value) in [
            ("stationuuid", json!("")),
            ("stationuuid", json!("../../etc/passwd")),
            ("stationuuid", json!(UUID.to_uppercase())),
            ("stationuuid", json!(format!("{UUID}/../x"))),
            ("stationuuid", json!(7)),
            ("name", json!("")),
            ("name", json!(" \u{202e}\n\t ")),
            ("name", json!(null)),
            ("lastcheckok", json!(0)),
            ("lastcheckok", json!("0")),
        ] {
            assert_eq!(
                Station::read(&with(key, value.clone()), false),
                None,
                "{key}: {value}"
            );
        }
        let mut nowhere = row();
        nowhere["url"] = json!("");
        nowhere["url_resolved"] = json!("mms://old.example/stream");
        assert_eq!(Station::read(&nowhere, false), None);
        assert_eq!(Station::read(&json!("a station"), false), None);
        assert_eq!(Station::read(&json!(null), false), None);
    }

    #[test]
    fn the_address_it_was_given_is_used_where_the_resolved_one_is_no_good() {
        let station =
            Station::read(&with("url_resolved", json!("")), false).expect("still a station");
        assert_eq!(station.stream, "http://harbour.example/listen.pls");
    }

    #[test]
    fn a_stream_is_at_http_or_https_and_nowhere_else() {
        for good in [
            "http://stream.example/live",
            "https://stream.example:8443/live.mp3?x=1",
            "HTTP://Stream.Example/live",
            "http://203.0.113.7:8000/;",
            "https://[2001:db8::7]/live",
        ] {
            assert!(stream_address(good, false).is_some(), "{good}");
        }
        assert_eq!(
            stream_address("HTTP://Stream.Example/live", false).as_deref(),
            Some("http://stream.example/live"),
            "handed on as the library writes it"
        );
        for bad in [
            "",
            "stream.example/live",
            "file:///etc/passwd",
            "/etc/passwd",
            "edl://!mp4_dash,init=%4%/etc;%4%/etc",
            "lavfi://anullsrc",
            "av://lavfi:anullsrc",
            "memory://x",
            "fd://0",
            "appending://x",
            "smb://server/share/a.mp3",
            "rtmp://stream.example/live",
            "mms://stream.example/live",
            "ftp://stream.example/a.mp3",
            "javascript:alert(1)",
            "data:audio/mpeg;base64,AAAA",
            "http://",
            "http://user:secret@stream.example/live",
            "http://user@stream.example/live",
            "http://stream.example/a b",
            " http://stream.example/live",
            "http://stream.example/live\n",
            "http://stream.example/a\\b",
            "http://stream.example/a\u{0}",
            "http://stream.example/a\u{202e}",
        ] {
            assert_eq!(stream_address(bad, false), None, "{bad:?}");
            assert_eq!(stream_address(bad, true), None, "{bad:?}");
        }
        let long = format!("http://stream.example/{}", "a".repeat(ADDRESS_LIMIT));
        assert_eq!(stream_address(&long, false), None);
    }

    #[test]
    fn a_station_of_the_directory_is_not_in_the_listeners_own_network() {
        for near in [
            "http://127.0.0.1:8000/live",
            "http://127.1/live",
            "http://2130706433/live",
            "http://0x7f.0.0.1/live",
            "http://localhost/live",
            "http://LOCALHOST./live",
            "http://printer/live",
            "http://nas.local/live",
            "http://router.lan/admin?reboot=1",
            "http://box.home.arpa/live",
            "http://a.localhost/live",
            "http://10.0.0.1/live",
            "http://172.16.4.1/live",
            "http://192.168.1.1/live",
            "http://169.254.1.1/live",
            "http://100.64.0.1/live",
            "http://0.0.0.0/live",
            "http://[::1]/live",
            "http://[::]/live",
            "http://[fd00::1]/live",
            "http://[fe80::1]/live",
            "http://[::ffff:192.168.1.1]/live",
        ] {
            assert_eq!(stream_address(near, false), None, "{near}");
            // A directory on this computer may point there: a stand-in.
            assert!(stream_address(near, true).is_some(), "{near}");
        }
    }

    #[test]
    fn a_picture_is_at_https_and_out_in_the_world() {
        assert_eq!(
            picture_address("https://harbour.example/icon.png").as_deref(),
            Some("https://harbour.example/icon.png")
        );
        for bad in [
            "",
            "http://harbour.example/icon.png",
            "HTTPS://harbour.example/icon.png",
            "file:///home/me/.ssh/id_ed25519",
            "/usr/share/icons/a.png",
            "qrc:/a.png",
            "image://provider/a",
            "data:image/png;base64,AAAA",
            "https://",
            "https://user:secret@harbour.example/icon.png",
            "https://harbour.example/a b.png",
            "https://192.168.1.1/icon.png",
            "https://localhost/icon.png",
            "https://nas.local/icon.png",
        ] {
            assert_eq!(picture_address(bad), None, "{bad:?}");
        }
        let unlit = Station::read(
            &with("favicon", json!("http://harbour.example/i.png")),
            false,
        )
        .expect("a station all the same");
        assert_eq!(unlit.picture, None);
        let provider = ProviderId::new("radio").expect("a valid id");
        assert!(
            unlit
                .track(&provider, false)
                .expect("a track")
                .artwork
                .0
                .is_empty()
        );
    }

    #[test]
    fn words_are_one_readable_line_of_a_length_that_fits() {
        assert_eq!(plain("  Harbour \t FM \r\n", 120), "Harbour FM");
        assert_eq!(plain("Har\u{0}bour\u{1b}[31m FM", 120), "Har bour [31m FM");
        // Marks that turn text round or hide in it are gone.
        assert_eq!(plain("\u{202e}MF ruobraH\u{202c}", 120), "MF ruobraH");
        assert_eq!(plain("Har\u{200b}bour\u{feff}", 120), "Harbour");
        // What a writing needs to join its letters stays.
        assert_eq!(plain("می\u{200c}خواهم", 120), "می\u{200c}خواهم");
        assert_eq!(plain("abcdefgh", 5), "abcde…");
        assert_eq!(plain("abcde", 5), "abcde");
        assert_eq!(plain("ab cd ef", 5), "ab cd…");
        assert_eq!(plain("ab   cd", 5), "ab cd");
        assert_eq!(plain("ラジオ日本", 3), "ラジオ…");
        assert_eq!(plain("", 5), "");

        let long = Station::read(&with("name", json!("x".repeat(5000))), false).expect("a station");
        assert_eq!(long.name.chars().count(), NAME_LIMIT + 1);
    }

    #[test]
    fn what_else_a_row_says_is_kept_only_where_it_makes_sense() {
        let mut odd = row();
        odd["countrycode"] = json!("Portugal");
        odd["country"] = json!("Por\ntu\u{202e}gal");
        odd["codec"] = json!("<b>MP3</b>");
        odd["bitrate"] = json!(4_000_000_000_u64);
        odd["tags"] = json!("jazz,,  ,jazz,a\u{0}b,c,d,e,f,g,h");
        let station = Station::read(&odd, false).expect("a station");
        assert_eq!(station.code, "");
        assert_eq!(station.country, "Por tugal");
        assert_eq!(station.codec, "");
        assert_eq!(station.bitrate, 0);
        assert_eq!(station.tags, ["jazz", "a b", "c", "d", "e", "f"]);

        let mut text = row();
        text["bitrate"] = json!("96");
        text["codec"] = json!("AAC+");
        text["countrycode"] = json!("pt");
        let station = Station::read(&text, false).expect("a station");
        assert_eq!((station.bitrate, station.code.as_str()), (96, "PT"));
        assert_eq!(station.line(), "Portugal · jazz, soul · AAC+ 96 kbps");

        let mut bare = row();
        for key in ["country", "countrycode", "codec", "tags", "bitrate"] {
            bare[key] = json!(null);
        }
        let station = Station::read(&bare, false).expect("a station");
        assert_eq!(station.line(), "");
        let provider = ProviderId::new("radio").expect("a valid id");
        assert!(
            station
                .track(&provider, false)
                .expect("a track")
                .artists
                .is_empty()
        );
    }

    #[test]
    fn a_reply_is_read_to_a_limit_and_each_station_once() {
        let uuid = |n: usize| format!("{n:08x}-0000-4000-8000-000000000000");
        let rows: Vec<Value> = (0..MOST_STATIONS + 50)
            .map(|n| with("stationuuid", json!(uuid(n))))
            .chain([row(), row()])
            .collect();
        assert_eq!(stations(&json!(rows), false).len(), MOST_STATIONS);
        assert_eq!(stations(&json!([row(), 7, row(), null]), false).len(), 1);
        assert!(stations(&json!({"error": "no"}), false).is_empty());
        assert!(stations(&json!("no"), false).is_empty());
    }

    #[test]
    fn a_kept_station_is_believed_no_more_than_a_row() {
        let station = Station::read(&row(), false).expect("a station");
        assert_eq!(station.checked(false).as_ref(), Some(&station));

        let mut changed = station.clone();
        changed.stream = "file:///etc/passwd".into();
        assert_eq!(changed.checked(false), None);
        let mut changed = station.clone();
        changed.uuid = "../x".into();
        assert_eq!(changed.checked(false), None);
        let mut changed = station.clone();
        changed.picture = Some("file:///home/me/a.png".into());
        changed.name = "A\nB".into();
        let checked = changed.checked(false).expect("still a station");
        assert_eq!(checked.picture, None);
        assert_eq!(checked.name, "A B");
    }

    #[test]
    fn tags_and_countries_are_categories_with_ids_that_can_be_read_back() {
        let provider = ProviderId::new("radio").expect("a valid id");
        let reply: Value = serde_json::from_str(include_str!("fixtures/tags.json")).expect("JSON");
        let found = tags(&reply, &provider);
        let shown: Vec<(String, &str)> = found
            .iter()
            .map(|tag| (tag.id.to_string(), tag.title.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                ("radio:tag:pop".to_owned(), "Pop"),
                ("radio:tag:news".to_owned(), "News"),
                ("radio:tag:rock".to_owned(), "Rock"),
                ("radio:tag:talk".to_owned(), "Talk"),
            ]
        );
        assert_eq!(Kind::of(found[0].id.raw()), Some(Kind::Tag("pop".into())));

        let reply: Value =
            serde_json::from_str(include_str!("fixtures/countries.json")).expect("JSON");
        let found = countries(&reply, &provider);
        assert_eq!(found[1].id.to_string(), "radio:country:DE");
        assert_eq!(found[1].title, "Germany");
        assert_eq!(
            Kind::of(found[1].id.raw()),
            Some(Kind::Country("DE".into()))
        );

        // The count comes as text from some servers, and none is no page.
        let odd = json!([
            {"name": "empty", "stationcount": "0"},
            {"name": "full", "stationcount": "12"},
            {"name": "full", "stationcount": 3},
            {"name": "two\nlines", "stationcount": 3},
            {"name": "", "stationcount": 3},
            {"name": 7},
            "jazz",
        ]);
        let found = tags(&odd, &provider);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title, "Full");
        let odd = json!([
            {"name": "Nowhere", "iso_3166_1": "nowhere", "stationcount": 3},
            {"name": "Lower", "iso_3166_1": "pt", "stationcount": 3},
            {"name": "", "iso_3166_1": "PT", "stationcount": 3},
        ]);
        assert!(countries(&odd, &provider).is_empty());
    }

    #[test]
    fn an_id_from_outside_names_a_kind_or_nothing() {
        assert_eq!(
            Kind::of("tag:smooth jazz"),
            Some(Kind::Tag("smooth jazz".into()))
        );
        assert_eq!(Kind::of("country:PT"), Some(Kind::Country("PT".into())));
        for bad in [
            "",
            "anything",
            "tag:",
            "tag: jazz",
            "tag:jazz\n",
            "tag:a\u{0}b",
            "tag:a\u{202e}b",
            "country:",
            "country:pt",
            "country:PRT",
            "country:P1",
            "country:../",
            "state:PT",
        ] {
            assert_eq!(Kind::of(bad), None, "{bad:?}");
        }
        assert_eq!(Kind::of(&format!("tag:{}", "x".repeat(1000))), None);
    }

    #[test]
    fn an_id_has_the_shape_of_one() {
        assert!(is_uuid(UUID));
        for bad in [
            "",
            "0f3a1b2c4d5e4f608a7b9c0d1e2f3a4b",
            "0f3a1b2c-4d5e-4f60-8a7b-9c0d1e2f3a4",
            "0f3a1b2c-4d5e-4f60-8a7b-9c0d1e2f3a4bb",
            "0F3A1B2C-4D5E-4F60-8A7B-9C0D1E2F3A4B",
            "0f3a1b2c-4d5e-4f60-8a7b-9c0d1e2f3a4g",
            "0f3a1b2c/4d5e-4f60-8a7b-9c0d1e2f3a4b",
            "0f3a1b2c-4d5e-4f60-8a7b-9c0d1e2f3a4\u{e9}",
        ] {
            assert!(!is_uuid(bad), "{bad:?}");
        }
    }
}
