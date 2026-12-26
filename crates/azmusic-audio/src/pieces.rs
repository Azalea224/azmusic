// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What mpv is told to open for a stream.
//!
//! A stream at one address is opened at that address. One in pieces is
//! written as an EDL, mpv's format for playing many files as one, with the
//! header mpv's own yt-dlp hook uses for DASH:
//!
//! ```text
//! edl://!mp4_dash,init=%<n>%<address>;%<n>%<address>,length=<seconds>;...
//! ```
//!
//! mpv puts the beginning before every part, opens a part when it gets to
//! it, and takes the lengths for the song's length and for seeking.
//! `%<n>%` says that the next `n` bytes are a value as it stands, so no
//! character of an address can end it or add anything to the list.
//!
//! What the server is asked for is then up to what mpv fetches with, as it
//! is for a stream at one address. A valid address arrives as it stands. A
//! `%` that begins no escape arrives as `%25` where that is FFmpeg (mpv
//! 0.37), and unchanged where it is libcurl (mpv 0.42).

use std::borrow::Cow;
use std::fmt::Write;

use azmusic_provider::{StreamDescriptor, StreamPieces};

use crate::AudioError;

/// The most parts a stream may have. A service's parts last a few seconds
/// each, so this is hours of music.
const MOST_PARTS: usize = 4096;

/// What to hand mpv's `loadfile`. Never log it: it is all addresses.
pub(crate) fn address_of(stream: &StreamDescriptor) -> Result<Cow<'_, str>, AudioError> {
    match &stream.pieces {
        None => Ok(Cow::Borrowed(&stream.url)),
        Some(pieces) => edl(pieces).map(Cow::Owned),
    }
}

fn edl(pieces: &StreamPieces) -> Result<String, AudioError> {
    let refused = |why: String| Err(AudioError::Stream(why));
    if pieces.parts.is_empty() {
        return refused("the stream has no parts".into());
    }
    if pieces.parts.len() > MOST_PARTS {
        return refused(format!(
            "the stream is in {} parts, and {MOST_PARTS} is the most there may be",
            pieces.parts.len()
        ));
    }
    let addresses =
        || std::iter::once(pieces.init.as_str()).chain(pieces.parts.iter().map(|p| p.url.as_str()));
    if !addresses().all(is_allowed) {
        return refused("a part of the stream is at an address that is not https".into());
    }

    // Room for the addresses and what is written around each.
    let room = addresses().map(|address| address.len() + 40).sum();
    let mut edl = String::with_capacity(room);
    edl.push_str("edl://!mp4_dash,init=");
    push_value(&mut edl, &pieces.init);
    for part in &pieces.parts {
        edl.push(';');
        push_value(&mut edl, &part.url);
        // Writing to a string cannot fail.
        let _ = write!(
            edl,
            ",length={}.{:09}",
            part.duration.as_secs(),
            part.duration.subsec_nanos()
        );
    }
    Ok(edl)
}

/// Writes a value with its length in bytes before it.
fn push_value(edl: &mut String, value: &str) {
    let _ = write!(edl, "%{}%{value}", value.len());
}

/// Whether mpv may be sent to this address: `https`, or plain `http` to
/// this computer. mpv would as readily open a file or run another of its
/// protocols.
fn is_allowed(address: &str) -> bool {
    if address
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return false;
    }
    let authority = |rest: &str| {
        rest.split(['/', '?', '#'])
            .next()
            .unwrap_or_default()
            .to_owned()
    };
    if let Some(rest) = address.strip_prefix("https://") {
        return !authority(rest).is_empty();
    }
    let Some(rest) = address.strip_prefix("http://") else {
        return false;
    };
    let authority = authority(rest);
    ["127.0.0.1", "localhost", "[::1]"].iter().any(|host| {
        authority.strip_prefix(host).is_some_and(|port| {
            port.is_empty()
                || port.strip_prefix(':').is_some_and(|digits| {
                    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
                })
        })
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use azmusic_provider::StreamPiece;

    use super::*;

    fn stream(init: &str, parts: &[&str]) -> StreamDescriptor {
        let mut stream = StreamDescriptor::from_url(init);
        stream.pieces = Some(StreamPieces {
            init: init.into(),
            parts: parts
                .iter()
                .map(|url| StreamPiece {
                    url: (*url).into(),
                    duration: Duration::from_millis(3_990),
                })
                .collect(),
        });
        stream
    }

    #[test]
    fn a_stream_at_one_address_is_opened_there() {
        let whole = StreamDescriptor::from_url("/music/a,b;c%.flac");
        assert_eq!(address_of(&whole).unwrap(), "/music/a,b;c%.flac");
    }

    #[test]
    fn awkward_addresses_are_written_as_they_stand() {
        // The last has a letter of two bytes: lengths are in bytes.
        let awkward = stream(
            "https://a.example/i,n;t=%2C?x=1&y=%5%",
            &[
                "https://a.example/1.m4s?t=a,length=9;!no_clip&s=%41",
                "https://a.example/é",
            ],
        );
        assert_eq!(
            address_of(&awkward).unwrap(),
            "edl://!mp4_dash,init=%37%https://a.example/i,n;t=%2C?x=1&y=%5%\
             ;%51%https://a.example/1.m4s?t=a,length=9;!no_clip&s=%41,length=3.990000000\
             ;%20%https://a.example/é,length=3.990000000"
        );
    }

    #[test]
    fn only_https_and_this_computer_are_asked() {
        for good in [
            "https://a.example/1",
            "http://127.0.0.1:80/1",
            "http://localhost/1",
            "http://[::1]:8080/1?a",
        ] {
            assert!(address_of(&stream(good, &[good])).is_ok(), "{good}");
        }
        let fine = "https://a.example/1";
        for bad in [
            "",
            "https://",
            "/etc/passwd",
            "file:///etc/passwd",
            "edl://x",
            "http://a.example/1",
            "http://127.0.0.1.a.example/1",
            "http://localhost@a.example/1",
            "http://localhost:80@a.example/1",
            "http://127.0.0.1\\@a.example/1",
            "https://a.example/1\r\nX: y",
            "https://a.example/\0",
        ] {
            for refused in [stream(bad, &[fine]), stream(fine, &[fine, bad])] {
                let Err(AudioError::Stream(words)) = address_of(&refused) else {
                    panic!("{bad:?} was let through");
                };
                assert!(!words.contains("example"), "{words}");
            }
        }
    }

    #[test]
    fn a_stream_has_some_parts_and_not_too_many() {
        let fine = "https://a.example/1";
        assert!(address_of(&stream(fine, &[])).is_err());
        assert!(address_of(&stream(fine, &[fine; MOST_PARTS])).is_ok());
        assert!(address_of(&stream(fine, &[fine; MOST_PARTS + 1])).is_err());
    }
}
