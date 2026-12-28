// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What to ask NetEase Cloud Music (<https://music.163.com>) and how to
//! read its answers. Nothing here makes a request, so it can be tested
//! anywhere.
//!
//! NetEase publishes no interface for others to use. The two addresses
//! here are ones its own web player asks, and they answer without a
//! sign-in: a search, which gives songs with their ids, and the lyrics of
//! a song by its id. Either may change or close without notice, which is
//! why LRCLIB is asked next.
//!
//! A search there finds something for nearly any words, so most of this
//! file is about telling whether what it found is the song that is
//! playing. Lyrics of another song, or of another recording with its own
//! timing, are worse than none.

use azmusic_plugin_sdk::http;
use serde_json::Value;

use crate::lrc::{self, Line};
use crate::{Lyrics, Wanted};

/// What NetEase is told about who asks. Its interface is made for its own
/// pages, so it is asked the way they ask.
pub(crate) const HEADERS: [(&str, &str); 2] = [
    ("Referer", "https://music.163.com/"),
    (
        "User-Agent",
        "Mozilla/5.0 (X11; Linux x86_64; rv:128.0) Gecko/20100101 Firefox/128.0",
    ),
];

/// How far a song's length may be from the track's, in milliseconds, for
/// it to be taken for the same recording.
const SAME_LENGTH_MS: u64 = 3000;
/// How near in length a song has to be when its artist's name cannot be
/// read against the track's: two seconds covers a length that one side
/// gives in whole seconds.
const VERY_SAME_LENGTH_MS: u64 = 2000;
/// How many songs a search is asked for. The same song is often there
/// several times, from one album after another, each a little longer or
/// shorter.
const CANDIDATES: &str = "10";
/// What NetEase puts where the words would be when a song has none:
/// "music only, enjoy".
const NO_WORDS: &str = "纯音乐，请欣赏";

/// An answer that is not what NetEase answers with: an error page, a
/// refusal, something cut short.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Unreadable;

/// The address that answers with songs that might be the track. `None`
/// for a track without an artist or a length: with nothing to tell the
/// right song by, NetEase is not asked at all.
///
/// Only the title and the first artist are sent.
pub(crate) fn search_url(wanted: &Wanted) -> Option<String> {
    let artist = wanted.artist()?;
    wanted.duration_s?;
    let title = searched_title(&wanted.title);
    if title_key(&title).is_empty() {
        return None;
    }
    let words = format!("{title} {artist}");
    Some(format!(
        "https://music.163.com/api/search/get?{}",
        http::query(&[("s", &words), ("type", "1"), ("limit", CANDIDATES)])
    ))
}

/// The address that answers with a song's lyrics.
pub(crate) fn lyric_url(song: u64) -> String {
    format!("https://music.163.com/api/song/lyric?id={song}&lv=-1")
}

/// Reads the answer to [`search_url`] and gives the id of the song that is
/// the track, if one is: the same title, one of the same artists, and a
/// length within three seconds. Of several, the one nearest in length.
///
/// One song is taken without its artist's name being the same: where the
/// track's artists are all written in Latin letters and the song's in
/// none, which is what a service makes of "柊マグネタイト" when it shows
/// "Hiiragi Magnetite". Nothing here can read one as the other, so
/// something else has to say it is the same song: a title in letters
/// that are not Latin, or the same album; and the length within two
/// seconds. A song whose artist is the same in writing goes before it.
pub(crate) fn read_search(json: &str, wanted: &Wanted) -> Result<Option<u64>, Unreadable> {
    let reply = read(json)?;
    let Some(songs) = reply.pointer("/result/songs").and_then(Value::as_array) else {
        // A search that finds nothing has no list at all.
        return Ok(None);
    };
    let Some(wanted_ms) = wanted.duration_s.map(|seconds| seconds * 1000) else {
        return Ok(None);
    };
    let titles = title_keys(&wanted.title);
    let artists: Vec<String> = wanted.artists.iter().map(|name| artist_key(name)).collect();
    if titles.is_empty() {
        return Ok(None);
    }
    let in_latin = !wanted.artists.is_empty()
        && wanted
            .artists
            .iter()
            .all(|name| Script::of(name) == Script::Latin);
    let album = wanted
        .album
        .as_deref()
        .map(title_key)
        .filter(|album| !album.is_empty());

    // Whether the artist had to be taken on trust, how far off the length
    // is, and the song.
    let mut best: Option<(bool, u64, u64)> = None;
    for song in songs {
        let (Some(id), Some(name), Some(length_ms)) = (
            song.get("id").and_then(Value::as_u64),
            song.get("name").and_then(Value::as_str),
            song.get("duration").and_then(Value::as_u64),
        ) else {
            continue;
        };
        let off = length_ms.abs_diff(wanted_ms);
        let title = title_key(name);
        if off > SAME_LENGTH_MS || !titles.contains(&title) {
            continue;
        }
        let by: Vec<&str> = song
            .get("artists")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|artist| artist.get("name").and_then(Value::as_str))
            .collect();
        let by_one_of_them = by
            .iter()
            .map(|name| artist_key(name))
            .any(|found| !found.is_empty() && artists.contains(&found));
        let on_trust = !by_one_of_them
            && in_latin
            && off <= VERY_SAME_LENGTH_MS
            && !by.is_empty()
            && by.iter().all(|name| Script::of(name) == Script::Other)
            && (Script::of(&title) != Script::Latin
                || album.as_deref().is_some_and(|album| {
                    song.pointer("/album/name")
                        .and_then(Value::as_str)
                        .is_some_and(|theirs| title_key(theirs) == album)
                }));
        if !(by_one_of_them || on_trust) {
            continue;
        }
        if best.is_none_or(|(trusted, least, _)| (on_trust, off) < (trusted, least)) {
            best = Some((on_trust, off, id));
        }
    }
    Ok(best.map(|(_, _, id)| id))
}

/// Reads the answer to [`lyric_url`]. `Ok(None)` when NetEase has no
/// lyrics for the song.
///
/// Only the lyrics themselves are read. A translation and a romanisation
/// may come with them and are left where they are.
pub(crate) fn read_lyric(json: &str) -> Result<Option<Lyrics>, Unreadable> {
    let reply = read(json)?;
    let marked = |key: &str| reply.get(key).and_then(Value::as_bool) == Some(true);
    if marked("nolyric") || marked("pureMusic") {
        return Ok(Some(Lyrics::Instrumental));
    }
    let text = reply
        .pointer("/lrc/lyric")
        .and_then(Value::as_str)
        .unwrap_or_default();

    let timed = lrc::without_credits(lrc::parse(text));
    if let Some(lyrics) = worded(&timed) {
        return Ok(Some(match lyrics {
            Worded::Words => Lyrics::Synced(timed),
            Worded::NoWords => Lyrics::Instrumental,
        }));
    }
    // Some songs have their words with no times at all. A line that opens
    // with a bracket or a brace there is a tag or a credit, not words.
    let loose: Vec<Line> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with(['[', '{']))
        .map(|line| Line {
            at_ms: 0,
            text: line.to_owned(),
        })
        .collect();
    let mut plain: Vec<String> = lrc::without_credits(loose)
        .into_iter()
        .map(|line| line.text)
        .skip_while(String::is_empty)
        .collect();
    while plain.last().is_some_and(String::is_empty) {
        plain.pop();
    }
    Ok(match plain.as_slice() {
        [] => None,
        [only] if only == NO_WORDS => Some(Lyrics::Instrumental),
        _ => Some(Lyrics::Plain(plain)),
    })
}

/// What lines of lyrics hold.
enum Worded {
    Words,
    /// Nothing but NetEase's note that the song has no words.
    NoWords,
}

/// Whether `lines` hold words. `None` if every line is empty.
fn worded(lines: &[Line]) -> Option<Worded> {
    let mut words = lines.iter().filter(|line| !line.text.is_empty());
    let first = words.next()?;
    if first.text == NO_WORDS && words.next().is_none() {
        Some(Worded::NoWords)
    } else {
        Some(Worded::Words)
    }
}

/// Reads an answer as JSON that says it went well. NetEase answers a
/// request it will not serve with a `code` other than 200, in a reply
/// that is itself delivered as a success.
fn read(json: &str) -> Result<Value, Unreadable> {
    let reply: Value = serde_json::from_str(json).map_err(|_| Unreadable)?;
    if reply.get("code").and_then(Value::as_i64) == Some(200) {
        Ok(reply)
    } else {
        Err(Unreadable)
    }
}

/// A title as it is searched for: as it is written, without the notes
/// that only one catalogue adds to it.
fn searched_title(title: &str) -> String {
    let (base, extras) = parts(title);
    let mut searched = base.split_whitespace().collect::<Vec<_>>().join(" ");
    for extra in extras.iter().filter(|extra| !is_note(extra)) {
        searched.push_str(" (");
        searched.push_str(extra.trim());
        searched.push(')');
    }
    searched
}

/// What two spellings of one title have in common: its letters and
/// digits, in lower case, with full-width forms and accents folded away.
///
/// Something in brackets that only says how the recording was issued
/// ("Remastered 2011", "feat. Somebody", "Explicit") is left out. Anything
/// else in brackets is kept and so has to be in both titles: "Live",
/// "Acoustic", "Remix" and whatever else names another recording, whose
/// lyrics or whose timing would be different.
fn title_key(title: &str) -> String {
    let (base, extras) = parts(title);
    let kept: Vec<&str> = extras
        .iter()
        .filter(|extra| !is_note(extra))
        .map(String::as_str)
        .collect();
    key_of(&base, &kept)
}

/// The key of a title that has `base` outside its brackets and `kept`
/// inside them.
fn key_of(base: &str, kept: &[&str]) -> String {
    let mut key = letters(&folded(base));
    let mut kept: Vec<String> = kept
        .iter()
        .map(|extra| letters(&folded(extra)))
        .filter(|extra| !extra.is_empty())
        .collect();
    kept.sort();
    for extra in kept {
        key.push('(');
        key.push_str(&extra);
        key.push(')');
    }
    key
}

/// Every key the track's title may be found under: [`title_key`] first,
/// and, for a title that gives one name twice, each of the two alone.
/// "テトリス - Tetoris" and "アイドル (Idol)" are how a service writes a
/// song that is "テトリス" and "アイドル" everywhere else.
///
/// Two names are taken for one name given twice only when one is in Latin
/// letters and the other in none, and neither says which recording it is:
/// "夜に駆ける - Live" is not a song called "Live". Empty when the title
/// has no letters at all.
pub(crate) fn title_keys(title: &str) -> Vec<String> {
    let whole = title_key(title);
    if whole.is_empty() {
        return Vec::new();
    }
    let (base, extras) = parts(title);
    let kept: Vec<&str> = extras
        .iter()
        .filter(|extra| !is_note(extra))
        .map(String::as_str)
        .collect();
    let twice = |one: &str, other: &str| {
        matches!(
            (Script::of(one), Script::of(other)),
            (Script::Latin, Script::Other) | (Script::Other, Script::Latin)
        ) && !names_a_recording(one)
            && !names_a_recording(other)
    };
    let mut keys = vec![whole];
    let halves = base.split_once(" - ").or_else(|| base.split_once(" / "));
    if let Some((one, other)) = halves {
        if twice(one, other) {
            keys.push(key_of(one, &kept));
            keys.push(key_of(other, &kept));
        }
    } else if let [extra] = kept.as_slice()
        && twice(&base, extra)
    {
        keys.push(key_of(&base, &[]));
        keys.push(key_of(extra, &[]));
    }
    keys.retain(|key| !key.is_empty());
    keys.dedup();
    keys
}

/// Every name the song of this title may go by, whichever recording of it
/// the title is of: [`title_keys`], and the title without what stands in
/// brackets or says after a dash which recording it is. For a place whose
/// other recordings still give the words, though not their times.
pub(crate) fn song_names(title: &str) -> Vec<String> {
    let mut names = title_keys(title);
    let (base, _) = parts(title);
    names.push(key_of(&base, &[]));
    if let Some((song, recording)) = base.rsplit_once(" - ")
        && names_a_recording(recording)
    {
        names.push(key_of(song, &[]));
    }
    names.retain(|name| !name.is_empty());
    names
}

/// Whether `text` says which recording of a song this is, in the words
/// that do so after a title.
fn names_a_recording(text: &str) -> bool {
    const WORDS: [&str; 30] = [
        "live",
        "remix",
        "mix",
        "acoustic",
        "instrumental",
        "inst",
        "karaoke",
        "cover",
        "demo",
        "edit",
        "ver",
        "version",
        "piano",
        "orchestra",
        "orchestral",
        "unplugged",
        "reprise",
        "session",
        "take",
        "size",
        "short",
        "long",
        "sped",
        "slowed",
        "nightcore",
        "vocal",
        "tv",
        "movie",
        "extended",
        "radio",
    ];
    const WITHIN: [&str; 12] = [
        "ライブ",
        "カラオケ",
        "リミックス",
        "アコースティック",
        "インスト",
        "バージョン",
        "弾き語り",
        "现场",
        "現場",
        "伴奏",
        "翻唱",
        "版",
    ];
    let text = folded(text);
    text.split(|c: char| !c.is_alphanumeric())
        .any(|word| WORDS.contains(&word))
        || WITHIN.iter().any(|word| text.contains(word))
}

/// The letters a name is written in, as far as it matters for telling a
/// name given in two writings: Latin ones, others, both or none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Script {
    Latin,
    Other,
    Both,
    Neither,
}

impl Script {
    fn of(text: &str) -> Self {
        let text = folded(text);
        let latin = text.chars().any(|c| c.is_ascii_alphabetic());
        let other = text.chars().any(|c| c.is_alphabetic() && !c.is_ascii());
        match (latin, other) {
            (true, false) => Self::Latin,
            (false, true) => Self::Other,
            (true, true) => Self::Both,
            (false, false) => Self::Neither,
        }
    }
}

/// What two spellings of one artist's name have in common.
fn artist_key(name: &str) -> String {
    let name = folded(name);
    let name = name.trim();
    letters(name.strip_prefix("the ").unwrap_or(name))
}

/// Splits a title into what stands outside brackets and what stands in
/// each pair of them, in any script's brackets. A featured artist named
/// without brackets, and a note after a dash, count as bracketed.
fn parts(title: &str) -> (String, Vec<String>) {
    let mut base = String::new();
    let mut extras: Vec<String> = Vec::new();
    let mut depth = 0_usize;
    for c in title.chars() {
        match c {
            '(' | '[' | '{' | '（' | '［' | '｛' | '【' | '〔' | '「' | '『' | '《' | '〈' =>
            {
                if depth == 0 {
                    extras.push(String::new());
                    // So that the words on either side stay two words.
                    base.push(' ');
                }
                depth += 1;
            }
            ')' | ']' | '}' | '）' | '］' | '｝' | '】' | '〕' | '」' | '』' | '》' | '〉' =>
            {
                depth = depth.saturating_sub(1);
            }
            c if depth == 0 => base.push(c),
            c => {
                if let Some(extra) = extras.last_mut() {
                    extra.push(c);
                }
            }
        }
    }
    // Lower case made this way keeps every letter where it was.
    let lower = base.to_ascii_lowercase();
    let featuring = [" feat. ", " ft. ", " featuring "]
        .iter()
        .filter_map(|mark| lower.find(mark))
        .min();
    if let Some(at) = featuring {
        extras.push(base.split_off(at));
    }
    // "Song - Remastered 2011" is how some catalogues write the note.
    if let Some((before, after)) = base.rsplit_once(" - ")
        && is_note(after)
    {
        extras.push(after.to_owned());
        base = before.to_owned();
    }
    (base, extras)
}

/// Whether what stands in brackets after a title only says how the
/// recording was issued or who else is on it, and so is no part of which
/// song it is.
fn is_note(extra: &str) -> bool {
    const WHOLE: [&str; 19] = [
        "explicit",
        "clean",
        "audio",
        "official audio",
        "official video",
        "official music video",
        "music video",
        "lyric video",
        "lyrics",
        "album version",
        "single version",
        "original version",
        "original",
        "stereo",
        "mono",
        "bonus track",
        "deluxe",
        "deluxe edition",
        "deluxe version",
    ];
    // Each with what ends the word: "(Feather Remix)" is part of a title.
    const OPENING: [&str; 10] = [
        "feat.",
        "feat ",
        "ft.",
        "ft ",
        "featuring ",
        "with ",
        "prod.",
        "prod ",
        "produced ",
        "from ",
    ];
    let extra = folded(extra);
    let extra = extra.trim();
    WHOLE.contains(&extra)
        || OPENING.iter().any(|opening| extra.starts_with(opening))
        || extra.contains("remaster")
        // A year alone, as in "Song (2009)".
        || (extra.len() == 4 && extra.bytes().all(|b| b.is_ascii_digit()))
}

/// The letters and digits of `text`, with "&" read as "and".
fn letters(text: &str) -> String {
    text.replace('&', " and ")
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// `text` in lower case, with full-width forms made ordinary ones and the
/// accents taken off the Latin letters that commonly carry one.
fn folded(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            // The full-width forms sit in the order of the ASCII ones.
            '\u{ff01}'..='\u{ff5e}' => char::from_u32(u32::from(c) - 0xfee0).unwrap_or(c),
            '\u{3000}' => ' ',
            '’' | '‘' | '`' => '\'',
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' => 'a',
            'ç' | 'ć' | 'č' => 'c',
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ę' => 'e',
            'ì' | 'í' | 'î' | 'ï' | 'ī' => 'i',
            'ñ' | 'ń' => 'n',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' => 'o',
            'ù' | 'ú' | 'û' | 'ü' | 'ū' => 'u',
            'ý' | 'ÿ' => 'y',
            'š' | 'ś' => 's',
            'ž' | 'ź' | 'ż' => 'z',
            'ł' => 'l',
            c => c,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A search for a well-known song as NetEase answered it, cut down to
    /// what is read.
    const SEARCH: &str = include_str!("fixtures/netease_search.json");
    /// The lyrics of a song as NetEase answered, with made-up lines in
    /// place of the song's and made-up names in the credits.
    const LYRIC: &str = include_str!("fixtures/netease_lyric.json");
    /// The answer for a song without words.
    const INSTRUMENTAL: &str = include_str!("fixtures/netease_instrumental.json");

    fn wanted(title: &str, artist: &str, duration_s: u64) -> Wanted {
        Wanted {
            title: title.to_owned(),
            artists: vec![artist.to_owned()],
            album: None,
            duration_s: Some(duration_s),
        }
    }

    #[test]
    fn builds_the_addresses() {
        assert_eq!(
            search_url(&wanted("Rock & Roll (Remastered 2011)", "AC/DC", 255)).as_deref(),
            Some(
                "https://music.163.com/api/search/get?s=Rock%20%26%20Roll%20AC%2FDC&type=1&limit=10"
            )
        );
        // What names another recording is searched for too.
        assert_eq!(
            search_url(&wanted("Song (Live) [feat. Somebody]", "Them", 200)).as_deref(),
            Some("https://music.163.com/api/search/get?s=Song%20%28Live%29%20Them&type=1&limit=10")
        );
        assert_eq!(
            lyric_url(1868553),
            "https://music.163.com/api/song/lyric?id=1868553&lv=-1"
        );
    }

    #[test]
    fn asks_nothing_without_an_artist_a_length_or_a_title_to_go_by() {
        let full = wanted("A song", "Somebody", 200);
        assert!(search_url(&full).is_some());
        let nameless = Wanted {
            artists: Vec::new(),
            ..full.clone()
        };
        assert_eq!(search_url(&nameless), None);
        let endless = Wanted {
            duration_s: None,
            ..full.clone()
        };
        assert_eq!(search_url(&endless), None);
        assert_eq!(search_url(&wanted("(Explicit)", "Somebody", 200)), None);
        assert_eq!(search_url(&wanted("÷", "Somebody", 200)), None);
    }

    #[test]
    fn picks_the_recording_of_the_same_length() {
        // The recorded search holds the song three times, from 354 to 357
        // seconds long, and two live recordings of it.
        let found = |seconds| read_search(SEARCH, &wanted("Bohemian Rhapsody", "Queen", seconds));
        assert_eq!(found(355), Ok(Some(1868553)));
        assert_eq!(found(354), Ok(Some(471969753)));
        assert_eq!(found(358), Ok(Some(26693228)));
        // Six minutes is in reach of none of them, and neither is a radio
        // edit's length.
        assert_eq!(found(361), Ok(None));
        assert_eq!(found(240), Ok(None));
    }

    #[test]
    fn a_title_is_the_same_through_its_spellings_and_its_notes() {
        for title in [
            "bohemian rhapsody",
            "Bohemian Rhapsody (Remastered 2011)",
            "Bohemian Rhapsody - 2011 Remaster",
            "Bohemian Rhapsody [Official Video]",
            "Ｂｏｈｅｍｉａｎ　Ｒｈａｐｓｏｄｙ（Ｒｅｍａｓｔｅｒｅｄ）",
            "Bohemian  Rhapsody feat. Somebody",
            "Bohémian Rhapsody",
        ] {
            assert_eq!(
                read_search(SEARCH, &wanted(title, "Queen", 355)),
                Ok(Some(1868553)),
                "{title}"
            );
        }
    }

    #[test]
    fn another_song_or_another_recording_is_not_taken() {
        let none = |title: &str, artist: &str, seconds| {
            assert_eq!(
                read_search(SEARCH, &wanted(title, artist, seconds)),
                Ok(None),
                "{title} by {artist}, {seconds} s"
            );
        };
        // Another title, another artist.
        none("Bohemian Rhapsody II", "Queen", 355);
        none("Bohemian", "Queen", 355);
        none("Bohemian Rhapsody", "Queens", 355);
        none("Bohemian Rhapsody", "Panic! At The Disco", 355);
        // A live recording is asked for by name and has its own length.
        none("Bohemian Rhapsody (Live)", "Queen", 355);
        none("Bohemian Rhapsody (Acoustic)", "Queen", 355);
        // The studio one does not stand in for it either.
        assert_eq!(
            read_search(SEARCH, &wanted("Bohemian Rhapsody (Live)", "Queen", 329)),
            Ok(Some(18317325))
        );
        none("Bohemian Rhapsody", "Queen", 329);
        // Without a length there is nothing to tell the recordings by.
        let endless = Wanted {
            duration_s: None,
            ..wanted("Bohemian Rhapsody", "Queen", 0)
        };
        assert_eq!(read_search(SEARCH, &endless), Ok(None));
    }

    #[test]
    fn any_of_the_artists_will_do_and_the_spelling_of_a_name_is_forgiven() {
        let mut both = wanted("Bohemian Rhapsody", "Somebody Else", 355);
        assert_eq!(read_search(SEARCH, &both), Ok(None));
        both.artists.push("QUEEN".to_owned());
        assert_eq!(read_search(SEARCH, &both), Ok(Some(1868553)));

        assert_eq!(artist_key("The Beatles"), artist_key("beatles"));
        assert_eq!(artist_key("Beyoncé"), artist_key("BEYONCE"));
        assert_eq!(artist_key("AC/DC"), artist_key("ＡＣ／ＤＣ"));
        assert_eq!(
            artist_key("Simon & Garfunkel"),
            artist_key("Simon and Garfunkel")
        );
        assert_ne!(artist_key("Queen"), artist_key("Queens"));
        // Names in another script are compared as they are.
        assert_eq!(artist_key("周杰倫"), "周杰倫");
        assert_ne!(artist_key("周杰倫"), artist_key("Jay Chou"));
    }

    /// A search's answer with these songs: id, name, length, artists,
    /// album.
    fn songs(listed: &[(u64, &str, u64, &[&str], &str)]) -> String {
        let songs: Vec<Value> = listed
            .iter()
            .map(|(id, name, length_ms, artists, album)| {
                let artists: Vec<Value> = artists
                    .iter()
                    .map(|name| serde_json::json!({ "name": name }))
                    .collect();
                serde_json::json!({
                    "id": id, "name": name, "duration": length_ms,
                    "artists": artists, "album": { "name": album },
                })
            })
            .collect();
        serde_json::json!({ "code": 200, "result": { "songs": songs } }).to_string()
    }

    #[test]
    fn a_name_the_service_gives_twice_is_found_under_either() {
        assert_eq!(
            title_keys("テトリス - Tetoris"),
            ["テトリスtetoris", "テトリス", "tetoris"]
        );
        assert_eq!(
            title_keys("アイドル (Idol)"),
            ["アイドル(idol)", "アイドル", "idol"]
        );
        assert_eq!(title_keys("Idol / アイドル").len(), 3);
        // A note beside it changes nothing, and what names a recording
        // stays with both.
        assert_eq!(
            title_keys("テトリス - Tetoris (Remastered) [Remix]"),
            [
                "テトリスtetoris(remix)",
                "テトリス(remix)",
                "tetoris(remix)"
            ]
        );
        // Two names in one writing are one title, not a name given twice.
        assert_eq!(title_keys("Song - Another"), ["songanother"]);
        assert_eq!(title_keys("Song (Another)"), ["song(another)"]);
        assert_eq!(title_keys("夜に駆ける (群青)"), ["夜に駆ける(群青)"]);
        // What says which recording it is is no second name.
        assert_eq!(title_keys("夜に駆ける - Live"), ["夜に駆けるlive"]);
        assert_eq!(title_keys("夜に駆ける (Piano Ver.)").len(), 1);
        assert_eq!(title_keys("夜に駆ける (TV Size)").len(), 1);
        assert_eq!(title_keys("Song (ライブ)").len(), 1);
        assert_eq!(title_keys("Song (现场版)").len(), 1);
        // Three names are not sorted out.
        assert_eq!(title_keys("アイドル (Idol) (Another)").len(), 1);
        assert_eq!(title_keys("  "), Vec::<String>::new());
    }

    #[test]
    fn a_name_in_other_letters_is_taken_with_the_title_and_the_length() {
        // What the service calls "テトリス - Tetoris" by "Hiiragi
        // Magnetite", 142 seconds, as NetEase lists it and its covers.
        let found = songs(&[
            (2, "Tetoris", 142_811, &["Emetry"], "Tetoris"),
            (
                3,
                "Tetoris (Russian ver.)",
                143_000,
                &["Sati Akura"],
                "Tetoris",
            ),
            (
                1,
                "テトリス",
                142_588,
                &["柊マグネタイト", "重音テト"],
                "テトリス",
            ),
            (4, "テトリス", 150_000, &["別の人"], "カバー"),
        ]);
        let mut track = wanted("テトリス - Tetoris", "Hiiragi Magnetite", 142);
        assert_eq!(read_search(&found, &track), Ok(Some(1)));
        // Not at a length that is merely near: three seconds is for a
        // song whose artist is the same in writing.
        track.duration_s = Some(145);
        assert_eq!(read_search(&found, &track), Ok(None));
        // The name in Latin letters alone says too little: "Tetoris" by
        // somebody whose name cannot be read either.
        let latin_only = songs(&[(5, "Tetoris", 142_000, &["別の人"], "何か")]);
        let track = wanted("テトリス - Tetoris", "Hiiragi Magnetite", 142);
        assert_eq!(read_search(&latin_only, &track), Ok(None));
    }

    #[test]
    fn a_title_in_latin_letters_needs_the_album_too() {
        // "Lemon" by "Kenshi Yonezu" is "Lemon" by "米津玄師" there, and
        // so is a song of that name by anybody.
        let found = songs(&[
            (1, "Lemon", 256_000, &["米津玄師"], "Lemon"),
            (2, "Lemon", 255_883, &["米津玄師"], "STRAY SHEEP"),
            (3, "Lemon", 255_500, &["誰か"], "別のアルバム"),
        ]);
        let mut track = wanted("Lemon", "Kenshi Yonezu", 256);
        assert_eq!(read_search(&found, &track), Ok(None), "no album to go by");
        track.album = Some("STRAY SHEEP".to_owned());
        assert_eq!(read_search(&found, &track), Ok(Some(2)));
        track.album = Some("Lemon (Deluxe Edition)".to_owned());
        assert_eq!(read_search(&found, &track), Ok(Some(1)));
        track.album = Some("Something Else".to_owned());
        assert_eq!(read_search(&found, &track), Ok(None));
    }

    #[test]
    fn an_artist_that_can_be_read_is_never_taken_on_trust() {
        // The same name in writing goes first, however near the other is.
        let found = songs(&[
            (1, "テトリス", 142_000, &["別の人"], "何か"),
            (2, "テトリス", 144_500, &["Hiiragi Magnetite"], "何か"),
        ]);
        let track = wanted("テトリス", "Hiiragi Magnetite", 142);
        assert_eq!(read_search(&found, &track), Ok(Some(2)));
        // A name in Latin letters that is another name is another artist,
        // alone or beside one that cannot be read.
        let others = songs(&[
            (3, "テトリス", 142_000, &["Somebody Else"], "何か"),
            (
                4,
                "テトリス",
                142_000,
                &["Somebody Else", "重音テト"],
                "何か",
            ),
            (5, "テトリス", 142_000, &[], "何か"),
        ]);
        assert_eq!(read_search(&others, &track), Ok(None));
        // And a track whose artist is not in Latin letters is not one
        // whose name was written over: it has to be the same.
        let native = wanted("テトリス", "柊マグネタイト", 142);
        let covers = songs(&[(6, "テトリス", 142_000, &["Emetry"], "何か")]);
        assert_eq!(read_search(&covers, &native), Ok(None));
        let mixed = Wanted {
            artists: vec!["Hiiragi Magnetite".to_owned(), "重音テト".to_owned()],
            ..wanted("テトリス", "", 142)
        };
        assert_eq!(read_search(&others, &mixed), Ok(Some(4)));
        let found = songs(&[(7, "テトリス", 142_000, &["別の人"], "何か")]);
        assert_eq!(read_search(&found, &mixed), Ok(None));
    }

    #[test]
    fn brackets_that_name_a_recording_are_part_of_the_title() {
        assert_eq!(title_key("Song (Live)"), "song(live)");
        assert_eq!(title_key("Song 【Live】"), "song(live)");
        assert_eq!(title_key("Song (Live) (Remastered)"), "song(live)");
        assert_eq!(
            title_key("Song (Remix) [Live]"),
            title_key("Song (Live) (Remix)")
        );
        assert_eq!(title_key("Song (2009)"), "song");
        assert_eq!(title_key("Song (From \"A Film\")"), "song");
        assert_eq!(title_key("Song - Live"), "songlive");
        assert_ne!(title_key("Song - Live"), title_key("Song"));
        assert_eq!(title_key("Rock & Roll"), title_key("Rock and Roll"));
        // A bracket left open still ends somewhere.
        assert_eq!(title_key("Song (Live"), "song(live)");
        assert_eq!(title_key("夜に駆ける"), "夜に駆ける");
    }

    #[test]
    fn a_search_that_finds_nothing_or_is_refused() {
        let nothing = r#"{"result":{"songCount":0},"code":200}"#;
        let want = wanted("A song", "Somebody", 200);
        assert_eq!(read_search(nothing, &want), Ok(None));
        // Rows that cannot be read are passed over.
        let odd = r#"{"result":{"songs":[{"name":"A song"},7,{"id":5,"name":"A song",
            "duration":200500,"artists":[{"name":"Somebody"}]}]},"code":200}"#;
        assert_eq!(read_search(odd, &want), Ok(Some(5)));
        assert_eq!(
            read_search(r#"{"code":-460,"message":"Cheating"}"#, &want),
            Err(Unreadable)
        );
        assert_eq!(read_search("<html>busy</html>", &want), Err(Unreadable));
    }

    #[test]
    fn reads_recorded_lyrics_without_their_credits() {
        let Ok(Some(Lyrics::Synced(lines))) = read_lyric(LYRIC) else {
            panic!("no synced lyrics");
        };
        // Four credits and a gap before the words, a gap and seven
        // credits after them.
        assert_eq!(lines.len(), 13);
        assert_eq!(
            (lines[0].at_ms, lines[0].text.as_str()),
            (136, "Is this the kettle?")
        );
        // A colon inside the words did not make a credit of the line.
        assert_eq!(lines[7].text, "Because it's one lump: two lumps");
        assert_eq!(lines[11].text, "");
        let last = lines.last().expect("there are lines");
        assert_eq!(
            (last.at_ms, last.text.as_str()),
            (347_384, "Any way the spoon stirs")
        );
        // The translation that came with them is not mixed in.
        assert!(lines.iter().all(|line| line.text.is_ascii()));
    }

    #[test]
    fn a_song_without_words_is_known_as_one() {
        assert_eq!(read_lyric(INSTRUMENTAL), Ok(Some(Lyrics::Instrumental)));
        assert_eq!(
            read_lyric(r#"{"nolyric":true,"sgc":false,"code":200}"#),
            Ok(Some(Lyrics::Instrumental))
        );
        // The note alone says so too, with or without a time.
        let note = r#"{"lrc":{"lyric":"[00:00.00] 作曲 : Somebody\n[00:05.00]纯音乐，请欣赏\n"},"code":200}"#;
        assert_eq!(read_lyric(note), Ok(Some(Lyrics::Instrumental)));
        let loose = r#"{"lrc":{"lyric":"纯音乐，请欣赏\n"},"code":200}"#;
        assert_eq!(read_lyric(loose), Ok(Some(Lyrics::Instrumental)));
    }

    #[test]
    fn words_without_times_are_plain_and_nothing_is_nothing() {
        let loose = r#"{"lrc":{"lyric":"作词 : Somebody\n{\"t\":0,\"c\":[{\"tx\":\"作曲: \"}]}\n[ti:A song]\n\none\n\ntwo\n\n"},"code":200}"#;
        assert_eq!(
            read_lyric(loose),
            Ok(Some(Lyrics::Plain(vec![
                "one".to_owned(),
                String::new(),
                "two".to_owned()
            ])))
        );
        for empty in [
            r#"{"uncollected":true,"sgc":true,"code":200}"#,
            r#"{"lrc":{"version":1,"lyric":""},"code":200}"#,
            r#"{"lrc":{"lyric":"[00:00.00] 作词 : Somebody\n[00:01.00]\n"},"code":200}"#,
        ] {
            assert_eq!(read_lyric(empty), Ok(None), "{empty}");
        }
        assert_eq!(read_lyric(r#"{"code":-460}"#), Err(Unreadable));
        assert_eq!(read_lyric("not json"), Err(Unreadable));
    }
}
