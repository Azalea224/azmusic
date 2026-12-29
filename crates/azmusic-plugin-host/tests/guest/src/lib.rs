// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The plugin the plugin host's tests run.
//!
//! It does what it is told through `on-ui-action`, whose widget id is the
//! name of something to try, and answers by rendering a line of text in the
//! overlay slot. What the host calls by itself (`start`, the player events,
//! `stop`) leaves its mark in the other slots and in storage.

wit_bindgen::generate!({
    path: "../../../azmusic-plugin-api/wit",
    world: "background",
});

use azmusic::plugin::types::{PlayerState, PlayerStatus};
use azmusic::plugin::ui::{Button, Lines, Slider, Slot, Toggle, Widget};
use azmusic::plugin::{http, log, lyrics, player, storage, ui};

struct Guest;

/// What `late` learned after its wait, for `stop` to keep: by then
/// nothing else of this plugin's is heard.
static LATE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

export!(Guest);

fn answer(text: String) {
    ui::render(Slot::Overlay, &[Widget::Text(text)]);
}

fn describe(state: &PlayerState) -> String {
    let status = match state.status {
        PlayerStatus::Stopped => "stopped",
        PlayerStatus::Loading => "loading",
        PlayerStatus::Playing => "playing",
        PlayerStatus::Paused => "paused",
    };
    let title = state
        .track
        .as_ref()
        .map_or("-", |track| track.title.as_str());
    format!("{status}|{title}|{:.2}", state.volume)
}

fn service_lyrics(track: &str) -> String {
    match lyrics::service(track) {
        Ok(Some(found)) => {
            let first = found.lines.first();
            format!(
                "{} lines|{}|{}|{}",
                found.lines.len(),
                first.map_or("-", |line| line.text.as_str()),
                first
                    .and_then(|line| line.at_ms)
                    .map_or("untimed".to_owned(), |at| at.to_string()),
                found.source
            )
        }
        Ok(None) => "none".into(),
        Err(lyrics::LyricsError::NotAllowed) => "not-allowed".into(),
        Err(lyrics::LyricsError::NotCurrent) => "not-current".into(),
        Err(lyrics::LyricsError::Failed(why)) => format!("failed:{why}"),
    }
}

fn count(key: &str) -> u32 {
    let next = storage::get(key).and_then(|n| n.parse().ok()).unwrap_or(0) + 1;
    storage::set(key, &next.to_string());
    next
}

impl exports::azmusic::plugin::events::Guest for Guest {
    fn start() {
        log::write(log::Level::Info, "the test guest started");
        let starts = count("starts");
        ui::render(
            Slot::Sidebar,
            &[
                Widget::Text(format!("starts={starts}")),
                Widget::Button(Button {
                    id: "ping".into(),
                    label: "Ping".into(),
                    icon: None,
                }),
                Widget::Toggle(Toggle {
                    id: "switch".into(),
                    label: "A switch".into(),
                    on: true,
                }),
                Widget::Slider(Slider {
                    id: "level".into(),
                    label: "A level".into(),
                    min: 0.0,
                    max: 10.0,
                    value: 4.0,
                }),
                Widget::Lines(Lines {
                    items: vec!["one".into(), "two".into()],
                    highlighted: Some(1),
                    starts_ms: vec![0, 1500],
                }),
            ],
        );
    }

    fn on_player_changed(state: PlayerState) {
        ui::render(
            Slot::PlayerBar,
            &[Widget::Text(format!("player:{}", describe(&state)))],
        );
    }

    fn on_position(position_ms: u64) {
        let calls = count("positions");
        ui::render(
            Slot::Settings,
            &[Widget::Text(format!("position:{position_ms}:{calls}"))],
        );
    }

    fn on_ui_action(widget_id: String, value: Option<String>) {
        let value = value.unwrap_or_default();
        match widget_id.as_str() {
            "ping" => answer(format!("pong:{value}")),
            "state" => answer(format!("state:{}", describe(&player::state()))),
            "pause" => {
                player::pause();
                answer("pause:asked".into());
            }
            "volume" => {
                player::set_volume(value.parse().unwrap_or(f32::NAN));
                answer("volume:asked".into());
            }
            "fetch" => {
                let reply = http::fetch(&http::Request {
                    method: "GET".into(),
                    url: value,
                    headers: Vec::new(),
                    body: None,
                });
                answer(match reply {
                    Ok(response) => format!("fetch:ok:{}", response.status),
                    Err(http::HttpError::NotAllowed(why)) => format!("fetch:not-allowed:{why}"),
                    Err(http::HttpError::Timeout) => "fetch:timeout".into(),
                    Err(http::HttpError::Failed(why)) => format!("fetch:failed:{why}"),
                });
            }
            "lyrics" => answer(format!("lyrics:{}", service_lyrics(&value))),
            "set" => {
                let (key, text) = value.split_once('=').unwrap_or((&value, ""));
                storage::set(key, text);
                answer(format!("set:{key}"));
            }
            "get" => answer(format!(
                "get:{}",
                storage::get(&value).unwrap_or_else(|| "<none>".into())
            )),
            "remove" => {
                storage::remove(&value);
                answer(format!("remove:{value}"));
            }
            "fill" => {
                // More than the store may hold, a piece at a time.
                let piece = "x".repeat(60_000);
                for n in 0..20 {
                    storage::set(&format!("fill{n}"), &piece);
                }
                answer("fill:done".into());
            }
            "flood" => {
                let long = "y".repeat(10_000);
                let widgets: Vec<Widget> = (0..500).map(|_| Widget::Text(long.clone())).collect();
                ui::render(Slot::Overlay, &widgets);
            }
            "loop" => {
                let mut n: u64 = 0;
                loop {
                    n = std::hint::black_box(n.wrapping_add(1));
                }
            }
            // Waiting costs none of the ration of work a loop uses up. What
            // waits says first that it has begun.
            "wait" => {
                answer("wait:begun".into());
                let seconds = value.parse().unwrap_or(1);
                std::thread::sleep(std::time::Duration::from_secs(seconds));
            }
            // Waits, and then looks about: what is playing, whether a
            // request gets as far as the network and one for a track's
            // lyrics as far as the service, and what is kept.
            "late" => {
                answer("late:begun".into());
                let (url, track) = value.split_once(' ').unwrap_or((&value, ""));
                std::thread::sleep(std::time::Duration::from_secs(2));
                let reply = http::fetch(&http::Request {
                    method: "GET".into(),
                    url: url.to_owned(),
                    headers: Vec::new(),
                    body: None,
                });
                let fetched = match reply {
                    Ok(_) => "ok".to_owned(),
                    Err(http::HttpError::NotAllowed(why)) => format!("not-allowed:{why}"),
                    Err(http::HttpError::Timeout) => "timeout".into(),
                    Err(http::HttpError::Failed(why)) => format!("failed:{why}"),
                };
                storage::set("written-late", "yes");
                *LATE.lock().unwrap() = Some(format!(
                    "{} / {fetched} / {}",
                    describe(&player::state()),
                    service_lyrics(track)
                ));
            }
            "panic" => panic!("the test guest was told to panic"),
            "hoard" => {
                // More memory than the host allows a plugin.
                let mut kept: Vec<Vec<u8>> = Vec::new();
                for _ in 0..64 {
                    kept.push(vec![1; 8 << 20]);
                }
                answer(format!("hoard:{}", kept.len()));
            }
            "files" => {
                let seen = std::fs::read_dir("/").is_ok()
                    || std::fs::read_to_string("/etc/hostname").is_ok()
                    || std::env::vars().next().is_some()
                    || std::env::args().next().is_some_and(|arg| !arg.is_empty());
                answer(format!("files:{seen}"));
            }
            other => answer(format!("unknown:{other}")),
        }
    }

    fn stop() {
        storage::set("stopped", "yes");
        if let Some(late) = LATE.lock().unwrap().take() {
            storage::set("late", &late);
        }
    }
}
