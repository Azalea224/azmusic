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
//! result up by its id and asks for the radio that follows it. It then
//! searches for everything at once and opens the first album, artist and
//! playlist that turn up, then the home and explore pages and a long
//! playlist. With
//! `--resolve` it also asks the stream resolver for the first result's audio
//! stream. It exits
//! with a failure if any step fails or the search finds nothing, so the
//! "playback broke" runbook and the daily canary can use it.

use std::process::ExitCode;
use std::sync::Arc;

use azmusic_model::{Item, SearchFilter, SearchQuery};
use azmusic_provider::{LibrarySection, Playback, Provider, ProviderError};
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
    let songs = SearchQuery {
        text: text.clone(),
        filter: Some(SearchFilter::Tracks),
    };
    let results = match provider.search(&songs).await {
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

    if let Err(error) = pages(&provider, &text).await {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }

    if resolve {
        match provider
            .playback(&first.id, &azmusic_provider::ResolveOptions::default())
            .await
        {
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

/// Searches for everything at once and opens one page of each kind found.
async fn pages(provider: &YtMusicProvider, text: &str) -> Result<(), String> {
    let results = provider
        .search(&SearchQuery::new(text))
        .await
        .map_err(|error| format!("the search for everything failed: {error}"))?;
    let found: Vec<&Item> = results
        .top
        .iter()
        .chain(results.shelves.iter().flat_map(|shelf| &shelf.items))
        .collect();
    let count = |kind: fn(&Item) -> bool| found.iter().filter(|item| kind(item)).count();
    println!(
        "everything for {text:?}: {} songs, {} albums, {} artists, {} playlists",
        count(|item| matches!(item, Item::Track(_))),
        count(|item| matches!(item, Item::Album(_))),
        count(|item| matches!(item, Item::Artist(_))),
        count(|item| matches!(item, Item::Playlist(_))),
    );
    if found.is_empty() {
        return Err("the search for everything found nothing".into());
    }

    if let Some(Item::Album(album)) = found.iter().find(|item| matches!(item, Item::Album(_))) {
        let (album, tracks) = provider
            .album(&album.id)
            .await
            .map_err(|error| format!("opening album {} failed: {error}", album.id))?;
        println!(
            "album {}: {} ({}), {} tracks",
            album.id,
            album.title,
            album
                .year
                .map_or_else(|| "no year".into(), |year| year.to_string()),
            tracks.len()
        );
        if tracks.is_empty() {
            return Err(format!("album {} has no tracks", album.id));
        }
    }
    if let Some(Item::Artist(artist)) = found.iter().find(|item| matches!(item, Item::Artist(_))) {
        let (artist, page) = provider
            .artist(&artist.id)
            .await
            .map_err(|error| format!("opening artist {} failed: {error}", artist.id))?;
        let shelves: Vec<_> = page
            .shelves
            .iter()
            .map(|shelf| format!("{} ({})", shelf.title, shelf.items.len()))
            .collect();
        println!(
            "artist {}: {}: {}",
            artist.id,
            artist.name,
            shelves.join(", ")
        );
        if page.shelves.is_empty() {
            return Err(format!("artist {} has an empty page", artist.id));
        }
    }
    if let Some(Item::Playlist(playlist)) =
        found.iter().find(|item| matches!(item, Item::Playlist(_)))
    {
        let (playlist, tracks) = provider
            .playlist(&playlist.id)
            .await
            .map_err(|error| format!("opening playlist {} failed: {error}", playlist.id))?;
        println!(
            "playlist {}: {} by {}, {} tracks",
            playlist.id,
            playlist.title,
            playlist.owner.as_deref().unwrap_or("nobody named"),
            tracks.len()
        );
        if tracks.is_empty() {
            return Err(format!("playlist {} has no tracks", playlist.id));
        }
    }
    landing(provider).await
}

/// A playlist of more than a hundred songs, to see the rest being fetched.
/// If it is ever deleted, any long public playlist will do.
const LONG_PLAYLIST: &str = "ytmusic:PLFgquLnL59alCl_2TQvOiD5Vgm1hCaGSI";

/// Opens the home and explore pages and a long playlist, and asks what
/// needs an account for it, all signed out.
async fn landing(provider: &YtMusicProvider) -> Result<(), String> {
    for (name, page) in [
        ("home", provider.home().await),
        ("explore", provider.explore().await),
    ] {
        let page = page.map_err(|error| format!("opening {name} failed: {error}"))?;
        let shelves: Vec<_> = page
            .shelves
            .iter()
            .map(|shelf| format!("{} ({})", shelf.title, shelf.items.len()))
            .collect();
        println!("{name}: {}", shelves.join(", "));
        if page.shelves.is_empty() {
            return Err(format!("{name} is empty"));
        }
    }

    let long = LONG_PLAYLIST.parse().map_err(|_| "a bad playlist id")?;
    let (playlist, tracks) = provider
        .playlist(&long)
        .await
        .map_err(|error| format!("opening the long playlist failed: {error}"))?;
    println!("long playlist {}: {} tracks", playlist.title, tracks.len());
    if tracks.len() <= 100 {
        return Err("only the first page of the long playlist was read".into());
    }

    println!("signed in: {:?}", provider.auth_state().await);
    match provider.library(LibrarySection::Playlists).await {
        Err(ProviderError::AuthRequired) => println!("library: needs an account, as it should"),
        other => return Err(format!("the library signed out answered {other:?}")),
    }
    Ok(())
}
