// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What to ask LRCLIB (<https://lrclib.net>) and how to read its answers.
//! Nothing here makes a request, so it can be tested anywhere.

use azmusic_plugin_sdk::http;
use serde_json::Value;

use crate::lrc;
use crate::netease::{song_names, title_keys};
use crate::{Lyrics, Wanted};

/// How far a record's length may be from the track's, in seconds, for its
/// timed lines to be trusted. LRCLIB's own matching allows two.
const SAME_LENGTH: f64 = 3.0;

/// The address that answers with the one record matching the track, or
/// with 404. `None` if the track names no artist, which the question needs.
pub(crate) fn get_url(wanted: &Wanted) -> Option<String> {
    let artist = wanted.artist()?;
    let duration = wanted.duration_s.map(|seconds| seconds.to_string());
    let mut pairs = vec![
        ("track_name", wanted.title.as_str()),
        ("artist_name", artist),
    ];
    if let Some(album) = &wanted.album {
        pairs.push(("album_name", album));
    }
    if let Some(duration) = &duration {
        pairs.push(("duration", duration));
    }
    Some(format!(
        "https://lrclib.net/api/get?{}",
        http::query(&pairs)
    ))
}

/// The address that answers with a list of records that might be the track.
pub(crate) fn search_url(wanted: &Wanted) -> String {
    let mut pairs = vec![("track_name", wanted.title.as_str())];
    if let Some(artist) = wanted.artist() {
        pairs.push(("artist_name", artist));
    }
    format!("https://lrclib.net/api/search?{}", http::query(&pairs))
}

/// Reads the answer to [`get_url`]. `None` if it holds no lyrics.
pub(crate) fn read_record(json: &str) -> Option<Lyrics> {
    lyrics_of(&serde_json::from_str(json).ok()?, true)
}

/// Reads the answer to [`search_url`] and picks the best record: one as
/// long as the track before any other, and timed lines before plain ones.
/// The timed lines of a record of another length would be out of step
/// (a live version, a radio edit), so such a record gives its plain text.
///
/// LRCLIB looks for the words of the title anywhere in a title, and so
/// answers "Home" with "Coming Home" as well. Only records that go by the
/// track's own name are read, whichever recording they say they are; and
/// for a track that names no artist, which any song of that name would
/// fit, only those that are as long.
pub(crate) fn read_search(json: &str, wanted: &Wanted) -> Option<Lyrics> {
    let duration_s = wanted.duration_s;
    let names = song_names(&wanted.title);
    let titles = title_keys(&wanted.title);
    let reply: Value = serde_json::from_str(json).ok()?;
    let mut best: Option<(u8, Lyrics)> = None;
    for record in reply.as_array()? {
        let title = record.get("trackName").and_then(Value::as_str);
        let title = title.unwrap_or_default();
        if !song_names(title).iter().any(|name| names.contains(name)) {
            continue;
        }
        let same_length = match (duration_s, record.get("duration").and_then(Value::as_f64)) {
            // Lengths are a few thousand seconds at most, well within f64.
            (Some(wanted), Some(found)) => (found - wanted as f64).abs() <= SAME_LENGTH,
            // Without a length to compare there is nothing to distrust.
            (None, _) => true,
            (Some(_), None) => false,
        };
        if wanted.artists.is_empty() && !(same_length && duration_s.is_some()) {
            continue;
        }
        let Some(lyrics) = lyrics_of(record, same_length) else {
            continue;
        };
        // That a song's backing track has no words says nothing of the song.
        let same_recording = || title_keys(title).iter().any(|key| titles.contains(key));
        if lyrics == Lyrics::Instrumental && !same_recording() {
            continue;
        }
        let rank = u8::from(same_length) * 2 + u8::from(matches!(lyrics, Lyrics::Synced(_)));
        if best.as_ref().is_none_or(|(best_rank, _)| rank > *best_rank) {
            best = Some((rank, lyrics));
        }
    }
    best.map(|(_, lyrics)| lyrics)
}

/// The lyrics in one record, taking its timed lines only if `timed`.
fn lyrics_of(record: &Value, timed: bool) -> Option<Lyrics> {
    let text = |key: &str| {
        record
            .get(key)
            .and_then(Value::as_str)
            .filter(|text| !text.trim().is_empty())
    };
    if timed {
        let lines = text("syncedLyrics").map(lrc::parse).unwrap_or_default();
        if !lines.is_empty() {
            return Some(Lyrics::Synced(lines));
        }
    }
    if let Some(plain) = text("plainLyrics") {
        return Some(Lyrics::Plain(
            plain.lines().map(|line| line.trim().to_owned()).collect(),
        ));
    }
    if let Some(synced) = text("syncedLyrics") {
        // Timed lines that are not trusted, and no plain text beside
        // them: show the words without the times.
        let lines: Vec<String> = lrc::parse(synced)
            .into_iter()
            .map(|line| line.text)
            .collect();
        if !lines.is_empty() {
            return Some(Lyrics::Plain(lines));
        }
    }
    let instrumental = record.get("instrumental").and_then(Value::as_bool) == Some(true);
    instrumental.then_some(Lyrics::Instrumental)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wanted() -> Wanted {
        Wanted {
            title: "Rock & Roll".to_owned(),
            artists: vec!["AC/DC".to_owned()],
            album: Some("Back in Black".to_owned()),
            duration_s: Some(255),
        }
    }

    #[test]
    fn builds_the_addresses() {
        assert_eq!(
            get_url(&wanted()).as_deref(),
            Some(
                "https://lrclib.net/api/get?track_name=Rock%20%26%20Roll&artist_name=AC%2FDC&album_name=Back%20in%20Black&duration=255"
            )
        );
        assert_eq!(
            search_url(&wanted()),
            "https://lrclib.net/api/search?track_name=Rock%20%26%20Roll&artist_name=AC%2FDC"
        );
        let bare = Wanted {
            artists: Vec::new(),
            album: None,
            duration_s: None,
            ..wanted()
        };
        assert_eq!(get_url(&bare), None);
        assert_eq!(
            search_url(&bare),
            "https://lrclib.net/api/search?track_name=Rock%20%26%20Roll"
        );
    }

    // The shape LRCLIB documents for a record, with made-up words.
    const RECORD: &str = r#"{
        "id": 1, "name": "A song", "trackName": "A song", "artistName": "Somebody",
        "albumName": "An album", "duration": 233.0, "instrumental": false,
        "plainLyrics": "one\ntwo\n", "syncedLyrics": "[00:17.12] one\n[00:21.50] two\n"
    }"#;

    #[test]
    fn reads_a_record() {
        let Some(Lyrics::Synced(lines)) = read_record(RECORD) else {
            panic!("no synced lyrics");
        };
        assert_eq!(lines.len(), 2);
        assert_eq!((lines[1].at_ms, lines[1].text.as_str()), (21_500, "two"));
    }

    #[test]
    fn falls_back_to_plain_then_instrumental_then_nothing() {
        let plain = RECORD.replace(r#""[00:17.12] one\n[00:21.50] two\n""#, "null");
        assert_eq!(
            read_record(&plain),
            Some(Lyrics::Plain(vec!["one".to_owned(), "two".to_owned()]))
        );
        let instrumental = r#"{"instrumental": true, "plainLyrics": null, "syncedLyrics": null}"#;
        assert_eq!(read_record(instrumental), Some(Lyrics::Instrumental));
        let empty = r#"{"instrumental": false, "plainLyrics": "", "syncedLyrics": null}"#;
        assert_eq!(read_record(empty), None);
        assert_eq!(read_record("<html>not json</html>"), None);
    }

    fn titled(title: &str, duration_s: Option<u64>) -> Wanted {
        Wanted {
            title: title.to_owned(),
            artists: vec!["Somebody".to_owned()],
            album: None,
            duration_s,
        }
    }

    fn found(duration: f64, plain: &str, synced: &str) -> String {
        named("A song", duration, plain, synced)
    }

    fn named(title: &str, duration: f64, plain: &str, synced: &str) -> String {
        let field = |text: &str| match text {
            "" => "null".to_owned(),
            text => format!("{text:?}"),
        };
        format!(
            r#"{{"trackName": {title:?}, "duration": {duration}, "instrumental": false, "plainLyrics": {}, "syncedLyrics": {}}}"#,
            field(plain),
            field(synced)
        )
    }

    #[test]
    fn search_prefers_the_same_length_then_timed_lines() {
        let reply = format!(
            "[{},{},{},{}]",
            found(300.0, "live", "[00:01.00] live"),
            found(233.0, "plain", ""),
            found(234.5, "", "[00:01.00] timed"),
            found(233.0, "", ""),
        );
        let Some(Lyrics::Synced(lines)) = read_search(&reply, &titled("A song", Some(233))) else {
            panic!("no synced lyrics");
        };
        assert_eq!(lines[0].text, "timed");
    }

    #[test]
    fn search_does_not_trust_the_times_of_another_length() {
        let reply = format!("[{}]", found(300.0, "", "[00:01.00] live"));
        assert_eq!(
            read_search(&reply, &titled("A song", Some(233))),
            Some(Lyrics::Plain(vec!["live".to_owned()]))
        );
        // With no length to compare, the times are all there is to go on.
        assert!(matches!(
            read_search(&reply, &titled("A song", None)),
            Some(Lyrics::Synced(_))
        ));
    }

    #[test]
    fn a_song_that_only_has_the_words_of_the_title_in_its_own_is_another() {
        // LRCLIB looks for the words of the title in every title.
        let other = named("Coming Home", 233.0, "another", "[00:01.00] another");
        let home = titled("Home", Some(233));
        assert_eq!(read_search(&format!("[{other}]"), &home), None);
        // And of another length its plain text is no better.
        let other = named("Coming Home", 180.0, "another", "");
        assert_eq!(read_search(&format!("[{other}]"), &home), None);

        let words = |title: &str, home: &Wanted| {
            let record = named(title, 300.0, "sung", "");
            read_search(&format!("[{other},{record}]"), home).is_some()
        };
        for same in [
            "home",
            "Home (Live)",
            "Home - Live at the Hall",
            "Home (feat. Somebody)",
            "Home - Remastered 2011",
            "HOME [Radio Edit]",
        ] {
            assert!(words(same, &home), "{same}");
        }
        for another in ["Home Again", "Home - Coming Back", "Take Me Home (Live)"] {
            assert!(!words(another, &home), "{another}");
        }
        assert!(words("アイドル", &titled("アイドル (Idol)", Some(233))));
        assert!(words("Home", &titled("Home - Radio Edit", Some(233))));
    }

    #[test]
    fn a_song_is_not_without_words_because_its_backing_track_is() {
        let backing = named("Home (Instrumental)", 233.0, "", "").replace("false", "true");
        let sung = named("Home", 240.0, "sung", "");
        let home = titled("Home", Some(233));
        assert_eq!(
            read_search(&format!("[{backing},{sung}]"), &home),
            Some(Lyrics::Plain(vec!["sung".to_owned()]))
        );
        assert_eq!(read_search(&format!("[{backing}]"), &home), None);
        let backing_track = titled("Home (Instrumental)", Some(233));
        assert_eq!(
            read_search(&format!("[{backing}]"), &backing_track),
            Some(Lyrics::Instrumental)
        );
    }

    #[test]
    fn a_title_alone_is_not_enough_to_tell_a_song_by() {
        // A file with no artist in it. Many songs are called "Home".
        let reply = format!("[{}]", found(300.0, "somebody's", ""));
        let nobodys = |duration_s| Wanted {
            artists: Vec::new(),
            ..titled("A song", duration_s)
        };
        assert_eq!(read_search(&reply, &nobodys(Some(233))), None);
        assert_eq!(read_search(&reply, &nobodys(None)), None);
        assert!(read_search(&reply, &nobodys(Some(300))).is_some());
    }

    #[test]
    fn search_with_nothing_usable_finds_nothing() {
        assert_eq!(read_search("[]", &titled("A song", Some(233))), None);
        assert_eq!(
            read_search(
                &format!("[{}]", found(233.0, "", "")),
                &titled("A song", Some(233))
            ),
            None
        );
        assert_eq!(
            read_search(r#"{"statusCode": 500}"#, &titled("A song", Some(233))),
            None
        );
    }
}
