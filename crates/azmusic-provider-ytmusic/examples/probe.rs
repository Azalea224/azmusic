// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Checks the YouTube Music provider against the live service.
//!
//! ```sh
//! cargo run -p azmusic-provider-ytmusic --example probe -- "some song"
//! cargo run -p azmusic-provider-ytmusic --example probe -- --resolve "some song"
//! ```
//!
//! It searches for songs and prints what came back, then looks the first
//! result up by its id and asks for the radio that follows it. With
//! `--resolve` it also asks the stream resolver for the first result's audio
//! stream. It exits
//! with a failure if any step fails or the search finds nothing, so the
//! "playback broke" runbook and the daily canary can use it.

use std::process::ExitCode;
use std::sync::Arc;

use azmusic_model::SearchQuery;
use azmusic_provider::{Playback, Provider};
use azmusic_provider_ytmusic::{YtDlpResolver, YtMusicProvider};

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    // Show what the provider logs, which includes yt-dlp's own error text.
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::new("warn"))
        .with_writer(std::io::stderr)
        .init();

    let mut resolve = false;
    let mut words = Vec::new();
    for arg in std::env::args().skip(1) {
        if arg == "--resolve" {
            resolve = true;
        } else {
            words.push(arg);
        }
    }
    if words.is_empty() {
        eprintln!("usage: probe [--resolve] <search text>");
        return ExitCode::from(2);
    }
    let text = words.join(" ");

    let provider = YtMusicProvider::new(Arc::new(YtDlpResolver::new()));
    let results = match provider.search(&SearchQuery::new(text.as_str())).await {
        Ok(results) => results,
        Err(error) => {
            eprintln!("search failed: {error}");
            return ExitCode::FAILURE;
        }
    };

    let tracks: Vec<_> = results.tracks().collect();
    println!("{} songs for {text:?}", tracks.len());
    for track in tracks.iter().take(5) {
        let length = track
            .duration
            .map_or_else(|| "?".to_owned(), |d| format!("{}s", d.as_secs()));
        let album = track.album.as_ref().map_or("-", |a| a.title.as_str());
        println!(
            "  {}  {} / {} / {album}  [{length}{}]  {} thumbnails",
            track.id,
            track.title,
            track.artist_line(),
            if track.explicit { ", explicit" } else { "" },
            track.artwork.0.len(),
        );
    }
    let Some(first) = tracks.first() else {
        eprintln!("the search found nothing");
        return ExitCode::FAILURE;
    };

    match provider.track(&first.id).await {
        Ok(track) => println!(
            "looked up {}: {} / {}",
            track.id,
            track.title,
            track.artist_line()
        ),
        Err(error) => {
            eprintln!("looking up {} failed: {error}", first.id);
            return ExitCode::FAILURE;
        }
    }
    match provider.radio(&first.id).await {
        Ok(radio) if radio.is_empty() => {
            eprintln!("the radio for {} is empty", first.id);
            return ExitCode::FAILURE;
        }
        Ok(radio) => {
            println!("radio for {}: {} songs", first.id, radio.len());
            for track in radio.iter().take(3) {
                println!("  {}  {} / {}", track.id, track.title, track.artist_line());
            }
        }
        Err(error) => {
            eprintln!("the radio for {} failed: {error}", first.id);
            return ExitCode::FAILURE;
        }
    }

    if resolve {
        match provider.playback(&first.id).await {
            Ok(Playback::Stream(stream)) => {
                // The address carries a signature, so only its host is shown.
                let host = url::Url::parse(&stream.url)
                    .ok()
                    .and_then(|u| u.host_str().map(str::to_owned))
                    .unwrap_or_else(|| "?".to_owned());
                println!(
                    "resolved {}: host {host}, {} headers, codec {:?}, {:?} kbit/s",
                    first.id,
                    stream.headers.len(),
                    stream.codec,
                    stream.bitrate_kbps,
                );
            }
            Ok(other) => println!("resolved {}: {other:?}", first.id),
            Err(error) => {
                eprintln!("resolving {} failed: {error}", first.id);
                return ExitCode::FAILURE;
            }
        }
    }
    ExitCode::SUCCESS
}
