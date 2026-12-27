// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! How a provider hands a track over for playback.

use std::collections::BTreeMap;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr};
use std::time::{Duration, SystemTime};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::{ProviderError, Result};

/// An audio stream the audio engine can open by itself.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct StreamDescriptor {
    /// Where the audio is. Usually HTTPS; `file://` for local music.
    pub url: String,
    /// Extra HTTP headers the server requires.
    pub headers: BTreeMap<String, String>,
    /// Codec name as the service reports it, such as `opus` or `mp4a.40.2`.
    pub codec: Option<String>,
    /// Average bitrate in kbit/s.
    pub bitrate_kbps: Option<u32>,
    /// Track length, when the service reports it with the stream.
    pub duration: Option<Duration>,
    /// When the URL stops working. Streaming services sign URLs for a few
    /// hours; the core re-resolves instead of playing an expired one.
    pub expires_at: Option<SystemTime>,
    /// Set for a stream that is handed out in pieces instead of at one
    /// address. `url` is then the address of the beginning
    /// ([`StreamPieces::init`]), for whoever only wants to know where
    /// the stream is from; an engine plays the pieces.
    #[serde(default)]
    pub pieces: Option<StreamPieces>,
    /// Set for a broadcast: a stream with no beginning and no end, as a
    /// radio station sends one. It has no length whatever `duration`
    /// says, there is nowhere in it to seek to, and it plays at normal
    /// speed only. It never ends by itself, so an end is a failure: the
    /// station stopped sending. Whoever plays it shows it as live and
    /// goes on to nothing after it unasked.
    #[serde(default)]
    pub live: bool,
    /// Set for a stream from a server of the user's own. Whoever plays it
    /// then fetches it the way the provider asks that server: past the
    /// system's proxy where the provider goes past it, and with nothing
    /// of the sign-in going anywhere else. For some servers the sign-in
    /// is in the address, so no header tells such a stream apart.
    #[serde(default)]
    pub own_server: Option<OwnServer>,
}

/// How a server of the user's own is asked: see
/// [`StreamDescriptor::own_server`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnServer {
    /// Whether the provider asks this server without a proxy, whatever
    /// the system names, as it does one on the user's own network.
    pub direct: bool,
}

/// How the names end that only this computer or a network of the user's own
/// knows.
const HOME_NAMES: [&str; 7] = [
    ".localhost",
    ".localdomain",
    ".localdomain6",
    ".local",
    ".lan",
    ".internal",
    ".home.arpa",
];

impl OwnServer {
    /// How to ask a server the user named, by its host as the `url` crate
    /// writes one (`Url::host_str`), an IPv6 number in its brackets.
    ///
    /// One on this computer or a network of the user's own is asked
    /// directly, going by its name or number alone: a proxy as a rule
    /// cannot get there, and over plain `http` it would read the sign-in.
    /// So whatever is likely to be at home counts, a name with no dot in
    /// it too. **It is no rule for where a password may go unencrypted**:
    /// that one has to be strict, and the providers have their own.
    #[must_use]
    pub fn at(host: &str) -> Self {
        let number = host
            .strip_prefix('[')
            .and_then(|host| host.strip_suffix(']'))
            .unwrap_or(host);
        let direct = match number.parse() {
            Ok(IpAddr::V4(ip)) => is_at_home(ip),
            Ok(IpAddr::V6(ip)) => {
                ip.is_loopback()
                    || ip.is_unspecified()
                    || ip.is_unique_local()
                    || ip.is_unicast_link_local()
                    || ip.to_ipv4_mapped().is_some_and(is_at_home)
            }
            Err(_) => {
                let name = host.trim_end_matches('.').to_ascii_lowercase();
                !name.is_empty()
                    && (!name.contains('.') || HOME_NAMES.iter().any(|end| name.ends_with(end)))
            }
        };
        Self { direct }
    }
}

fn is_at_home(ip: Ipv4Addr) -> bool {
    let [first, second, ..] = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        // Shared by a provider's customers, and by private overlays.
        || (first == 100 && (64..128).contains(&second))
}

/// The headers that say nothing of who is asking, in small letters.
const PLAIN_HEADERS: [&str; 6] = [
    "user-agent",
    "accept",
    "accept-language",
    "accept-encoding",
    "referer",
    "origin",
];

/// Whether a header of this name holds nothing that signs anybody in. One
/// whose name is not known counts as a secret: services make up names of
/// their own for a key.
#[must_use]
pub fn is_plain_header(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    PLAIN_HEADERS.contains(&name.as_str()) || name.starts_with("sec-fetch-")
}

/// One audio file cut into a beginning and numbered parts, each at an
/// address of its own: fragmented MP4, as a DASH manifest lists it. The
/// `headers` of the [`StreamDescriptor`] go with every request.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamPieces {
    /// The address of the beginning, which says what the audio is and
    /// has no sound in it.
    pub init: String,
    /// The parts, in the order they play.
    pub parts: Vec<StreamPiece>,
}

/// One part of a [`StreamPieces`].
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamPiece {
    /// Where it is.
    pub url: String,
    /// How long it plays.
    pub duration: Duration,
}

impl fmt::Debug for StreamPieces {
    /// How many parts, and nothing of where they are: an address can
    /// carry a token.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StreamPieces")
            .field("parts", &self.parts.len())
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for StreamPiece {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StreamPiece")
            .field("duration", &self.duration)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for StreamDescriptor {
    /// Names the headers and never prints their values, nor what follows
    /// the path in the address: a service people sign in to can take its
    /// token in either.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let url = match self.url.find(['?', '#']) {
            Some(end) => format!("{}?<redacted>", &self.url[..end]),
            None => self.url.clone(),
        };
        let headers: BTreeMap<&str, &str> = self
            .headers
            .keys()
            .map(|name| (name.as_str(), "<redacted>"))
            .collect();
        f.debug_struct("StreamDescriptor")
            .field("url", &url)
            .field("headers", &headers)
            .field("codec", &self.codec)
            .field("bitrate_kbps", &self.bitrate_kbps)
            .field("duration", &self.duration)
            .field("expires_at", &self.expires_at)
            .field("pieces", &self.pieces)
            .field("live", &self.live)
            .field("own_server", &self.own_server)
            .finish()
    }
}

impl StreamDescriptor {
    /// A descriptor with only a URL, for tests and simple providers.
    pub fn from_url(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            headers: BTreeMap::new(),
            codec: None,
            bitrate_kbps: None,
            duration: None,
            expires_at: None,
            pieces: None,
            live: false,
            own_server: None,
        }
    }

    /// Whether this stream may not be handed to a player that follows a
    /// redirect with everything it was given, or that asks the system's
    /// proxy for whatever it is told to play: it is from a server of the
    /// user's own, or has a header that may sign somebody in.
    #[must_use]
    pub fn needs_care(&self) -> bool {
        self.own_server.is_some() || !self.headers.keys().all(|name| is_plain_header(name))
    }

    /// Whether the URL has passed its expiry time.
    pub fn is_expired(&self, now: SystemTime) -> bool {
        self.expires_at.is_some_and(|at| at <= now)
    }
}

/// A transport command for a provider-owned player.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SessionCommand {
    /// Start or resume.
    Play,
    /// Pause.
    Pause,
    /// Stop and release the track. The last command a session gets.
    Stop,
    /// Jump to a position.
    Seek(Duration),
    /// Set volume, 0.0 to 1.0, as the user has it on the slider.
    /// azmusic's own engine plays at the cube of that, which is closer to
    /// how loud things seem, and a player that takes a plain factor has to
    /// be given the cube to be as loud.
    SetVolume(f32),
}

/// Something a provider-owned player reports while it runs.
#[derive(Debug)]
pub enum SessionEvent {
    /// The player is fetching the track, or more of it.
    Buffering,
    /// The track is playing.
    Playing,
    /// The track is paused, whoever paused it: the user may have done so
    /// in the player itself.
    Paused,
    /// Where in the track the player is. Reported about once a second
    /// while it plays, and after every seek.
    Position(Duration),
    /// The length of the track became known.
    Duration(Duration),
    /// The track played to its end. Nothing is reported after this.
    Finished,
    /// The track cannot be played, or the player has gone away. Nothing
    /// is reported after this.
    Failed(ProviderError),
}

/// A player the provider drives itself, playing one track.
///
/// Some services cannot hand out a plain stream URL: playback must go through
/// their own SDK or device. Such a provider advertises
/// [`Capability::OwnPlayer`](crate::Capability::OwnPlayer) and returns a
/// session, and azmusic sends it transport commands and listens to it in
/// place of its own engine.
///
/// What each side can count on:
///
/// - A session is asked for only when its track is to play now, never
///   ahead of time. It makes no sound until it is told
///   [`Play`](SessionCommand::Play), which comes after the volume.
/// - [`Stop`](SessionCommand::Stop) is the last command every session
///   gets, however it ended, and after it the player makes no sound. A
///   session that has been stopped, or that a newer one of the same player
///   has taken over from, must not disturb that newer one: a command that
///   was slow to arrive does nothing.
/// - A session that has reported [`SessionEvent::Finished`] or
///   [`SessionEvent::Failed`] plays nothing more by itself. A player that
///   would go on to a track of its own choosing is stopped by the provider.
#[async_trait]
pub trait PlayerSession: Send + Sync {
    /// Carries out one transport command.
    async fn command(&self, command: SessionCommand) -> Result<()>;

    /// Waits for the next thing the player reports. Nothing may be lost
    /// when the wait is given up, which happens when the core lets go of
    /// the session.
    async fn next_event(&self) -> SessionEvent;
}

/// The result of asking a provider to play a track.
pub enum Playback {
    /// A stream for azmusic's own audio engine. The common case.
    Stream(StreamDescriptor),
    /// A provider-owned player. Only from a provider that advertises
    /// [`Capability::OwnPlayer`](crate::Capability::OwnPlayer).
    Session(Box<dyn PlayerSession>),
}

impl fmt::Debug for Playback {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stream(stream) => f.debug_tuple("Stream").field(stream).finish(),
            Self::Session(_) => f.write_str("Session(..)"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_names_the_headers_and_not_their_values() {
        let mut stream = StreamDescriptor::from_url("https://music.example/1");
        stream
            .headers
            .insert("Authorization".into(), "hunter2".into());
        let shown = format!("{:?}", Playback::Stream(stream));
        assert!(shown.contains("Authorization"), "{shown}");
        assert!(!shown.contains("hunter2"), "{shown}");
    }

    #[test]
    fn a_stream_is_not_live_unless_its_provider_says_so() {
        let mut stream = StreamDescriptor::from_url("http://radio.example/stream");
        assert!(!stream.live);
        assert!(format!("{stream:?}").contains("live: false"));
        stream.live = true;
        assert!(format!("{stream:?}").contains("live: true"));
    }

    #[test]
    fn a_stream_with_a_sign_in_needs_care() {
        let with = |name: &str| {
            let mut stream = StreamDescriptor::from_url("https://music.example/1");
            stream.headers.insert(name.into(), "a".into());
            stream
        };
        assert!(!StreamDescriptor::from_url("https://music.example/1").needs_care());
        for plain in [
            "User-Agent",
            "ACCEPT",
            "accept-language",
            "Accept-Encoding",
            "Referer",
            "Origin",
            "Sec-Fetch-Mode",
        ] {
            assert!(!with(plain).needs_care(), "{plain}");
        }
        for secret in [
            "Authorization",
            "cookie",
            "X-Emby-Token",
            "X-Whatever",
            "Accept-Key",
            "",
        ] {
            assert!(with(secret).needs_care(), "{secret:?}");
        }
        // One plain header does not make up for another.
        let mut both = with("Accept");
        both.headers.insert("X-Key".into(), "a".into());
        assert!(both.needs_care());
        // A sign-in in the address shows in no header.
        let mut own = StreamDescriptor::from_url("https://music.example/1?t=a");
        own.own_server = Some(OwnServer { direct: false });
        assert!(own.needs_care());
    }

    #[test]
    fn debug_leaves_the_query_out_of_the_address() {
        for (url, wanted) in [
            (
                "https://music.example:4533/rest/stream.view?id=1&t=hunter2",
                "\"https://music.example:4533/rest/stream.view?<redacted>\"",
            ),
            (
                "https://music.example/1#hunter2",
                "\"https://music.example/1?<redacted>\"",
            ),
            ("file:///music/1.flac", "\"file:///music/1.flac\""),
        ] {
            let shown = format!("{:?}", StreamDescriptor::from_url(url));
            assert!(shown.contains(wanted), "{shown}");
            assert!(!shown.contains("hunter2"), "{shown}");
        }
    }

    /// Hosts as `Url::host_str` gives them.
    #[test]
    fn a_server_on_the_users_own_network_is_asked_directly() {
        for (direct, hosts) in [
            (
                true,
                &[
                    "localhost",
                    "music.localhost",
                    "localhost.localdomain",
                    "127.0.0.1",
                    "0.0.0.0",
                    "10.1.2.3",
                    "172.31.0.9",
                    "192.168.1.20",
                    "169.254.7.9",
                    "100.64.0.1",
                    "100.127.255.254",
                    "[::1]",
                    "[fd12::7]",
                    "[fe80::7]",
                    "[febf::7]",
                    "[::ffff:c0a8:114]",
                    "[::ffff:192.168.1.20]",
                    "nas",
                    "nas.",
                    "nas.local",
                    "nas.lan",
                    "NAS.Lan.",
                    "nas.home.arpa",
                    "music.internal",
                ][..],
            ),
            (
                false,
                &[
                    "",
                    "music.example",
                    "music.example.",
                    "8.8.8.8",
                    "172.32.0.9",
                    "169.253.0.1",
                    "100.63.255.255",
                    "100.128.0.1",
                    "[2001:db8::1]",
                    "[fec0::7]",
                    "[::ffff:808:808]",
                    // Names made to look close by.
                    "nas.lan.example",
                    "localhost.example",
                    "192.168.1.20.example",
                    "nas.notlan",
                    "internal.example",
                ],
            ),
        ] {
            let wrong: Vec<_> = hosts
                .iter()
                .filter(|host| OwnServer::at(host).direct != direct)
                .collect();
            assert!(wrong.is_empty(), "not {direct}: {wrong:?}");
        }
    }
}
