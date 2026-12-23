// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Telling the service that a track was played, as its web player does.
//!
//! The web player asks about a track (`player`), and the reply names an
//! address to request once the track plays; that request is what puts the
//! track in the account's history and lets the service's suggestions
//! follow. Here the reply is read for that address, the address is
//! checked, and the request for it is made up.
//!
//! The address comes from the service and is then requested with the
//! sign-in, so it is only taken when it is one of a few known ones. It
//! says whose play of what it reports, so it is never logged and never
//! put in an error.
//!
//! None of this has met the service: it was written from what the web app
//! is known to send, with no account to try it with.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use azmusic_provider::{ProviderError, Result};
use serde_json::Value;

use crate::request::Ping;

/// The hosts a play may be reported to, with the sign-in.
///
/// The reply to `player` names `s.youtube.com`; the other two are the
/// web app's own hosts. All are hosts a browser would send the same
/// cookies to. No `google.com` host is here on purpose: the cookies are
/// YouTube's, and nothing is known to report a play there.
const HOSTS: [&str; 3] = ["s.youtube.com", "music.youtube.com", "www.youtube.com"];

/// The one path a play is reported at.
const PATH: &str = "/api/stats/playback";

/// Where in the reply to `player` the address is.
const ADDRESS: &str = "/playbackTracking/videostatsPlaybackUrl/baseUrl";

/// The characters a playback nonce is made of.
const NONCE_ALPHABET: &[u8; 64] =
    b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_";

/// How many of them make one.
const NONCE_LENGTH: usize = 16;

/// An address the service gave for reporting one play, checked to be one
/// the sign-in may be sent to.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct TrackingAddress(url::Url);

impl std::fmt::Debug for TrackingAddress {
    /// Never prints the address.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TrackingAddress(<not shown>)")
    }
}

impl TrackingAddress {
    /// Takes an address only if it is `https`, on one of [`HOSTS`] at its
    /// usual port, with nobody's name in it, and at [`PATH`].
    fn checked(raw: &str) -> Option<Self> {
        let url = url::Url::parse(raw).ok()?;
        let known = url.scheme() == "https"
            && url.host_str().is_some_and(|host| HOSTS.contains(&host))
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none()
            && url.path() == PATH;
        known.then_some(Self(url))
    }

    /// The request that reports the play: the address with what the web
    /// player adds to it. `nonce` names this one play ([`playback_nonce`]).
    pub(crate) fn ping(mut self, nonce: &str) -> Ping {
        self.0
            .query_pairs_mut()
            .append_pair("ver", "2")
            .append_pair("c", "WEB_REMIX")
            .append_pair("cpn", nonce);
        Ping::new(self.0.into())
    }
}

/// Reads the reply to `player` for the address a play is reported to.
///
/// The errors say what was wrong in words and never repeat the address.
pub(crate) fn tracking_address(reply: &str) -> Result<TrackingAddress> {
    let reply: Value = serde_json::from_str(reply)
        .map_err(|_| ProviderError::Incompatible("the reply about a track was not JSON".into()))?;
    let raw = reply
        .pointer(ADDRESS)
        .and_then(Value::as_str)
        .ok_or_else(|| {
            ProviderError::Incompatible(
                "the reply about a track did not say where a play is reported".into(),
            )
        })?;
    TrackingAddress::checked(raw).ok_or_else(|| {
        ProviderError::Incompatible(
            "the address given for reporting a play is not one azmusic sends a sign-in to".into(),
        )
    })
}

/// Sixteen characters that name one play, as the web player makes them up.
///
/// They are not a secret, only different each time. They come from the
/// standard library's `RandomState`, whose keys start from the system's
/// random source: the same source every `HashMap` in the program is keyed
/// from, and no crate of its own.
pub(crate) fn playback_nonce() -> String {
    use std::hash::{BuildHasher, RandomState};
    let mut nonce = String::with_capacity(NONCE_LENGTH);
    let mut bits = 0_u64;
    for at in 0..NONCE_LENGTH {
        // One hash is ten characters' worth of bits; eight are taken.
        if at % 8 == 0 {
            bits = RandomState::new().hash_one(at);
        }
        nonce.push(char::from(NONCE_ALPHABET[(bits & 63) as usize]));
        bits >>= 6;
    }
    nonce
}

/// The day the player's code is taken to be from: yesterday, counted in
/// days since 1970, which is what the service is given by those who do
/// not read it out of the player's code.
pub(crate) fn signature_timestamp(now: SystemTime) -> u64 {
    const DAY: Duration = Duration::from_secs(24 * 60 * 60);
    let days = now
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() / DAY.as_secs());
    days.saturating_sub(1)
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use ytmapi_rs::query::GetQuery;

    use super::*;

    /// A reply to `player`, built by hand in the shape the service is
    /// known to give. No recording of a real one, signed in, exists.
    fn reply(address: &str) -> String {
        json!({
            "playabilityStatus": { "status": "OK" },
            "playbackTracking": {
                "videostatsPlaybackUrl": { "baseUrl": address },
                "videostatsWatchtimeUrl": { "baseUrl": "https://s.youtube.com/api/stats/watchtime?x=1" },
            },
            "videoDetails": { "videoId": "dQw4w9WgXcQ" },
        })
        .to_string()
    }

    #[test]
    fn the_address_is_read_and_what_the_web_player_adds_is_added() {
        let given = "https://s.youtube.com/api/stats/playback?cl=1&docid=dQw4w9WgXcQ&ei=abc";
        let address = tracking_address(&reply(given)).expect("a known address");
        let ping = address.ping("0123456789abcdef");
        assert_eq!(
            ping.url(),
            "https://s.youtube.com/api/stats/playback?cl=1&docid=dQw4w9WgXcQ&ei=abc\
             &ver=2&c=WEB_REMIX&cpn=0123456789abcdef"
        );
    }

    #[test]
    fn only_a_known_address_is_taken() {
        for good in [
            "https://s.youtube.com/api/stats/playback?docid=a",
            "https://music.youtube.com/api/stats/playback?docid=a",
            "https://www.youtube.com/api/stats/playback?docid=a",
        ] {
            assert!(tracking_address(&reply(good)).is_ok(), "{good}");
        }
        for bad in [
            // Not encrypted.
            "http://s.youtube.com/api/stats/playback?docid=a",
            // Somebody else's host, however it is dressed up.
            "https://s.youtube.com.example.org/api/stats/playback?docid=a",
            "https://example.org/api/stats/playback?docid=a",
            "https://evil-youtube.com/api/stats/playback?docid=a",
            "https://s.youtube.com@example.org/api/stats/playback?docid=a",
            "https://user:word@s.youtube.com/api/stats/playback?docid=a",
            "https://s.youtube.com:8443/api/stats/playback?docid=a",
            // A host of the family that nothing is known to report to.
            "https://accounts.google.com/api/stats/playback?docid=a",
            "https://www.google.com/api/stats/playback?docid=a",
            "https://studio.youtube.com/api/stats/playback?docid=a",
            // Another page of a known host.
            "https://www.youtube.com/logout",
            "https://s.youtube.com/api/stats/playback/../../logout",
            "//s.youtube.com/api/stats/playback",
            "",
        ] {
            assert!(tracking_address(&reply(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_refused_address_is_in_neither_the_error_nor_what_is_printed() {
        let secret = "https://example.org/api/stats/playback?docid=SECRETPLAY";
        let error = tracking_address(&reply(secret)).expect_err("not a known host");
        assert!(!error.to_string().contains("SECRETPLAY"));
        assert!(!error.to_string().contains("example.org"));
        assert!(!format!("{error:?}").contains("SECRETPLAY"));

        let known = "https://s.youtube.com/api/stats/playback?docid=SECRETPLAY";
        let address = tracking_address(&reply(known)).expect("a known address");
        assert!(!format!("{address:?}").contains("SECRETPLAY"));
        assert!(!format!("{:?}", address.ping("0123456789abcdef")).contains("SECRETPLAY"));
    }

    #[test]
    fn a_reply_without_the_address_says_so() {
        for reply in [
            "not json".to_owned(),
            json!({ "playabilityStatus": { "status": "LOGIN_REQUIRED" } }).to_string(),
            json!({ "playbackTracking": { "videostatsPlaybackUrl": { "baseUrl": 7 } } })
                .to_string(),
        ] {
            assert!(matches!(
                tracking_address(&reply),
                Err(ProviderError::Incompatible(_))
            ));
        }
    }

    #[test]
    fn a_nonce_is_sixteen_characters_of_the_alphabet_and_differs_each_time() {
        let made: Vec<String> = (0..64).map(|_| playback_nonce()).collect();
        for nonce in &made {
            assert_eq!(nonce.len(), NONCE_LENGTH);
            assert!(nonce.bytes().all(|byte| NONCE_ALPHABET.contains(&byte)));
        }
        let different: std::collections::HashSet<&String> = made.iter().collect();
        assert_eq!(different.len(), made.len());
        // Not one character over and over either.
        assert!(made.iter().all(|nonce| {
            nonce
                .bytes()
                .collect::<std::collections::HashSet<_>>()
                .len()
                > 4
        }));
    }

    #[test]
    fn the_signature_timestamp_is_yesterday_in_days() {
        let day = Duration::from_secs(24 * 60 * 60);
        assert_eq!(signature_timestamp(UNIX_EPOCH + day * 20_000), 19_999);
        assert_eq!(
            signature_timestamp(UNIX_EPOCH + day * 20_000 + day / 2),
            19_999
        );
        assert_eq!(signature_timestamp(UNIX_EPOCH), 0);
    }
}
