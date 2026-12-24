// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Discord Rich Presence: the song that is playing, on the user's Discord
//! profile, for as long as they have switched that on.
//!
//! This file decides what is shown. [`ipc`] is how it is said to Discord
//! (the local socket Discord's own client, Vesktop and arRPC all offer),
//! and [`presence`] is the task that follows the player and says it.
//!
//! What is shown is the song and nothing else: its title, its artists, its
//! album and cover, how far through it is, and a link to it. Nothing of
//! the account is ever part of it.
//!
//! It is shown under a Discord application of azmusic's own
//! ([`APPLICATION_ID`]), whose name is what follows "Listening to" on the
//! profile. The activity itself carries no name, so nothing here can make
//! azmusic appear as some other application or as the music service.

use std::time::Duration;

use azmusic_core::settings::Discord as DiscordSettings;
use azmusic_core::{PlayerSnapshot, PlayerStatus};
use serde::Serialize;

pub mod ipc;
pub mod presence;

pub use presence::{Options, Presence, spawn};

/// The Discord application the presence is published under.
///
/// The project's own, named `azmusic`, made by its owner on 24 December
/// 2026: the name is what Discord puts after "Listening to". The id is a
/// number and no secret. A fork that publishes under a name of its own
/// makes an application at <https://discord.com/developers/applications>,
/// uploads a picture under Rich Presence > Art Assets with the key
/// [`FALLBACK_IMAGE_KEY`], and puts its id here; left empty, nothing is
/// ever sent, and the settings say that the build cannot show the song
/// on Discord.
pub const APPLICATION_ID: &str = "1585680154586386606";

/// Names another Discord application to publish under, for trying things
/// out before [`APPLICATION_ID`] is filled in, or with an application of
/// one's own. Digits only.
pub const APPLICATION_ID_ENV: &str = "AZMUSIC_DISCORD_APP_ID";

/// The key of the picture, among the Discord application's art assets,
/// that is shown for a song with no cover of its own.
pub const FALLBACK_IMAGE_KEY: &str = "azmusic";

/// How often the presence is said again while it stands. Discord's own
/// client keeps what it was told, but arRPC and Vesktop forget it when
/// they or the page they serve restart, and say nothing when they do.
pub const REFRESH: Duration = Duration::from_secs(25);

/// Discord's activity type for "Listening to".
const ACTIVITY_TYPE_LISTENING: u8 = 2;

/// The longest and shortest a line of text may be. Discord refuses the
/// whole activity over one string outside them, and counts as JavaScript
/// does, in UTF-16 units.
const TEXT_MAX: usize = 128;
const TEXT_MIN: usize = 2;

/// The longest text on a button, and the longest address behind one.
const LABEL_MAX: usize = 32;
const URL_MAX: usize = 512;

/// The longest address of a picture.
const IMAGE_URL_MAX: usize = 256;

/// The width of cover asked of the provider. Discord shows it at most
/// about this large.
const COVER_PX: u32 = 512;

/// The Discord application to publish under: what [`APPLICATION_ID_ENV`]
/// names, or else [`APPLICATION_ID`]. `None` when there is none, or when
/// what is there could not be an application's id.
pub fn application_id() -> Option<String> {
    let overriding = std::env::var(APPLICATION_ID_ENV).ok();
    application_id_from(overriding.as_deref(), APPLICATION_ID)
}

/// Whether the environment names an application to publish under, one
/// that could be an application's id. A variable that is set and empty
/// names none.
pub fn application_id_is_overridden() -> bool {
    let overriding = std::env::var(APPLICATION_ID_ENV).ok();
    application_id_from(overriding.as_deref(), "").is_some()
}

fn application_id_from(overriding: Option<&str>, built_in: &str) -> Option<String> {
    let id = match overriding.map(str::trim) {
        Some(id) if !id.is_empty() => id,
        _ => built_in.trim(),
    };
    // A Discord id is a number of up to twenty digits.
    let plausible = (1..=20).contains(&id.len()) && id.bytes().all(|byte| byte.is_ascii_digit());
    plausible.then(|| id.to_owned())
}

/// Where the presence's button leads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackLink {
    /// The service's name, for the words on the button.
    pub service: String,
    /// The track's own page at the service.
    pub url: String,
}

/// A link button under the presence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Button {
    /// Button text.
    pub label: String,
    /// Where it leads.
    pub url: String,
}

/// Start and end of the current track as Unix seconds. Discord draws a
/// progress bar from them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Timestamps {
    /// When the track started, had it played without pauses.
    pub start: u64,
    /// When the track will end.
    pub end: u64,
}

/// The pictures of a presence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Assets {
    /// The song's cover as an `https` address, which Discord fetches
    /// through its own proxy, or the key of a picture the Discord
    /// application holds.
    pub large_image: String,
    /// What hovering over the picture says: the album.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub large_text: Option<String>,
}

/// The presence to publish, as Discord's `SET_ACTIVITY` takes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Activity {
    /// Discord activity type.
    #[serde(rename = "type")]
    pub kind: u8,
    /// First line: the track title.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
    /// Second line: the artists.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// Progress, only while playing a track of known length.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timestamps: Option<Timestamps>,
    /// The cover.
    pub assets: Assets,
    /// A link to the song, when enabled.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub buttons: Vec<Button>,
}

impl Activity {
    /// Whether Discord, shown `self`, would show the same as for `other`:
    /// everything alike, and the progress within `slack` seconds.
    ///
    /// The start of a track is worked out anew from the position each
    /// time, and comes out a second apart now and then.
    pub fn shows_the_same_as(&self, other: &Self, slack: u64) -> bool {
        let near = match (self.timestamps, other.timestamps) {
            (None, None) => true,
            (Some(a), Some(b)) => {
                a.start.abs_diff(b.start) <= slack && a.end.abs_diff(b.end) <= slack
            }
            _ => false,
        };
        near && self.kind == other.kind
            && self.details == other.details
            && self.state == other.state
            && self.assets == other.assets
            && self.buttons == other.buttons
    }
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// `text` as a line Discord accepts, or `None` when there is nothing to
/// say. One too long is cut and ends in an ellipsis; one of a single
/// character (titles like that exist) is followed by a character that
/// takes no room, since a space might be trimmed away again.
fn line(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let mut line = cut(text, TEXT_MAX);
    while utf16_len(&line) < TEXT_MIN {
        line.push('\u{200b}');
    }
    Some(line)
}

/// `text` in at most `max` UTF-16 units, ending in an ellipsis if any of
/// it had to go.
fn cut(text: &str, max: usize) -> String {
    if utf16_len(text) <= max {
        return text.to_owned();
    }
    let mut kept = String::new();
    let mut units = 1; // the ellipsis
    for character in text.chars() {
        units += character.len_utf16();
        if units > max {
            break;
        }
        kept.push(character);
    }
    kept.truncate(kept.trim_end().len());
    kept.push('…');
    kept
}

/// Whether `url` is an address Discord can be handed: `https`, and no
/// longer than `max`.
fn usable_url(url: &str, max: usize) -> bool {
    url.starts_with("https://") && utf16_len(url) <= max && !url.contains(char::is_whitespace)
}

/// Builds the presence for the current player state.
///
/// Returns `None` when nothing should be published: presence is switched off
/// or hidden, or nothing is loaded. `link` is the track's page at its
/// service, when it has one. `now_ms` is the current Unix time in
/// milliseconds.
pub fn activity(
    settings: &DiscordSettings,
    player: &PlayerSnapshot,
    link: Option<&TrackLink>,
    now_ms: u64,
) -> Option<Activity> {
    if !settings.enabled || settings.hide_listening {
        return None;
    }
    let track = player.track.as_ref()?;
    let details = line(&track.title);
    let state = line(&track.artist_line());
    if details.is_none() && state.is_none() {
        return None;
    }

    // A track played faster ends sooner, so the clock times are those of
    // the track divided by the speed. None while paused: Discord would go
    // on counting.
    let duration = player.duration.or(track.duration);
    let timestamps = match (player.status, duration) {
        (PlayerStatus::Playing, Some(duration)) if !duration.is_zero() && player.speed > 0.0 => {
            let elapsed = player.position.min(duration);
            let speed = f64::from(player.speed);
            let on_the_clock = |part: Duration| (part.as_secs_f64() * 1000.0 / speed) as u64;
            let start = now_ms.saturating_sub(on_the_clock(elapsed));
            let end = now_ms.saturating_add(on_the_clock(duration - elapsed));
            let seconds = |ms: u64| (ms + 500) / 1000;
            Some(Timestamps {
                start: seconds(start),
                end: seconds(end),
            })
        }
        _ => None,
    };

    // A track with no page at its service comes from a server or a
    // folder of the user's own, and the address of its cover would tell
    // Discord, and whoever looks at the profile, where that server is.
    let cover = track
        .artwork
        .best_for(COVER_PX)
        .filter(|_| link.is_some())
        .map(|picture| picture.url.as_str())
        .filter(|url| usable_url(url, IMAGE_URL_MAX));
    let assets = Assets {
        large_image: cover.unwrap_or(FALLBACK_IMAGE_KEY).to_owned(),
        large_text: track.album.as_ref().and_then(|album| line(&album.title)),
    };

    let buttons = match link {
        Some(link) if settings.show_buttons && usable_url(&link.url, URL_MAX) => vec![Button {
            label: cut(&format!("Listen on {}", link.service.trim()), LABEL_MAX),
            url: link.url.clone(),
        }],
        _ => Vec::new(),
    };

    Some(Activity {
        kind: ACTIVITY_TYPE_LISTENING,
        details,
        state,
        timestamps,
        assets,
        buttons,
    })
}

#[cfg(test)]
mod tests {
    use azmusic_model::{AlbumRef, ArtistRef, Artwork, LikeStatus, Thumbnail, Track};

    use super::*;

    fn link() -> TrackLink {
        TrackLink {
            service: "YouTube Music".into(),
            url: "https://music.youtube.com/watch?v=abc".into(),
        }
    }

    fn on() -> DiscordSettings {
        DiscordSettings {
            enabled: true,
            ..DiscordSettings::default()
        }
    }

    fn playing(position: u64, duration: u64) -> PlayerSnapshot {
        PlayerSnapshot {
            status: PlayerStatus::Playing,
            track: Some(Track {
                id: "ytmusic:abc".parse().expect("valid id"),
                title: "Paper Lanterns".into(),
                artists: vec![
                    ArtistRef {
                        id: None,
                        name: "Nadia Rowe".into(),
                    },
                    ArtistRef {
                        id: None,
                        name: "Koji Arai".into(),
                    },
                ],
                album: Some(AlbumRef {
                    id: None,
                    title: "Harbour".into(),
                }),
                duration: Some(Duration::from_secs(duration)),
                artwork: Artwork(vec![
                    Thumbnail {
                        url: "https://img.example/60".into(),
                        width: Some(60),
                        height: Some(60),
                    },
                    Thumbnail {
                        url: "https://img.example/544".into(),
                        width: Some(544),
                        height: Some(544),
                    },
                ]),
                explicit: false,
                like: LikeStatus::Indifferent,
            }),
            position: Duration::from_secs(position),
            duration: Some(Duration::from_secs(duration)),
            volume: 1.0,
            speed: 1.0,
            own_player: false,
            ..PlayerSnapshot::default()
        }
    }

    fn track_of(player: &mut PlayerSnapshot) -> &mut Track {
        player.track.as_mut().expect("has a track")
    }

    #[test]
    fn shows_the_song_its_cover_its_progress_and_a_link() {
        let a = activity(&on(), &playing(30, 200), Some(&link()), 1_000_000_000)
            .expect("published when switched on");
        assert_eq!(a.kind, 2);
        assert_eq!(a.details.as_deref(), Some("Paper Lanterns"));
        assert_eq!(a.state.as_deref(), Some("Nadia Rowe, Koji Arai"));
        assert_eq!(
            a.timestamps,
            Some(Timestamps {
                start: 999_970,
                end: 1_000_170
            })
        );
        assert_eq!(a.assets.large_image, "https://img.example/544");
        assert_eq!(a.assets.large_text.as_deref(), Some("Harbour"));
        assert_eq!(
            a.buttons,
            [Button {
                label: "Listen on YouTube Music".into(),
                url: "https://music.youtube.com/watch?v=abc".into(),
            }]
        );
    }

    #[test]
    fn it_is_written_as_discord_reads_it() {
        let a = activity(&on(), &playing(30, 200), Some(&link()), 1_000_000_000).expect("on");
        assert_eq!(
            serde_json::to_value(&a).expect("serialises"),
            serde_json::json!({
                "type": 2,
                "details": "Paper Lanterns",
                "state": "Nadia Rowe, Koji Arai",
                "timestamps": { "start": 999_970, "end": 1_000_170 },
                "assets": { "large_image": "https://img.example/544", "large_text": "Harbour" },
                "buttons": [{
                    "label": "Listen on YouTube Music",
                    "url": "https://music.youtube.com/watch?v=abc"
                }],
            })
        );
        // No name: the Discord application's own is what is shown, so
        // azmusic cannot come to appear as anything else.
        let mut bare = playing(0, 200);
        bare.status = PlayerStatus::Paused;
        track_of(&mut bare).album = None;
        track_of(&mut bare).artists.clear();
        let settings = DiscordSettings {
            show_buttons: false,
            ..on()
        };
        let a = activity(&settings, &bare, Some(&link()), 0).expect("on");
        assert_eq!(
            serde_json::to_value(&a).expect("serialises"),
            serde_json::json!({
                "type": 2,
                "details": "Paper Lanterns",
                "assets": { "large_image": "https://img.example/544" },
            })
        );
    }

    #[test]
    fn progress_follows_the_position_and_the_speed_and_stops_with_the_music() {
        let mut player = playing(30, 200);
        player.status = PlayerStatus::Paused;
        let a = activity(&on(), &player, None, 1_000_000_000).expect("still shown while paused");
        assert_eq!(a.timestamps, None);
        player.status = PlayerStatus::Loading;
        let a = activity(&on(), &player, None, 1_000_000_000).expect("shown");
        assert_eq!(a.timestamps, None);

        // Twice as fast: thirty seconds of the track took fifteen, and the
        // rest will take eighty-five.
        let mut fast = playing(30, 200);
        fast.speed = 2.0;
        let a = activity(&on(), &fast, None, 1_000_000_000).expect("shown");
        assert_eq!(
            a.timestamps,
            Some(Timestamps {
                start: 999_985,
                end: 1_000_085
            })
        );

        // The engine has not said how long the track is yet: the
        // catalogue's word is used meanwhile.
        let mut early = playing(10, 200);
        early.duration = None;
        let a = activity(&on(), &early, None, 1_000_000_000).expect("shown");
        assert_eq!(a.timestamps.map(|t| t.end - t.start), Some(200));
        // Nobody knows: no bar.
        track_of(&mut early).duration = None;
        let a = activity(&on(), &early, None, 1_000_000_000).expect("shown");
        assert_eq!(a.timestamps, None);
        // A position past the end does not put the end in the past of
        // the start.
        let a = activity(&on(), &playing(500, 200), None, 1_000_000_000).expect("shown");
        assert_eq!(
            a.timestamps,
            Some(Timestamps {
                start: 999_800,
                end: 1_000_000
            })
        );
    }

    #[test]
    fn respects_the_settings() {
        let player = playing(0, 200);
        assert_eq!(
            activity(&DiscordSettings::default(), &player, Some(&link()), 0),
            None,
            "off until switched on"
        );
        let hidden = DiscordSettings {
            hide_listening: true,
            ..on()
        };
        assert_eq!(activity(&hidden, &player, Some(&link()), 0), None);
        let no_buttons = DiscordSettings {
            show_buttons: false,
            ..on()
        };
        let a = activity(&no_buttons, &player, Some(&link()), 0).expect("published");
        assert!(a.buttons.is_empty());
        let json = serde_json::to_value(&a).expect("serialises");
        assert!(
            json.get("buttons").is_none(),
            "empty buttons are left out of the payload"
        );
        // A provider with no page to link to: no button either.
        let a = activity(&on(), &player, None, 0).expect("published");
        assert!(a.buttons.is_empty());
    }

    #[test]
    fn nothing_playing_means_no_presence() {
        assert_eq!(
            activity(&on(), &PlayerSnapshot::default(), Some(&link()), 0),
            None
        );
        let mut nameless = playing(0, 200);
        track_of(&mut nameless).title = "  ".into();
        track_of(&mut nameless).artists.clear();
        assert_eq!(activity(&on(), &nameless, Some(&link()), 0), None);
    }

    #[test]
    fn every_string_is_one_discord_accepts() {
        let mut player = playing(0, 200);
        // A title of one character, and one far too long.
        track_of(&mut player).title = "Ø".into();
        let a = activity(&on(), &player, None, 0).expect("published");
        let details = a.details.expect("has a title");
        assert!(details.starts_with('Ø'));
        assert_eq!(utf16_len(&details), 2);
        assert_eq!(details.trim(), details, "the padding is not trimmed away");

        // Counted as Discord counts: each of these is two units.
        track_of(&mut player).title = "𝄞".repeat(100);
        track_of(&mut player).album = Some(AlbumRef {
            id: None,
            title: format!("A {}", "long ".repeat(60)),
        });
        let a = activity(&on(), &player, None, 0).expect("published");
        let details = a.details.expect("has a title");
        assert_eq!(utf16_len(&details), 127);
        assert!(details.ends_with('…'));
        let album = a.assets.large_text.expect("has an album");
        assert!(
            utf16_len(&album) <= 128 && album.ends_with("long…"),
            "{album}"
        );

        // An album named with one letter, and none at all.
        track_of(&mut player).album = Some(AlbumRef {
            id: None,
            title: "X".into(),
        });
        let a = activity(&on(), &player, None, 0).expect("published");
        assert_eq!(a.assets.large_text.as_deref().map(utf16_len), Some(2));
        track_of(&mut player).album = Some(AlbumRef {
            id: None,
            title: " ".into(),
        });
        let a = activity(&on(), &player, None, 0).expect("published");
        assert_eq!(a.assets.large_text, None);

        // A service with a long name still gets a button Discord takes.
        let long = TrackLink {
            service: "The Very Long Named Music Service".into(),
            url: "https://music.example/t/1".into(),
        };
        let a = activity(&on(), &player, Some(&long), 0).expect("published");
        assert!(utf16_len(&a.buttons[0].label) <= 32, "{:?}", a.buttons);
    }

    #[test]
    fn a_track_with_no_page_of_its_own_shows_no_cover() {
        let mut player = playing(0, 200);
        let cover = "https://home.example/Items/1/Images/Primary";
        track_of(&mut player).artwork = Artwork(vec![Thumbnail {
            url: cover.into(),
            width: Some(544),
            height: Some(544),
        }]);
        // A server of the user's own: its address stays at home.
        let a = activity(&on(), &player, None, 0).expect("published");
        assert_eq!(a.assets.large_image, FALLBACK_IMAGE_KEY);
        let link = TrackLink {
            service: "Fake Music".into(),
            url: "https://music.example/t/1".into(),
        };
        let a = activity(&on(), &player, Some(&link), 0).expect("published");
        assert_eq!(a.assets.large_image, cover);
    }

    #[test]
    fn a_cover_or_a_link_discord_could_not_use_is_left_out() {
        let mut player = playing(0, 200);
        for unusable in [
            "http://img.example/plain".to_owned(),
            "file:///home/someone/cover.jpg".to_owned(),
            format!("https://img.example/{}", "x".repeat(300)),
        ] {
            track_of(&mut player).artwork = Artwork(vec![Thumbnail {
                url: unusable,
                width: Some(544),
                height: Some(544),
            }]);
            let a = activity(&on(), &player, None, 0).expect("published");
            assert_eq!(a.assets.large_image, FALLBACK_IMAGE_KEY);
        }
        track_of(&mut player).artwork = Artwork::default();
        let a = activity(&on(), &player, None, 0).expect("published");
        assert_eq!(a.assets.large_image, FALLBACK_IMAGE_KEY);

        let odd = TrackLink {
            service: "Fake Music".into(),
            url: "fake://track/1".into(),
        };
        let a = activity(&on(), &player, Some(&odd), 0).expect("published");
        assert!(a.buttons.is_empty());
    }

    #[test]
    fn a_second_either_way_is_the_same_progress() {
        let at = |position| {
            activity(&on(), &playing(position, 200), None, 1_000_000_000).expect("published")
        };
        assert!(at(30).shows_the_same_as(&at(31), 2));
        assert!(at(30).shows_the_same_as(&at(28), 2));
        assert!(!at(30).shows_the_same_as(&at(40), 2), "a seek");
        let mut paused = playing(30, 200);
        paused.status = PlayerStatus::Paused;
        let paused = activity(&on(), &paused, None, 1_000_000_000).expect("published");
        assert!(!at(30).shows_the_same_as(&paused, 2));
        let mut other = playing(30, 200);
        track_of(&mut other).title = "Another".into();
        let other = activity(&on(), &other, None, 1_000_000_000).expect("published");
        assert!(!at(30).shows_the_same_as(&other, 2));
    }

    #[test]
    fn the_application_id_is_a_number_or_nothing() {
        assert_eq!(application_id_from(None, ""), None);
        assert_eq!(application_id_from(Some("  "), ""), None);
        assert_eq!(
            application_id_from(None, "1234567890123456789").as_deref(),
            Some("1234567890123456789")
        );
        assert_eq!(
            application_id_from(Some(" 42 "), "1234567890123456789").as_deref(),
            Some("42")
        );
        // Not an id: nothing is sent under a name somebody typed.
        assert_eq!(application_id_from(Some("azmusic"), ""), None);
        // What `--demo` goes by: a variable that is set and empty names
        // no application, so the built-in one must not be published under.
        assert!(application_id_from(Some(""), "").is_none());
        assert!(application_id_from(Some("42"), "").is_some());
        assert_eq!(application_id_from(Some("123456789012345678901"), ""), None);
    }

    #[test]
    fn this_build_has_an_application_of_its_own() {
        // It is one Discord could take, and it is what is published
        // under when nothing names another.
        assert_eq!(
            application_id_from(None, APPLICATION_ID).as_deref(),
            Some(APPLICATION_ID),
            "APPLICATION_ID is not a Discord id"
        );
        // Never the Electron app's.
        assert_ne!(APPLICATION_ID, "1477073382104371360");
    }
}
