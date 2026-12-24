// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Shows what the Local files provider makes of real folders.
//!
//! ```sh
//! cargo run -p azmusic-provider-local --example scan -- ~/Music
//! cargo run -p azmusic-provider-local --example scan -- --cache /tmp/scan ~/Music
//! ```
//!
//! It prints the albums and their tracks with the address each plays from,
//! the tracks on no album, and how the scan went. The folders are only
//! read; with `--cache` the index and the covers are kept in that folder,
//! and a second run shows how much is not read again.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use azmusic_model::{Item, Track};
use azmusic_provider::{LibrarySection, Playback, Provider, ProviderError, ResolveOptions};
use azmusic_provider_local::LocalFiles;

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let mut cache = None;
    let mut folders = Vec::new();
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--cache" {
            cache = args.next().map(PathBuf::from);
        } else {
            folders.push(PathBuf::from(arg));
        }
    }
    if folders.is_empty() {
        eprintln!("usage: scan [--cache FOLDER] FOLDER...");
        return ExitCode::FAILURE;
    }
    let started = Instant::now();
    let local = LocalFiles::new(cache);
    local.set_folders(folders);
    let status = local.scan_finished().await;
    let took = started.elapsed();
    if let Err(error) = show(&local).await {
        eprintln!("failed: {error}");
        return ExitCode::FAILURE;
    }
    println!("\n{status:#?}\nin {took:?}");
    ExitCode::SUCCESS
}

async fn show(local: &LocalFiles) -> Result<(), ProviderError> {
    for item in local.library(LibrarySection::Albums).await? {
        let Item::Album(album) = item else { continue };
        let (album, tracks) = local.album(&album.id).await?;
        let by: Vec<&str> = album.artists.iter().map(|a| a.name.as_str()).collect();
        println!("{} / {} ({:?})", by.join(", "), album.title, album.year);
        for picture in &album.artwork.0 {
            println!("  picture {}", picture.url);
        }
        for track in &tracks {
            show_track(local, track).await?;
        }
    }
    println!("On no album:");
    for item in local.library(LibrarySection::Tracks).await? {
        if let Some(track) = item.track().filter(|track| track.album.is_none()) {
            show_track(local, track).await?;
        }
    }
    Ok(())
}

async fn show_track(local: &LocalFiles, track: &Track) -> Result<(), ProviderError> {
    let options = ResolveOptions::default();
    let Playback::Stream(stream) = local.playback(&track.id, &options).await? else {
        return Ok(());
    };
    println!(
        "  {} / {} {:?} {:?} kbit/s\n    {}",
        track.artist_line(),
        track.title,
        track.duration,
        stream.bitrate_kbps,
        stream.url
    );
    Ok(())
}
