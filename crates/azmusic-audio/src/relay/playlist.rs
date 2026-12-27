// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Playlists: the text HLS names its parts in.
//!
//! Whoever plays one asks for each address in it, so an address left as it
//! stands would be asked for past the relay. Every one is replaced.

/// The first word of a playlist.
const BEGINS: &[u8] = b"#EXTM3U";

/// The byte order mark, which some programs begin a text with.
const MARK: &[u8] = "\u{feff}".as_bytes();

/// How much is read of a file that has only blanks so far.
const MOST_BLANKS: usize = 1024;

/// Whether a file that begins like this is a playlist, or `None` where more
/// of it has to be seen. mpv takes one for a playlist behind a byte order
/// mark too, and behind empty lines if its address ends in `.m3u`.
///
/// A song is known for one by its first byte or two: it is neither held
/// back nor read any further for this.
pub(super) fn is_one(begun: &[u8]) -> Option<bool> {
    let text = begun.strip_prefix(MARK).unwrap_or(begun).trim_ascii_start();
    if text.starts_with(BEGINS) {
        return Some(true);
    }
    let may_be = BEGINS.starts_with(text) || MARK.starts_with(begun);
    (!may_be || begun.len() > MOST_BLANKS).then_some(false)
}

/// In place of an address that is not to be asked: a name nothing goes by.
const REFUSED: &str = "refused";

/// Whether the type a server gives a file is that of a playlist.
pub(super) fn is_its_type(content_type: &str) -> bool {
    content_type.to_ascii_lowercase().contains("mpegurl")
}

/// Whether this is a playlist of HLS, and not only a list of songs.
pub(super) fn is_hls(list: &str) -> bool {
    list.contains("#EXT-X-")
}

/// The playlist with each address in it put through `stand_in`. One for
/// which that has no answer is replaced by a name nothing goes by.
pub(super) fn rewritten(list: &str, mut stand_in: impl FnMut(&str) -> Option<String>) -> String {
    let mut stand_in = |address: &str| stand_in(address).unwrap_or_else(|| REFUSED.to_owned());
    let mut out = String::with_capacity(list.len() * 2);
    // Some programs begin a text with this mark.
    let list = list.trim_start_matches('\u{feff}');
    // FFmpeg takes any of these for the end of a line.
    for line in list.split(['\n', '\r', '\0']).map(str::trim) {
        if line.is_empty() {
            continue;
        }
        if !line.starts_with('#') {
            out.push_str(&stand_in(line));
        } else if line.starts_with("#EXT") {
            // Keys, beginnings and other languages are named in a tag.
            let mut rest = line;
            while let Some((before, from)) = rest.split_once("URI=") {
                let (address, after) = match from.strip_prefix('"') {
                    Some(quoted) => quoted.split_once('"').unwrap_or((quoted, "")),
                    // The quotes may be missing, and are put in.
                    None => {
                        let ends = |c: char| c == ',' || c.is_ascii_whitespace();
                        from.split_at(from.find(ends).unwrap_or(from.len()))
                    }
                };
                out.push_str(before);
                out.push_str("URI=\"");
                out.push_str(&stand_in(address));
                out.push('"');
                rest = after;
            }
            out.push_str(rest);
        }
        // Any other line with a `#` is a remark, which nobody plays.
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_address_is_replaced() {
        let list = "#EXTM3U\r\n\
                    #EXT-X-MAP:URI=\"init.mp4\",BYTERANGE=\"9@0\"\r\n\
                    #EXT-X-KEY:METHOD=AES-128,URI=\"https://a.example/key?a=b\",IV=0x1\r\n\
                    #EXT-X-DATERANGE:X-ASSET-URI=\"a\",OTHER-URI=\"b\"\r\n\
                    #EXTINF:3.0,a title\r\n\
                    \x20 part0.ts?k=1 \r\n\
                    \r\n\
                    # a remark with URI=\"c\"\r\n\
                    file:///etc/passwd\r\n\
                    #EXT-X-ENDLIST";
        let mut asked = Vec::new();
        let made = rewritten(list, |address| {
            asked.push(address.to_owned());
            (!address.starts_with("file")).then(|| format!("<{}>", asked.len()))
        });
        assert_eq!(
            asked,
            [
                "init.mp4",
                "https://a.example/key?a=b",
                "a",
                "b",
                "part0.ts?k=1",
                "file:///etc/passwd"
            ]
        );
        assert_eq!(
            made,
            "#EXTM3U\n\
             #EXT-X-MAP:URI=\"<1>\",BYTERANGE=\"9@0\"\n\
             #EXT-X-KEY:METHOD=AES-128,URI=\"<2>\",IV=0x1\n\
             #EXT-X-DATERANGE:X-ASSET-URI=\"<3>\",OTHER-URI=\"<4>\"\n\
             #EXTINF:3.0,a title\n\
             <5>\n\
             \n\
             refused\n\
             #EXT-X-ENDLIST\n"
        );
    }

    #[test]
    fn a_playlist_is_told_from_a_song_by_as_little_as_it_takes() {
        // However few bytes come at a time.
        for list in ["#EXTM3U", "\u{feff}#EXTM3U", "\u{feff}\r\n \n#EXTM3U"] {
            let list = list.as_bytes();
            for seen in 0..list.len() {
                assert_eq!(is_one(&list[..seen]), None, "{seen} of {list:?}");
            }
            assert_eq!(is_one(list), Some(true), "{list:?}");
        }
        let songs: [&[u8]; 8] = [b"R", b"I", b"f", b"O", b"\0", b"\x1a", b"\xff", b"\xef\xbc"];
        for song in songs {
            assert_eq!(is_one(song), Some(false), "{song:?}");
        }
        assert_eq!(is_one(&[b'\n'; MOST_BLANKS + 1]), Some(false));
    }

    /// Some programs begin a text with a mark, which is no part of it. Taken
    /// for one, it made the first line the address of a song.
    #[test]
    fn a_byte_order_mark_is_no_song() {
        let made = rewritten("\u{feff}#EXTM3U\na.mp3\n", |_| Some("<a>".to_owned()));
        assert_eq!(made, "#EXTM3U\n<a>\n");
    }

    /// FFmpeg takes an address with no quotes about it, up to a comma or a
    /// space, and ends a line at a lone return or a zero byte as well.
    #[test]
    fn an_address_written_carelessly_is_replaced_too() {
        for (list, made) in [
            (
                "#EXT-X-KEY:METHOD=AES-128,URI=http://a.example/k,IV=0x1",
                "#EXT-X-KEY:METHOD=AES-128,URI=\"1\",IV=0x1\n",
            ),
            (
                "#EXT-X-KEY:URI=http://a.example/k IV=0x1",
                "#EXT-X-KEY:URI=\"1\" IV=0x1\n",
            ),
            (
                "#EXT-X-MAP:URI=http://a.example/k",
                "#EXT-X-MAP:URI=\"1\"\n",
            ),
            ("#EXTINF:3,\rhttp://a.example/1.ts", "#EXTINF:3,\n1\n"),
            ("#EXTINF:3,\0http://a.example/1.ts", "#EXTINF:3,\n1\n"),
        ] {
            let stand_in = |address: &str| {
                assert!(["http://a.example/k", "http://a.example/1.ts"].contains(&address));
                Some("1".into())
            };
            assert_eq!(rewritten(list, stand_in), made, "{list:?}");
        }
    }

    #[test]
    fn a_tag_cut_short_gives_nothing_away() {
        let made = rewritten("#EXT-X-KEY:URI=\"https://a.example/k", |_| None);
        assert_eq!(made, "#EXT-X-KEY:URI=\"refused\"\n");
    }

    #[test]
    fn hls_is_told_from_a_list_of_songs() {
        assert!(is_hls("#EXTM3U\n#EXT-X-VERSION:3\n"));
        assert!(!is_hls("#EXTM3U\n#EXTINF:1,a\na.mp3\n"));
        assert!(is_its_type("application/vnd.apple.mpegURL; charset=utf-8"));
        assert!(is_its_type("audio/x-mpegurl"));
        assert!(!is_its_type("audio/mpeg"));
    }
}
