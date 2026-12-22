// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Discord Rich Presence: what to show.
//!
//! This module decides the content of the presence. Sending it to Discord
//! (over the desktop client's socket, or to arRPC) is added in milestone 6
//! and will use the constants defined here.

use std::time::Duration;

use azmusic_core::settings::Discord as DiscordSettings;
use azmusic_core::{PlayerSnapshot, PlayerStatus};
use serde::Serialize;

/// The Discord application the presence is published under. It decides the
/// name and artwork Discord shows, and is the same one the Electron app used.
pub const CLIENT_ID: &str = "1477073382104371360";

/// The artwork key registered on that Discord application.
pub const LARGE_IMAGE_KEY: &str = "ytm";

/// Ports arRPC may listen on for WebSocket connections.
pub const ARRPC_PORTS: std::ops::RangeInclusive<u16> = 6463..=6472;

/// How often to re-send the presence to arRPC while playing, so it survives
/// an arRPC restart.
pub const ARRPC_REFRESH: Duration = Duration::from_secs(25);

/// Discord's activity type for "Listening to".
const ACTIVITY_TYPE_LISTENING: u8 = 2;

/// Where the presence's buttons lead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceLinks {
    /// The service's name, shown as the activity name and on the buttons.
    pub name: String,
    /// The service's front page.
    pub home_url: String,
    /// The current track's page, when the provider can link to it.
    pub track_url: Option<String>,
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

/// The presence to publish.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Activity {
    /// Discord activity type.
    #[serde(rename = "type")]
    pub kind: u8,
    /// Activity name: the service.
    pub name: String,
    /// First line: the track title.
    pub details: String,
    /// Second line: the artists.
    pub state: String,
    /// Artwork key.
    pub large_image: String,
    /// Artwork tooltip.
    pub large_text: String,
    /// Progress, only while playing a track of known length.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timestamps: Option<Timestamps>,
    /// Link buttons, when enabled.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub buttons: Vec<Button>,
}

/// Builds the presence for the current player state.
///
/// Returns `None` when nothing should be published: presence is switched off
/// or hidden, or nothing is loaded. `now` is the current Unix time in
/// seconds.
pub fn activity(
    settings: &DiscordSettings,
    player: &PlayerSnapshot,
    links: &ServiceLinks,
    now: u64,
) -> Option<Activity> {
    if !settings.enabled || settings.hide_listening {
        return None;
    }
    let track = player.track.as_ref()?;
    let artists = track.artist_line();
    if track.title.is_empty() && artists.is_empty() {
        return None;
    }

    let timestamps = match (player.status, player.duration) {
        (PlayerStatus::Playing, Some(duration)) if !duration.is_zero() => {
            let elapsed = player.position.min(duration);
            Some(Timestamps {
                start: now.saturating_sub(elapsed.as_secs()),
                end: now + (duration - elapsed).as_secs(),
            })
        }
        _ => None,
    };

    let buttons = if settings.show_buttons {
        vec![
            Button {
                label: format!("Listen on {}", links.name),
                url: links
                    .track_url
                    .clone()
                    .unwrap_or_else(|| links.home_url.clone()),
            },
            Button {
                label: links.name.clone(),
                url: links.home_url.clone(),
            },
        ]
    } else {
        Vec::new()
    };

    Some(Activity {
        kind: ACTIVITY_TYPE_LISTENING,
        name: links.name.clone(),
        details: track.title.clone(),
        state: artists,
        large_image: LARGE_IMAGE_KEY.to_owned(),
        large_text: links.name.clone(),
        timestamps,
        buttons,
    })
}

#[cfg(test)]
mod tests {
    use azmusic_model::{ArtistRef, Artwork, LikeStatus, Track};

    use super::*;

    fn links() -> ServiceLinks {
        ServiceLinks {
            name: "YouTube Music".into(),
            home_url: "https://music.youtube.com".into(),
            track_url: Some("https://music.youtube.com/watch?v=abc".into()),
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
                album: None,
                duration: Some(Duration::from_secs(duration)),
                artwork: Artwork::default(),
                explicit: false,
                like: LikeStatus::Indifferent,
            }),
            position: Duration::from_secs(position),
            duration: Some(Duration::from_secs(duration)),
            volume: 1.0,
            speed: 1.0,
            ..PlayerSnapshot::default()
        }
    }

    #[test]
    fn shows_track_artists_progress_and_buttons() {
        let a = activity(
            &DiscordSettings::default(),
            &playing(30, 200),
            &links(),
            1_000_000,
        )
        .expect("presence is on by default");
        assert_eq!(a.kind, 2);
        assert_eq!(a.details, "Paper Lanterns");
        assert_eq!(a.state, "Nadia Rowe, Koji Arai");
        assert_eq!(
            a.timestamps,
            Some(Timestamps {
                start: 999_970,
                end: 1_000_170
            })
        );
        assert_eq!(a.buttons.len(), 2);
        assert_eq!(a.buttons[0].url, "https://music.youtube.com/watch?v=abc");
    }

    #[test]
    fn paused_has_no_progress_bar() {
        let mut player = playing(30, 200);
        player.status = PlayerStatus::Paused;
        let a = activity(&DiscordSettings::default(), &player, &links(), 1_000_000)
            .expect("still published while paused");
        assert_eq!(a.timestamps, None);
    }

    #[test]
    fn respects_the_settings() {
        let player = playing(0, 200);
        let off = DiscordSettings {
            enabled: false,
            ..DiscordSettings::default()
        };
        assert_eq!(activity(&off, &player, &links(), 0), None);
        let hidden = DiscordSettings {
            hide_listening: true,
            ..DiscordSettings::default()
        };
        assert_eq!(activity(&hidden, &player, &links(), 0), None);
        let no_buttons = DiscordSettings {
            show_buttons: false,
            ..DiscordSettings::default()
        };
        let a = activity(&no_buttons, &player, &links(), 0).expect("published");
        assert!(a.buttons.is_empty());
        let json = serde_json::to_value(&a).expect("serialises");
        assert!(
            json.get("buttons").is_none(),
            "empty buttons are left out of the payload"
        );
        assert_eq!(json["type"], 2);
    }

    #[test]
    fn nothing_playing_means_no_presence() {
        assert_eq!(
            activity(
                &DiscordSettings::default(),
                &PlayerSnapshot::default(),
                &links(),
                0
            ),
            None
        );
    }
}
