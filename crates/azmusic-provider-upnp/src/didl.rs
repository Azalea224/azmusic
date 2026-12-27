// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a media server lists: the DIDL-Lite document in the answer to a
//! Browse or a Search.
//!
//! Written from the ContentDirectory:1 service template: its section
//! 2.5.4 for the document, appendix A for `res` and its attributes
//! (`duration` is `H*:MM:SS.F*`, `size` is in bytes), and
//! section 7 for the classes.
//!
//! Only sound is read: items whose class is `object.item.audioItem` or
//! under it, and containers, by their class. A row that cannot be read
//! is left out and the others stay: one with no id or no title, one
//! whose text names an entity nobody declared or runs past the limits,
//! one that was still open where the document broke off.
//!
//! **Which `res` a track plays from.** A track can have several: the file
//! and versions the server would convert it to. Only one at the
//! server's own number is looked at ([`Home`]); any other is dropped
//! here and so never reaches the audio engine. Of those, in this order:
//!
//! 1. one that is fetched by `http-get` and is sound a player can tell
//!    by itself (`audio/…`, or Ogg and FLAC under `application/`), never
//!    bare samples (`audio/L16` and its kin), which say nothing of their
//!    own rate;
//! 2. the file as it is before one the server converts
//!    (`DLNA.ORG_CI=1` in the fourth field of `protocolInfo`: that mark
//!    is DLNA's and was written from memory, not from a document read);
//! 3. a kind of file that is known before one that is only called audio;
//! 4. the first the server lists.

use std::time::Duration;

use url::Url;

use crate::address::Home;
use crate::xml::{self, Element, Limits, clean};

/// How a list is read. Two hundred rows of a dozen elements each are
/// asked for at a time; a server that sends more is read up to here.
const LIMITS: Limits = Limits {
    depth: 8,
    elements: 20_000,
    text: 4_096,
};

/// How long a title, and a name, may be.
const MOST_TITLE: usize = 300;
const MOST_NAME: usize = 200;

/// How many artists are kept of one row.
const MOST_ARTISTS: usize = 8;

/// The longest id of the server's own that is kept. It is only ever
/// handed back to the server it came from.
const MOST_ID: usize = 1_024;

/// The longest length of a track that is believed.
const LONGEST: Duration = Duration::from_secs(100 * 60 * 60);

/// What a row is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Track,
    Album,
    Artist,
    Playlist,
    /// Any other container: a folder, a genre, a server's own grouping.
    Folder,
}

/// One row of a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Thing {
    /// The server's own id for it.
    pub(crate) object: String,
    pub(crate) kind: Kind,
    pub(crate) title: String,
    pub(crate) artists: Vec<String>,
    pub(crate) album: Option<String>,
    pub(crate) year: Option<u16>,
    /// Its picture, at the server's own number.
    pub(crate) cover: Option<Url>,
    /// What a track plays from. A track without one is not listed.
    pub(crate) sound: Option<Sound>,
    /// How many things a container says it holds.
    pub(crate) children: Option<u32>,
}

/// Where a track's audio is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Sound {
    /// At the server's own number.
    pub(crate) url: Url,
    /// What kind of file the server says it is, such as `audio/flac`.
    pub(crate) kind: String,
    pub(crate) duration: Option<Duration>,
    pub(crate) bitrate_kbps: Option<u32>,
}

/// What a list came to.
#[derive(Debug, Default)]
pub(crate) struct Listed {
    /// The rows that could be read and are sound to play or to open.
    pub(crate) things: Vec<Thing>,
    /// How many rows of the list were looked at, read or not: what the server counts
    /// when it says where the next part begins.
    pub(crate) rows: usize,
}

/// Reads a list. `base` is the address the list was asked for at, which
/// a relative address in it is read against. Rows past the first `most`
/// are left out, and not counted.
pub(crate) fn read(text: &str, home: Home, base: &Url, most: usize) -> Listed {
    let Some(root) = xml::read(text, LIMITS)
        .root
        .filter(|root| root.name == "DIDL-Lite")
    else {
        return Listed::default();
    };
    let rows = || {
        root.children
            .iter()
            .filter(|row| matches!(row.name.as_str(), "item" | "container"))
            .take(most)
    };
    Listed {
        things: rows()
            .filter(|row| row.sound())
            .filter_map(|row| thing(row, home, base))
            .collect(),
        rows: rows().count(),
    }
}

fn thing(row: &Element, home: Home, base: &Url) -> Option<Thing> {
    let class = row.text_of("class").unwrap_or_default();
    let kind = match row.name.as_str() {
        "item" => under(class, "object.item.audioItem").then_some(Kind::Track)?,
        "container" => {
            if under(class, "object.container.album.musicAlbum")
                || class == "object.container.album"
            {
                Kind::Album
            } else if under(class, "object.container.person") {
                Kind::Artist
            } else if under(class, "object.container.playlistContainer") {
                Kind::Playlist
            } else {
                Kind::Folder
            }
        }
        _ => return None,
    };
    let object = row
        .attribute("id")
        .filter(|id| !id.is_empty() && id.len() <= MOST_ID && !id.chars().any(char::is_control))?;
    let title = Some(clean(row.text_of("title")?, MOST_TITLE)).filter(|title| !title.is_empty())?;
    let names = |name: &str| -> Vec<String> {
        row.all(name)
            .map(|element| clean(&element.text, MOST_NAME))
            .filter(|name| !name.is_empty())
            .take(MOST_ARTISTS)
            .collect()
    };
    let mut artists = names("artist");
    if artists.is_empty() {
        artists = names("creator");
    }
    artists.dedup();
    let sound = match kind {
        Kind::Track => Some(sound_of(row, home, base)?),
        _ => None,
    };
    Some(Thing {
        object: object.to_owned(),
        kind,
        title,
        artists,
        album: row
            .text_of("album")
            .map(|album| clean(album, MOST_TITLE))
            .filter(|album| !album.is_empty()),
        year: row.text_of("date").and_then(year),
        cover: row
            .all("albumArtURI")
            .find_map(|art| home.address(base, &art.text)),
        sound,
        children: row.attribute("childCount").and_then(|n| n.parse().ok()),
    })
}

/// Whether a class is `base` or derived from it.
fn under(class: &str, base: &str) -> bool {
    class
        .strip_prefix(base)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

/// The year a date begins with.
fn year(date: &str) -> Option<u16> {
    let digits = date.get(..4)?;
    let year = digits
        .parse()
        .ok()
        .filter(|year| (1000..=9999).contains(year))?;
    date[4..]
        .chars()
        .next()
        .is_none_or(|next| !next.is_ascii_digit())
        .then_some(year)
}

/// The `res` a track is played from, by the order at the top of this
/// file.
fn sound_of(row: &Element, home: Home, base: &Url) -> Option<Sound> {
    row.all("res")
        .enumerate()
        .filter_map(|(place, res)| {
            let mut fields = res.attribute("protocolInfo")?.splitn(4, ':');
            let (protocol, _network, format) = (fields.next()?, fields.next()?, fields.next()?);
            let more = fields.next().unwrap_or_default();
            if !protocol.eq_ignore_ascii_case("http-get") {
                return None;
            }
            let kind = format
                .split(';')
                .next()
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            let known = known(&kind)?;
            let url = home.address(base, &res.text)?;
            let converted = more
                .split(';')
                .any(|part| part.trim().eq_ignore_ascii_case("DLNA.ORG_CI=1"));
            let duration = res.attribute("duration").and_then(duration);
            let sound = Sound {
                url,
                kind,
                duration,
                bitrate_kbps: bitrate(res.attribute("size"), duration),
            };
            Some(((converted, !known, place), sound))
        })
        .min_by_key(|(order, _)| *order)
        .map(|(_, sound)| sound)
}

/// The bit rate, worked out from how big the file is and how long it
/// plays. `res@bitrate` is not looked at: the template has it in bytes a
/// second, MiniDLNA 1.3.3 writes bits a second there, and nothing in a
/// list says which it is.
fn bitrate(size: Option<&str>, duration: Option<Duration>) -> Option<u32> {
    let bytes: u64 = size?.trim().parse().ok()?;
    let kbps = (bytes as f64 * 8.0 / duration?.as_secs_f64() / 1000.0).round();
    (1.0..=100_000.0).contains(&kbps).then_some(kbps as u32)
}

/// Whether a kind of file is one a player can tell by itself: `None` for
/// what is no sound at all or is bare samples, `Some(true)` for a kind
/// known by name.
fn known(kind: &str) -> Option<bool> {
    const BY_NAME: [&str; 30] = [
        "mpeg",
        "mp3",
        "mp4",
        "m4a",
        "x-m4a",
        "aac",
        "aacp",
        "x-aac",
        "flac",
        "x-flac",
        "ogg",
        "vorbis",
        "opus",
        "wav",
        "x-wav",
        "wave",
        "vnd.wave",
        "x-ms-wma",
        "aiff",
        "x-aiff",
        "x-matroska",
        "webm",
        "x-ape",
        "x-wavpack",
        "x-musepack",
        "x-dsd",
        "x-dsf",
        "x-dff",
        "3gpp",
        "amr",
    ];
    match kind.split_once('/')? {
        ("application", "ogg" | "flac" | "x-flac") => Some(true),
        // Samples with no word on their rate or their channels.
        ("audio", "l8" | "l16" | "l20" | "l24" | "lpcm" | "basic") => None,
        ("audio", name) if !name.is_empty() => Some(BY_NAME.contains(&name)),
        _ => None,
    }
}

/// A length as `res@duration` writes it: `H*:MM:SS`, with a fraction as
/// `.F*` or `.F0/F1`, and maybe a sign in front.
pub(crate) fn duration(text: &str) -> Option<Duration> {
    let text = text.trim();
    if text.starts_with('-') {
        return None;
    }
    let text = text.strip_prefix('+').unwrap_or(text);
    let mut parts = text.split(':');
    let (hours, minutes, seconds) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let whole = |digits: &str, most: u64| -> Option<u64> {
        if digits.len() > 6 || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        // No digits at all is none of them, as the template says of hours.
        let number = if digits.is_empty() {
            0
        } else {
            digits.parse().ok()?
        };
        (number <= most).then_some(number)
    };
    let (seconds, fraction) = seconds.split_once('.').unwrap_or((seconds, ""));
    if minutes.is_empty() || seconds.is_empty() {
        return None;
    }
    let all = whole(hours, 99_999)? * 3600 + whole(minutes, 59)? * 60 + whole(seconds, 59)?;
    let fraction = match fraction.split_once('/') {
        Some((part, of)) => {
            let (part, of) = (whole(part, 999_999)?, whole(of, 999_999)?);
            if of == 0 || part >= of {
                return None;
            }
            part as f64 / of as f64
        }
        None => {
            if !fraction.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            // Cut only once it is known to be digits, a byte each: what a
            // server writes here may have a longer letter at the cut.
            let digits = &fraction[..fraction.len().min(6)];
            if digits.is_empty() {
                0.0
            } else {
                digits.parse::<f64>().ok()? / 10_f64.powi(digits.len() as i32)
            }
        }
    };
    let length = Duration::from_secs(all) + Duration::from_secs_f64(fraction);
    (length <= LONGEST && !length.is_zero()).then_some(length)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home() -> Home {
        Home::at("192.168.1.20".parse().expect("a number")).expect("a home")
    }

    fn base() -> Url {
        Url::parse("http://192.168.1.20:8200/ctl/ContentDir").expect("an address")
    }

    fn list(rows: &str) -> Vec<Thing> {
        let text = format!(
            r#"<DIDL-Lite xmlns:dc="http://purl.org/dc/elements/1.1/"
                 xmlns:upnp="urn:schemas-upnp-org:metadata-1-0/upnp/"
                 xmlns="urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/">{rows}</DIDL-Lite>"#
        );
        read(&text, home(), &base(), usize::MAX).things
    }

    fn track(id: &str, title: &str, inside: &str) -> String {
        format!(
            r#"<item id="{id}" parentID="64$1" restricted="1"><dc:title>{title}</dc:title>
               <upnp:class>object.item.audioItem.musicTrack</upnp:class>{inside}</item>"#
        )
    }

    fn res(info: &str, address: &str) -> String {
        format!(
            r#"<res protocolInfo="{info}" duration="0:03:20.500" bitrate="40000" size="8020000">{address}</res>"#
        )
    }

    const MP3: &str = "http-get:*:audio/mpeg:DLNA.ORG_PN=MP3;DLNA.ORG_OP=01;DLNA.ORG_CI=0";

    #[test]
    fn a_track_is_read_with_what_the_server_says_of_it() {
        let rows = track(
            "64$1$2",
            " Kelp   Forest ",
            &format!(
                "<dc:creator>The Limpets</dc:creator><upnp:artist role=\"Performer\">The Limpets\
                 </upnp:artist><upnp:artist>Sandpiper &amp; Sons</upnp:artist>\
                 <upnp:album>Tide Pools</upnp:album><dc:date>2026-03-01</dc:date>\
                 <upnp:albumArtURI>/AlbumArt/7-22.jpg</upnp:albumArtURI>{}",
                res(MP3, "http://192.168.1.20:8200/MediaItems/22.mp3")
            ),
        );
        let things = list(&rows);
        assert_eq!(things.len(), 1);
        let thing = &things[0];
        assert_eq!(thing.object, "64$1$2");
        assert_eq!(thing.kind, Kind::Track);
        assert_eq!(thing.title, "Kelp Forest");
        assert_eq!(thing.artists, ["The Limpets", "Sandpiper & Sons"]);
        assert_eq!(thing.album.as_deref(), Some("Tide Pools"));
        assert_eq!(thing.year, Some(2026));
        assert_eq!(
            thing.cover.as_ref().map(Url::as_str),
            Some("http://192.168.1.20:8200/AlbumArt/7-22.jpg")
        );
        let sound = thing.sound.as_ref().expect("it plays");
        assert_eq!(
            sound.url.as_str(),
            "http://192.168.1.20:8200/MediaItems/22.mp3"
        );
        assert_eq!(sound.kind, "audio/mpeg");
        assert_eq!(sound.duration, Some(Duration::from_millis(200_500)));
        assert_eq!(sound.bitrate_kbps, Some(320));
    }

    #[test]
    fn containers_are_told_apart_by_their_class() {
        let container = |id: &str, class: &str| {
            format!(
                r#"<container id="{id}" parentID="0" childCount="4" searchable="1">
                   <dc:title>{id}</dc:title><upnp:class>{class}</upnp:class></container>"#
            )
        };
        let rows = [
            container("a", "object.container.album.musicAlbum"),
            container("b", "object.container.album"),
            container("c", "object.container.person.musicArtist"),
            container("d", "object.container.person"),
            container("e", "object.container.playlistContainer"),
            container("f", "object.container.storageFolder"),
            container("g", "object.container.genre.musicGenre"),
            container("h", "object.container"),
            container("i", "object.container.album.photoAlbum"),
            container("j", "object.container.albumish"),
            container("k", ""),
        ]
        .concat();
        let kinds: Vec<_> = list(&rows).iter().map(|thing| thing.kind).collect();
        use Kind::{Album, Artist, Folder, Playlist};
        assert_eq!(
            kinds,
            [
                Album, Album, Artist, Artist, Playlist, Folder, Folder, Folder, Folder, Folder,
                Folder
            ]
        );
        assert_eq!(list(&rows)[0].children, Some(4));
    }

    #[test]
    fn only_sound_is_listed() {
        let address = "http://192.168.1.20:8200/MediaItems/1";
        let item = |class: &str| {
            track("x", "A thing", &res(MP3, address))
                .replace("object.item.audioItem.musicTrack", class)
        };
        for class in [
            "object.item.audioItem",
            "object.item.audioItem.musicTrack",
            "object.item.audioItem.audioBook",
            "object.item.audioItem.audioBroadcast",
        ] {
            assert_eq!(list(&item(class)).len(), 1, "{class}");
        }
        for class in [
            "object.item.videoItem",
            "object.item.videoItem.movie",
            "object.item.imageItem.photo",
            "object.item.playlistItem",
            "object.item.textItem",
            "object.item",
            "object.item.audioItemish",
            "",
        ] {
            assert!(list(&item(class)).is_empty(), "{class}");
        }
        // A track with nothing to play it from is not listed either.
        assert!(list(&track("x", "Silent", "")).is_empty());
        // Nor is what is neither an item nor a container.
        assert!(list("<desc id=\"x\"><dc:title>t</dc:title></desc>").is_empty());
    }

    #[test]
    fn a_res_anywhere_but_at_the_server_is_dropped() {
        for address in [
            "http://192.168.1.21:8200/MediaItems/1.mp3",
            "http://8.8.8.8/1.mp3",
            "https://music.example/1.mp3",
            "http://nas.local:8200/MediaItems/1.mp3",
            "http://localhost:8200/MediaItems/1.mp3",
            "http://192.168.1.20@music.example/1.mp3",
            "file:///home/robin/1.mp3",
            "rtsp://192.168.1.20/1",
            "",
        ] {
            assert!(
                list(&track("x", "Elsewhere", &res(MP3, address))).is_empty(),
                "{address}"
            );
        }
        // One of several at another computer is passed over for the one
        // that is the server's own, wherever it stands.
        let both = format!(
            "{}{}",
            res(MP3, "http://8.8.8.8/1.mp3"),
            res(MP3, "/MediaItems/1.mp3")
        );
        let things = list(&track("x", "Both", &both));
        assert_eq!(
            things[0].sound.as_ref().expect("it plays").url.as_str(),
            "http://192.168.1.20:8200/MediaItems/1.mp3"
        );
        // And a cover elsewhere is no cover.
        let cover = format!(
            "<upnp:albumArtURI>http://8.8.8.8/a.jpg</upnp:albumArtURI>{}",
            res(MP3, "/MediaItems/1.mp3")
        );
        assert_eq!(list(&track("x", "Covered", &cover))[0].cover, None);
    }

    #[test]
    fn the_file_itself_is_played_before_a_conversion() {
        let chosen = |resources: &[(&str, &str)]| -> Option<String> {
            let inside: String = resources
                .iter()
                .map(|(info, name)| res(info, &format!("/{name}")))
                .collect();
            list(&track("x", "Choice", &inside))
                .pop()
                .and_then(|thing| thing.sound)
                .map(|sound| sound.url.path().trim_start_matches('/').to_owned())
        };
        const FLAC: &str = "http-get:*:audio/flac:*";
        const TO_MP3: &str = "http-get:*:audio/mpeg:DLNA.ORG_PN=MP3;DLNA.ORG_CI=1";
        const PCM: &str = "http-get:*:audio/L16;rate=44100;channels=2:DLNA.ORG_PN=LPCM";
        const ODD: &str = "http-get:*:audio/x-made-up:*";
        // The original, wherever it stands.
        assert_eq!(chosen(&[(TO_MP3, "t"), (FLAC, "f")]).as_deref(), Some("f"));
        assert_eq!(chosen(&[(FLAC, "f"), (TO_MP3, "t")]).as_deref(), Some("f"));
        // Even one of a kind not known by name.
        assert_eq!(chosen(&[(TO_MP3, "t"), (ODD, "o")]).as_deref(), Some("o"));
        // A known kind before an unknown one, both originals.
        assert_eq!(chosen(&[(ODD, "o"), (MP3, "m")]).as_deref(), Some("m"));
        // The first listed, all else being equal.
        assert_eq!(chosen(&[(MP3, "m"), (FLAC, "f")]).as_deref(), Some("m"));
        // Bare samples never, and a conversion when it is all there is.
        assert_eq!(chosen(&[(PCM, "p"), (TO_MP3, "t")]).as_deref(), Some("t"));
        assert_eq!(chosen(&[(PCM, "p")]), None);
        // Not what is fetched some other way, and not what is no sound.
        assert_eq!(chosen(&[("rtsp-rtp-udp:*:audio/mpeg:*", "r")]), None);
        assert_eq!(chosen(&[("http-get:*:video/mp4:*", "v")]), None);
        assert_eq!(chosen(&[("http-get:*:image/jpeg:*", "i")]), None);
        assert_eq!(chosen(&[("internal:192.168.1.20:audio/mpeg:*", "i")]), None);
        assert_eq!(chosen(&[("nonsense", "n")]), None);
        assert_eq!(
            chosen(&[("HTTP-GET:*:Application/OGG:*", "g")]).as_deref(),
            Some("g")
        );
    }

    #[test]
    fn a_row_that_cannot_be_read_is_left_out_and_the_rest_kept() {
        let good = |id: &str| track(id, id, &res(MP3, "/MediaItems/1.mp3"));
        let long = "x".repeat(5_000);
        let rows = [
            good("first"),
            // An entity nobody declared, in a part that is not even used.
            track(
                "bomb",
                "Boom",
                &format!("<dc:description>&lol9;</dc:description>{}", res(MP3, "/1")),
            ),
            // No title, a title of nothing, no id.
            track("untitled", "", &res(MP3, "/1")),
            track("blank", " \u{0} ", &res(MP3, "/1")),
            track("", "No id", &res(MP3, "/1")),
            // Text past the limit.
            track(
                "long",
                "Long",
                &format!("<dc:description>{long}</dc:description>{}", res(MP3, "/1")),
            ),
            good("second"),
            // Deeper than anything a server sends.
            track(
                "deep",
                "Deep",
                &format!(
                    "{}{}{}",
                    "<a>".repeat(20),
                    "</a>".repeat(20),
                    res(MP3, "/1")
                ),
            ),
            good("third"),
        ]
        .concat();
        let titles: Vec<_> = list(&rows).into_iter().map(|thing| thing.title).collect();
        assert_eq!(titles, ["first", "second", "third"]);

        // What was whole before the document broke off is kept.
        let broken = format!("{}{}", good("whole"), &good("cut")[..120]);
        let text = format!("<DIDL-Lite>{broken}");
        let listed = read(&text, home(), &base(), usize::MAX);
        assert_eq!((listed.things.len(), listed.rows), (1, 2));
        assert_eq!(listed.things[0].title, "whole");
    }

    #[test]
    fn words_from_a_server_are_cut_and_cleaned() {
        let title = format!("\u{202E}Kelp\u{1b}]0;x\u{7} {}", "y".repeat(1_000));
        let rows = track(
            "x",
            &title,
            &format!(
                "<upnp:artist>{}</upnp:artist>{}",
                "z".repeat(1_000),
                res(MP3, "/1")
            ),
        );
        let thing = list(&rows).pop().expect("a track");
        assert!(thing.title.starts_with("Kelp ]0;x y"));
        assert_eq!(thing.title.chars().count(), MOST_TITLE);
        assert_eq!(thing.artists[0].chars().count(), MOST_NAME);
        // No more artists than a row can show.
        let crowd: String = (0..50)
            .map(|n| format!("<upnp:artist>A{n}</upnp:artist>"))
            .collect();
        let thing = list(&track("x", "Crowd", &format!("{crowd}{}", res(MP3, "/1"))))
            .pop()
            .expect("a track");
        assert_eq!(thing.artists.len(), MOST_ARTISTS);
    }

    #[test]
    fn a_document_that_is_no_list_holds_nothing() {
        for text in [
            "",
            "<html><item id=\"1\"/></html>",
            "<!DOCTYPE DIDL-Lite [<!ENTITY x \"y\">]><DIDL-Lite></DIDL-Lite>",
            "{\"items\":[]}",
        ] {
            assert!(
                read(text, home(), &base(), usize::MAX).things.is_empty(),
                "{text}"
            );
        }
    }

    #[test]
    fn lengths_are_read_as_the_template_writes_them() {
        let seconds = |text: &str| duration(text).map(|length| length.as_secs_f64());
        assert_eq!(seconds("0:03:20"), Some(200.0));
        assert_eq!(seconds("0:03:20.500"), Some(200.5));
        assert_eq!(seconds("1:00:00.000"), Some(3600.0));
        assert_eq!(seconds(":03:20"), Some(200.0));
        assert_eq!(seconds("+0:00:01."), Some(1.0));
        assert_eq!(seconds("0:00:01.1/4"), Some(1.25));
        assert_eq!(seconds(" 00:03:20.0 "), Some(200.0));
        for not in [
            "",
            "3:20",
            "200",
            "0:3:20:1",
            "0:60:00",
            "0:00:60",
            "-0:03:20",
            "0:aa:20",
            "0:03:20.x",
            // A letter of two bytes, the sixth and the seventh.
            "0:00:01.12345é",
            "0:00:01.12345é/2",
            "0:03:20.4/4",
            "0:03:20.1/0",
            "0:00:00",
            "0::20",
            "0:03:",
            "999999:00:00",
            "0:03:2 0",
        ] {
            assert_eq!(duration(not), None, "{not:?}");
        }
    }

    #[test]
    fn a_year_is_four_digits_at_the_start() {
        assert_eq!(year("2026-03-01"), Some(2026));
        assert_eq!(year("1999"), Some(1999));
        for not in ["", "99", "20261231", "abcd-01-01", "0000-01-01"] {
            assert_eq!(year(not), None, "{not}");
        }
    }
}
