// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Playlists: the text HLS names its parts in.
//!
//! Whoever plays one asks for each address in it, so an address left as it
//! stands would be asked for past the relay. Every one is replaced.

/// How a playlist begins.
pub(super) const BEGINS: &[u8] = b"#EXTM3U";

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
    for line in list.lines().map(str::trim) {
        if line.is_empty() {
            continue;
        }
        if !line.starts_with('#') {
            out.push_str(&stand_in(line));
        } else if line.starts_with("#EXT") {
            // Keys, beginnings and other languages are named in a tag.
            let mut rest = line;
            while let Some((before, from)) = rest.split_once("URI=\"") {
                let (address, after) = from.split_once('"').unwrap_or((from, ""));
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
