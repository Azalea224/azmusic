// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The provider against a real server, by hand.
//!
//! Nothing here runs unless it is asked to, and it asks for three
//! variables:
//!
//! ```bash
//! AZMUSIC_TRY_SUBSONIC_URL=http://127.0.0.1:4533 \
//! AZMUSIC_TRY_SUBSONIC_USER=robin AZMUSIC_TRY_SUBSONIC_PASSWORD=... \
//! cargo test -p azmusic-provider-subsonic --test real_server -- --ignored --nocapture
//! ```
//!
//! It is meant for a throwaway server with a few made-up songs on it: it
//! stars a song and takes the star back, counts a play, and makes and
//! deletes a playlist. `AZMUSIC_TRY_SUBSONIC_SONG` is what it looks for, a
//! word in the title of one of the songs ("Kelp" if it is not set). With
//! ffprobe and mpv installed it plays the song for two seconds, with no
//! sound. It prints a line for every call, and nothing of the sign-in.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use azmusic_model::{
    Artwork, Item, LikeStatus, LyricsBody, PlaylistId, SearchFilter, SearchQuery, Shelf, Track,
    TrackId,
};
use azmusic_provider::{
    AudioQuality, AuthState, Credentials, LibrarySection, MemorySecrets, NewPlaylist, Playback,
    PlaylistPrivacy, Provider, ProviderError, ResolveOptions, SaveTarget, SecretStore,
    StreamDescriptor,
};
use azmusic_provider_subsonic::{PROVIDER_ID, SubsonicProvider};

/// A folder that goes with the test.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let name = format!("azmusic-subsonic-real-{}", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::create_dir_all(path.join("saved")).expect("a scratch folder");
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// What came of each call.
#[derive(Default)]
struct Table {
    failed: usize,
}

impl Table {
    /// Notes a call: `Ok` with what it gave, or what was wrong with it.
    fn note(&mut self, call: &str, came: Result<String, String>) {
        let (how, words) = match came {
            Ok(words) => ("worked", words),
            Err(words) => {
                self.failed += 1;
                ("FAILED", words)
            }
        };
        println!("| {call:<34} | {how} | {words}");
    }

    /// Notes a call and gives back what it gave.
    fn of<T>(
        &mut self,
        call: &str,
        came: Result<T, ProviderError>,
        about: impl FnOnce(&T) -> Result<String, String>,
    ) -> Option<T> {
        match came {
            Ok(value) => {
                self.note(call, about(&value));
                Some(value)
            }
            Err(error) => {
                self.note(call, Err(error.to_string()));
                None
            }
        }
    }
}

fn want(holds: bool, words: String) -> Result<String, String> {
    if holds { Ok(words) } else { Err(words) }
}

fn variable(name: &str) -> String {
    let name = format!("AZMUSIC_TRY_SUBSONIC_{name}");
    std::env::var(&name).unwrap_or_else(|_| panic!("{name} is not set"))
}

fn name_of(item: &Item) -> String {
    match item {
        Item::Track(track) => track.title.clone(),
        Item::Album(album) => format!("{} ({:?})", album.title, album.year),
        Item::Artist(artist) => artist.name.clone(),
        Item::Playlist(list) => list.title.clone(),
        _ => "something else".into(),
    }
}

fn names(items: &[Item]) -> String {
    let some: Vec<String> = items.iter().take(4).map(name_of).collect();
    format!("{}: {}", items.len(), some.join(", "))
}

fn shelves(shelves: &[Shelf]) -> String {
    let all: Vec<String> = shelves
        .iter()
        .map(|shelf| format!("{} {}", shelf.title, names(&shelf.items)))
        .collect();
    all.join(" / ")
}

fn titles(tracks: &[Track]) -> String {
    let all: Vec<&str> = tracks.iter().map(|track| track.title.as_str()).collect();
    format!("{}: {}", all.len(), all.join(", "))
}

/// Whether a cover is a file with a picture in it.
fn cover(artwork: &Artwork) -> Result<String, String> {
    let address = &artwork.best_for(96).ok_or("no cover")?.url;
    let path = url::Url::parse(address)
        .ok()
        .and_then(|url| url.to_file_path().ok())
        .ok_or("not the address of a file")?;
    let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
    let is_picture = [&b"\xff\xd8\xff"[..], b"\x89PNG", b"RIFF"]
        .iter()
        .any(|start| bytes.starts_with(start))
        || bytes.get(4..12) == Some(b"ftypavif");
    want(is_picture, format!("a picture of {} bytes", bytes.len()))
}

/// What ffprobe takes a file for.
fn probed(path: &Path) -> Result<String, String> {
    let output = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "a:0", "-of", "csv=p=0"])
        .args(["-show_entries", "stream=codec_name:format=duration"])
        .arg(path)
        .output();
    let Ok(output) = output else {
        return Ok("(there is no ffprobe to look at it)".into());
    };
    let said = String::from_utf8_lossy(&output.stdout).replace('\n', " ");
    want(!said.trim().is_empty(), said.trim().to_owned())
}

/// Fetches a stream and plays two seconds of it. mpv is handed the address
/// on its standard input: it has the sign-in in it.
async fn listen(stream: &StreamDescriptor, scratch: &Path) -> Result<String, String> {
    let response = reqwest::get(&stream.url)
        .await
        .map_err(|_| "the stream could not be opened")?;
    let status = response.status();
    let ranges = response.headers().contains_key("accept-ranges");
    let kind = response
        .headers()
        .get("content-type")
        .and_then(|kind| kind.to_str().ok())
        .unwrap_or("no kind")
        .to_owned();
    let bytes = response.bytes().await.map_err(|_| "it broke off")?;
    let file = scratch.join("stream");
    std::fs::write(&file, &bytes).map_err(|error| error.to_string())?;
    let mut words = format!("{status} {kind} {} bytes ranges={ranges}", bytes.len());
    if !status.is_success() {
        return Err(words);
    }
    words += &format!(", {}", probed(&file).map_err(|_| "not sound".to_owned())?);

    let mpv = Command::new("mpv")
        .args(["--no-config", "--ao=null", "--no-video", "--length=2"])
        .args(["--really-quiet", "--playlist=-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut mpv) = mpv else {
        return Ok(words + ", no mpv to play it");
    };
    if let Some(mut input) = mpv.stdin.take() {
        writeln!(input, "{}", stream.url).map_err(|error| error.to_string())?;
    }
    let ended = mpv.wait().map_err(|error| error.to_string())?;
    want(ended.success(), format!("{words}, mpv {ended}"))
}

fn track_id(track: &Track) -> TrackId {
    track.id.clone()
}

#[tokio::test]
#[ignore = "needs a server: see the top of the file"]
#[allow(clippy::too_many_lines)]
async fn everything_it_offers_works_on_a_real_server() {
    let (address, user) = (variable("URL"), variable("USER"));
    let word = std::env::var("AZMUSIC_TRY_SUBSONIC_SONG").unwrap_or_else(|_| "Kelp".into());
    let given = |password: String| Credentials::Server {
        address: address.clone(),
        username: user.clone(),
        password,
    };
    let scratch = Scratch::new();
    let secrets = Arc::new(MemorySecrets::new());
    let provider =
        SubsonicProvider::new(secrets.clone(), Some(scratch.0.join("cache"))).expect("a provider");
    let mut table = Table::default();

    // Signing in.
    let wrong = provider.sign_in(given("certainly not it".into())).await;
    let refused = match wrong {
        Err(error) if error.to_string().contains("user name and password") => Ok(error.to_string()),
        Err(error) => Err(error.to_string()),
        Ok(_) => Err("it was let in".into()),
    };
    table.note("sign_in, wrong password", refused);
    let account = provider.sign_in(given(variable("PASSWORD"))).await;
    let account = table.of("sign_in", account, |account| Ok(account.name.clone()));
    assert!(account.is_some(), "without that there is no more to try");
    let next = SubsonicProvider::new(secrets.clone(), None).expect("a provider");
    let state = next.auth_state().await;
    let signed_in = matches!(state, AuthState::SignedIn(_));
    table.note(
        "auth_state, in the next run",
        want(signed_in, String::new()),
    );

    // Finding things.
    let found = provider.search(&SearchQuery::new(word.clone())).await;
    let found = table.of("search", found, |found| Ok(shelves(&found.shelves)));
    let track = found
        .as_ref()
        .and_then(|found| found.tracks().next().cloned())
        .expect("without a song there is no more to try");
    let id = track_id(&track);
    println!("  the song: {track:?}");
    table.note("a cover", cover(&track.artwork));
    let (album_id, artist_id) = (
        track.album.as_ref().and_then(|album| album.id.clone()),
        track.artists.first().and_then(|artist| artist.id.clone()),
    );
    let album_title = track.album.as_ref().map(|album| album.title.clone());
    let artist_name = track.artists.first().map(|artist| artist.name.clone());
    for (filter, text) in [
        (SearchFilter::Tracks, Some(word)),
        (SearchFilter::Albums, album_title),
        (SearchFilter::Artists, artist_name),
    ] {
        let query = SearchQuery {
            text: text.unwrap_or_default(),
            filter: Some(filter),
        };
        let found = provider.search(&query).await;
        table.of(&format!("search, {filter:?}"), found, |found| {
            want(found.shelves.len() == 1, shelves(&found.shelves))
        });
    }
    let one = provider.track(&id).await;
    table.of("track", one, |one| want(one.id == id, one.title.clone()));
    match album_id {
        Some(album) => {
            let opened = provider.album(&album).await;
            table.of("album", opened, |(album, tracks)| {
                let words = format!("{} {:?} {}", album.title, album.year, titles(tracks));
                want(tracks.iter().any(|one| one.id == id), words)
            });
        }
        None => table.note("album", Err("the song names none".into())),
    }
    match artist_id {
        Some(artist) => {
            let opened = provider.artist(&artist).await;
            table.of("artist", opened, |(artist, page)| {
                let words = format!("{}: {}", artist.name, shelves(&page.shelves));
                want(!page.shelves.is_empty(), words)
            });
        }
        None => table.note("artist", Err("the song names none".into())),
    }

    // The library, with a star and a play in it.
    let rated = provider.rate(&id, LikeStatus::Liked).await;
    table.of("rate, liked", rated, |()| Ok(String::new()));
    let liked = provider.track(&id).await;
    table.of("track, once liked", liked, |one| {
        want(one.like == LikeStatus::Liked, format!("{:?}", one.like))
    });
    for section in [
        LibrarySection::Liked,
        LibrarySection::Tracks,
        LibrarySection::Albums,
        LibrarySection::Artists,
        LibrarySection::Playlists,
    ] {
        let items = provider.library(section).await;
        table.of(&format!("library, {section:?}"), items, |items| {
            let may_be_empty = section == LibrarySection::Playlists;
            want(may_be_empty || !items.is_empty(), names(items))
        });
    }
    let rated = provider.rate(&id, LikeStatus::Indifferent).await;
    table.of("rate, no longer liked", rated, |()| Ok(String::new()));
    let left = provider.library(LibrarySection::Liked).await;
    table.of("library, Liked, once taken back", left, |items| {
        let gone = !items
            .iter()
            .any(|item| item.track().is_some_and(|one| one.id == id));
        want(gone, names(items))
    });
    let told = provider.report_played(&id).await;
    table.of("report_played", told, |()| Ok(String::new()));
    let home = provider.home().await;
    table.of("home", home, |home| {
        let played = home.shelves.iter().any(|s| s.title == "Recently played");
        want(played, shelves(&home.shelves))
    });

    // Playlists.
    try_playlists(&provider, &mut table, &track).await;

    // What goes with a song.
    let lyrics = provider.lyrics(&id).await;
    table.of("lyrics", lyrics, |lyrics| {
        Ok(match lyrics.as_ref().map(|lyrics| &lyrics.body) {
            None => "none".into(),
            Some(LyricsBody::Synced(lines)) => format!("{} timed lines", lines.len()),
            Some(LyricsBody::Plain(text)) => format!("{text:?}"),
        })
    });
    let radio = provider.radio(&id).await;
    table.of("radio", radio, |tracks| Ok(titles(tracks)));

    // The sound.
    for quality in [AudioQuality::High, AudioQuality::Low] {
        let options = ResolveOptions {
            quality,
            ..ResolveOptions::default()
        };
        let call = format!("playback, {quality:?}");
        match provider.playback(&id, &options).await {
            Ok(Playback::Stream(stream)) => {
                table.note(&call, listen(&stream, &scratch.0).await);
            }
            Ok(_) => table.note(&call, Err("no stream".into())),
            Err(error) => table.note(&call, Err(error.to_string())),
        }
    }
    let folder = scratch.0.join("saved");
    let target = SaveTarget::new(&folder, "s1").expect("a target");
    let saved = provider
        .save(&track, &target, &ResolveOptions::default())
        .await;
    if let Some(saved) = table.of("save", saved, |saved| {
        let size = std::fs::metadata(&saved.audio).map_or(0, |about| about.len());
        let name = saved.audio.file_name().unwrap_or_default().display();
        let cover = saved.cover.is_some();
        let words = format!("{name} {size} bytes, cover {cover}, note {:?}", saved.note);
        want(target.holds(&saved.audio) && size > 0, words)
    }) {
        table.note("save, what it is", probed(&saved.audio));
        if let Ok(original) = std::env::var("AZMUSIC_TRY_SUBSONIC_ORIGINAL") {
            let same = std::fs::read(original).ok() == std::fs::read(&saved.audio).ok();
            table.note("save, is the original", want(same, String::new()));
        }
        let gone = !target.scratch().exists();
        table.note("save, nothing left over", want(gone, String::new()));
    }

    let out = provider.sign_out().await;
    table.of("sign_out", out, |()| Ok(String::new()));
    let kept = secrets.load(PROVIDER_ID).await;
    let forgotten = provider.auth_state().await == AuthState::SignedOut && kept == Ok(None);
    table.note("sign_out, nothing is kept", want(forgotten, String::new()));
    assert_eq!(table.failed, 0, "some calls failed: see the table");
}

/// Makes a playlist, changes it in every way there is and deletes it.
async fn try_playlists(provider: &SubsonicProvider, table: &mut Table, track: &Track) {
    let id = track_id(track);
    let songs = provider.library(LibrarySection::Tracks).await;
    let others: Vec<TrackId> = songs
        .unwrap_or_default()
        .iter()
        .filter_map(|item| item.track().map(track_id))
        .filter(|other| *other != id)
        .take(2)
        .collect();
    let new = NewPlaylist {
        title: "A made-up list & more".into(),
        description: "Words".into(),
        privacy: PlaylistPrivacy::Private,
        tracks: vec![id.clone()],
    };
    let made = provider.playlist_create(&new).await;
    let Some(made) = table.of("playlist_create", made, |made| Ok(made.title.clone())) else {
        return;
    };
    // Some servers count the seconds and not the changes.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    // The songs that are on it, in order.
    let look = async |table: &mut Table, call: &str, list: &PlaylistId, wanted: &[&TrackId]| {
        let opened = provider.playlist(list).await;
        table.of(call, opened, |(list, tracks)| {
            let there: Vec<&TrackId> = tracks.iter().map(|one| &one.id).collect();
            let words = format!(
                "{:?} of {:?}, may be edited: {}, {}",
                list.title,
                list.owner,
                list.editable,
                titles(tracks)
            );
            want(there == wanted && list.editable, words)
        });
    };
    look(table, "playlist, as made", &made.id, &[&id]).await;
    let added = provider.playlist_add(&made.id, &others).await;
    table.of("playlist_add", added, |()| Ok(String::new()));
    let all: Vec<&TrackId> = std::iter::once(&id).chain(&others).collect();
    look(table, "playlist, with more on it", &made.id, &all).await;
    let removed = provider
        .playlist_remove(&made.id, std::slice::from_ref(&id))
        .await;
    table.of("playlist_remove", removed, |()| Ok(String::new()));
    look(table, "playlist, with less on it", &made.id, &all[1..]).await;
    let edited = provider
        .playlist_edit(&made.id, Some("Renamed"), Some("Other words"))
        .await;
    table.of("playlist_edit", edited, |()| Ok(String::new()));
    let listed = provider.library(LibrarySection::Playlists).await;
    table.of("library, Playlists, once renamed", listed, |items| {
        let named = items.iter().any(|item| name_of(item) == "Renamed");
        want(named, names(items))
    });
    let found = SearchQuery {
        text: "renam".into(),
        filter: Some(SearchFilter::Playlists),
    };
    let found = provider.search(&found).await;
    table.of("search, Playlists", found, |found| {
        want(found.shelves.len() == 1, shelves(&found.shelves))
    });
    let deleted = provider.playlist_delete(&made.id).await;
    table.of("playlist_delete", deleted, |()| Ok(String::new()));
    let listed = provider.library(LibrarySection::Playlists).await;
    table.of("library, Playlists, once deleted", listed, |items| {
        want(!items.iter().any(|i| name_of(i) == "Renamed"), names(items))
    });
}
