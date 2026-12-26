// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tests of the folder saved songs are kept in and of the source that
//! shows it. Each has a folder of its own under the system's temporary
//! one; none goes near where a real azmusic keeps its songs.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use azmusic_model::{
    AlbumRef, ArtistRef, Artwork, Item, LikeStatus, PlaylistId, SearchFilter, SearchQuery,
    Thumbnail, Track, TrackId,
};
use azmusic_provider::testkit::check_trackless;
use azmusic_provider::{
    Capability, LibrarySection, NewPlaylist, PlaylistPrivacy, Provider, ProviderError,
    ResolveOptions, SavedFile,
};

use super::names::stem_of;
use super::source::OfflineSource;
use super::store::{Audio, OpenError, Refused, Store};
use super::{OFFLINE_SOURCE, OfflineUsage};

/// A folder of a test's own, gone when the test is.
pub(crate) struct Scratch(PathBuf);

impl Scratch {
    pub(crate) fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("azmusic-offline-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        Self(path)
    }

    /// The folder the library is kept in.
    pub(crate) fn folder(&self) -> PathBuf {
        self.0.join("offline")
    }

    pub(crate) fn files(&self) -> PathBuf {
        self.folder().join("files")
    }

    pub(crate) fn index(&self) -> PathBuf {
        self.folder().join("library.json")
    }

    fn open(&self) -> Store {
        let opened = Store::open(&self.folder()).expect("the folder opens");
        assert_eq!(opened.put_aside, None);
        opened.store
    }

    /// The names of what is in `files/`, sorted.
    pub(crate) fn names(&self) -> Vec<String> {
        names_in(&self.files())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn names_in(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder)
        .expect("lists")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .into_string()
                .expect("text")
        })
        .collect();
    names.sort();
    names
}

fn track(id: &str, artist: &str, title: &str) -> Track {
    Track {
        id: id.parse().expect("a valid id"),
        title: title.to_owned(),
        artists: vec![ArtistRef {
            id: None,
            name: artist.to_owned(),
        }],
        album: Some(AlbumRef {
            id: None,
            title: format!("{title} (the album)"),
        }),
        duration: Some(Duration::from_secs(200)),
        artwork: Artwork(vec![Thumbnail {
            url: format!("https://covers.invalid/{title}.jpg"),
            width: Some(60),
            height: Some(60),
        }]),
        explicit: false,
        like: LikeStatus::Indifferent,
    }
}

/// Saves a track as a provider that does as it is told would: audio and
/// a cover under the plain name, then handed to the store.
fn save(store: &Store, track: &Track) -> Result<bool, Refused> {
    let target = store.target(&track.id).expect("a target");
    let file = SavedFile {
        audio: target.audio("wav").expect("a name"),
        cover: target.cover("png"),
        note: None,
    };
    fs::write(&file.audio, b"sound").expect("writes");
    fs::write(file.cover.as_ref().expect("a name"), b"picture").expect("writes");
    store.take_in(track.clone(), &target, &file)
}

fn ids(tracks: &[Track]) -> Vec<String> {
    tracks.iter().map(|track| track.id.to_string()).collect()
}

fn ids_of(ids: &[TrackId]) -> Vec<String> {
    ids.iter().map(ToString::to_string).collect()
}

fn id(text: &str) -> TrackId {
    text.parse().expect("a valid id")
}

/// The one address a track's artwork has.
fn art(track: &Track) -> &str {
    &track.artwork.0[0].url
}

#[test]
fn what_is_saved_and_the_playlists_are_there_when_the_folder_is_opened_again() {
    let scratch = Scratch::new("round-trip");
    let (first, second) = (
        track("fake:a", "Nadia Rowe", "Paper Lanterns"),
        track("local:b", "Koji Arai", "Low Tide"),
    );
    let playlist = {
        let store = scratch.open();
        assert_eq!(save(&store, &first), Ok(true), "the first thing it holds");
        assert_eq!(save(&store, &second), Ok(false));
        let (playlist, first_thing) = store
            .create_playlist("  For the train ", vec![second.clone(), first.clone()])
            .unwrap();
        assert!(!first_thing);
        playlist
    };
    assert_eq!(playlist.title, "For the train");

    let store = scratch.open();
    assert_eq!(ids(&store.saved_tracks()), ["local:b", "fake:a"]);
    assert_eq!(
        store.usage(),
        OfflineUsage {
            songs: 2,
            bytes: 24
        }
    );
    assert!(store.is_saved(&first.id));
    let (again, tracks) = store.playlist(&playlist.id).unwrap();
    assert_eq!(again, playlist);
    assert_eq!(ids(&tracks), ["local:b", "fake:a"]);
    assert_eq!(store.playlists(), [playlist]);
    // Kept as it was when it was saved, but for the cover, which is the
    // saved one.
    let kept = store.known(&first.id).unwrap();
    assert_eq!(kept, first);
    // The files have names a person can read, and the plain name in
    // them.
    let stem = stem_of(&first.id);
    assert!(
        scratch
            .names()
            .contains(&format!("Nadia Rowe - Paper Lanterns [{stem}].wav"))
    );
    assert!(
        scratch
            .names()
            .contains(&format!("Nadia Rowe - Paper Lanterns [{stem}].cover.png"))
    );
    assert_eq!(scratch.names().len(), 4);
}

#[test]
fn a_saved_track_is_listed_with_its_saved_cover_and_the_old_one_when_that_has_gone() {
    let scratch = Scratch::new("covers");
    let song = track("fake:a", "Nadia Rowe", "Paper Lanterns");
    {
        let store = scratch.open();
        save(&store, &song).unwrap();
        let listed = &store.saved_tracks()[0];
        assert!(art(listed).starts_with("file:///"), "{}", art(listed));
        assert!(art(listed).ends_with(".cover.png"));
        // A playlist shows the cover of its first saved song.
        let (playlist, _) = store.create_playlist("One", vec![song.clone()]).unwrap();
        assert_eq!(playlist.artwork, listed.artwork);
        assert_eq!(playlist.track_count, Some(1));
        assert!(playlist.editable);
        assert_eq!(playlist.owner, None);
    }
    let cover = scratch
        .names()
        .into_iter()
        .find(|name| name.ends_with(".cover.png"))
        .unwrap();
    fs::remove_file(scratch.files().join(cover)).unwrap();
    let store = scratch.open();
    let listed = &store.saved_tracks()[0];
    assert_eq!(art(listed), "https://covers.invalid/Paper Lanterns.jpg");
    assert_eq!(store.usage().bytes, 5, "the audio alone");
}

#[test]
fn a_list_that_cannot_be_read_is_put_aside_and_no_song_is_removed() {
    let scratch = Scratch::new("broken");
    let song = track("fake:a", "Nadia Rowe", "Paper Lanterns");
    save(&scratch.open(), &song).unwrap();
    let before = scratch.names();

    for (round, broken) in [
        ("library.json.unreadable", "{ this is not json"),
        // One of a version this build does not know is not guessed at.
        (
            "library.json.unreadable.1",
            r#"{"version": 2, "saved": []}"#,
        ),
    ] {
        fs::write(scratch.index(), broken).unwrap();
        let opened = Store::open(&scratch.folder()).unwrap();
        let aside = scratch.folder().join(round);
        assert_eq!(opened.put_aside.as_deref(), Some(aside.as_path()));
        assert_eq!(fs::read_to_string(&aside).unwrap(), broken);
        assert_eq!(opened.store.usage(), OfflineUsage::default());
        assert!(opened.store.playlists().is_empty());
        // The songs the list was about are files like any other, and
        // stay.
        assert_eq!(scratch.names(), before);
        // It goes on from nothing, and what it saves is kept.
        let other = track("fake:b", "Koji Arai", "Low Tide");
        assert_eq!(save(&opened.store, &other), Ok(true));
        opened.store.forget(std::slice::from_ref(&other.id));
    }
}

/// An index as this build writes it, with one saved track whose audio
/// and cover are called this.
fn index_naming(song: &Track, audio: &str, cover: Option<&str>) -> String {
    serde_json::json!({
        "version": 1,
        "saved": [{
            "track": song,
            "audio": audio,
            "cover": cover,
            "bytes": 5,
            "saved_at": 1,
        }],
        "playlists": [],
    })
    .to_string()
}

#[test]
fn a_name_in_the_list_that_leaves_the_folder_is_never_opened_or_removed() {
    let scratch = Scratch::new("names");
    let song = track("fake:a", "Nadia Rowe", "Paper Lanterns");
    let other = track("fake:b", "Koji Arai", "Low Tide");
    let stem = stem_of(&song.id);
    drop(scratch.open());
    // Files a list that was tampered with might point at: one beside the
    // folder, and another track's.
    let outside = scratch.folder().join("outside.wav");
    fs::write(&outside, b"not azmusic's").unwrap();
    let others = format!("{}.wav", stem_of(&other.id));
    let hidden = format!(".{stem}.wav");
    for name in [
        "../outside.wav".to_owned(),
        outside.to_str().unwrap().to_owned(),
        format!("x/../../outside [{stem}].wav"),
        format!("../outside [{stem}].wav"),
        others.clone(),
        hidden.clone(),
        format!("{stem}.wav\0"),
        stem.clone(),
        String::new(),
        ".".to_owned(),
        "..".to_owned(),
    ] {
        fs::write(scratch.files().join(&others), b"sound").unwrap();
        fs::write(scratch.files().join(&hidden), b"sound").unwrap();
        fs::write(scratch.index(), index_naming(&song, &name, None)).unwrap();
        let store = scratch.open();
        assert!(!store.is_saved(&song.id), "{name:?} was believed");
        assert_eq!(store.audio(&song.id), Audio::No);
        assert!(store.forget(std::slice::from_ref(&song.id)).is_empty());
        assert_eq!(fs::read(&outside).unwrap(), b"not azmusic's", "{name:?}");
        // The hidden file is nothing azmusic made: it stays.
        assert!(scratch.files().join(&hidden).exists(), "{name:?}");
    }

    // A cover's name is held to the same, and costs the song only its
    // cover.
    fs::write(scratch.files().join(format!("{stem}.wav")), b"sound").unwrap();
    let named = index_naming(&song, &format!("{stem}.wav"), Some("../outside.wav"));
    fs::write(scratch.index(), named).unwrap();
    let store = scratch.open();
    assert!(store.is_saved(&song.id));
    assert_eq!(art(&store.saved_tracks()[0]), art(&song));
    assert_eq!(store.forget(std::slice::from_ref(&song.id)), [song.id]);
    assert_eq!(fs::read(&outside).unwrap(), b"not azmusic's");
}

#[test]
fn opening_clears_away_unfinished_saves_and_leaves_everything_else() {
    let scratch = Scratch::new("sweep");
    let song = track("fake:a", "Nadia Rowe", "Paper Lanterns");
    let kept_plain = track("fake:b", "Koji Arai", "Low Tide");
    {
        let store = scratch.open();
        save(&store, &song).unwrap();
    }
    let saved = scratch.names();
    // A song whose file kept the plain name, as when it could not be
    // given the readable one.
    let plain = format!("{}.wav", stem_of(&kept_plain.id));
    fs::write(scratch.files().join(&plain), b"sound").unwrap();
    let mut index: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(scratch.index()).unwrap()).unwrap();
    index["saved"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "track": kept_plain, "audio": plain, "bytes": 5, "saved_at": 2,
        }));
    fs::write(scratch.index(), index.to_string()).unwrap();

    // What a save that was cut short leaves.
    let unfinished = stem_of(&id("fake:c"));
    fs::write(scratch.files().join(format!("{unfinished}.part")), b"half").unwrap();
    fs::write(scratch.files().join(format!("{unfinished}.webm")), b"half").unwrap();
    fs::write(
        scratch.files().join(format!("{unfinished}.cover.jpg")),
        b"half",
    )
    .unwrap();
    fs::create_dir(scratch.files().join(format!("{unfinished}.part.d"))).unwrap();
    fs::write(
        scratch.files().join(format!("{unfinished}.part.d/a")),
        b"half",
    )
    .unwrap();
    // And what azmusic cannot account for.
    let strangers = [
        "notes.txt".to_owned(),
        format!("Someone - A Song [{unfinished}].mp3"),
        ".hidden".to_owned(),
        "abc.part".to_owned(),
    ];
    for name in &strangers {
        fs::write(scratch.files().join(name), b"someone's").unwrap();
    }

    let store = scratch.open();
    let mut expected: Vec<String> = saved.into_iter().chain([plain]).chain(strangers).collect();
    expected.sort();
    assert_eq!(scratch.names(), expected);
    assert_eq!(ids(&store.saved_tracks()), ["fake:b", "fake:a"]);
}

#[test]
fn a_saved_track_whose_file_has_gone_is_forgotten_when_the_folder_is_opened() {
    let scratch = Scratch::new("gone-at-open");
    let (gone, stays) = (
        track("fake:a", "Nadia Rowe", "Paper Lanterns"),
        track("fake:b", "Koji Arai", "Low Tide"),
    );
    {
        let store = scratch.open();
        save(&store, &gone).unwrap();
        save(&store, &stays).unwrap();
        store
            .create_playlist("Both", vec![gone.clone(), stays.clone()])
            .unwrap();
    }
    let audio = format!("Nadia Rowe - Paper Lanterns [{}].wav", stem_of(&gone.id));
    fs::remove_file(scratch.files().join(audio)).unwrap();
    {
        let store = scratch.open();
        assert_eq!(ids(&store.saved_tracks()), ["fake:b"]);
        // The playlist still lists it: it plays from its service.
        assert_eq!(ids(&store.all_tracks()), ["fake:b", "fake:a"]);
    }
    // And the mended list was written.
    let index = fs::read_to_string(scratch.index()).unwrap();
    assert_eq!(index.matches("\"saved_at\"").count(), 1);
}

#[test]
fn a_saved_track_that_cannot_be_looked_at_is_not_forgotten() {
    use std::os::unix::fs::PermissionsExt;

    let scratch = Scratch::new("unreadable");
    let song = track("a:1", "Artist", "Kept");
    {
        let store = scratch.open();
        save(&store, &song).expect("saved");
    }
    let before = fs::read(scratch.index()).expect("the list");
    // The folder may not be looked into: a disk that is not there just
    // now, a permission someone took away.
    let closed = |closed: bool| {
        let mode = if closed { 0o000 } else { 0o700 };
        fs::set_permissions(scratch.files(), fs::Permissions::from_mode(mode)).expect("set");
    };
    closed(true);
    if fs::read_dir(scratch.files()).is_ok() {
        // Whoever runs this may read anything: nothing to learn here.
        closed(false);
        return;
    }
    {
        let store = scratch.open();
        assert_eq!(ids(&store.saved_tracks()), ["a:1"], "still saved");
        // Not to be played from here this once, and not forgotten.
        assert_eq!(store.audio(&song.id), Audio::No);
        assert!(store.is_saved(&song.id));
    }
    assert_eq!(fs::read(scratch.index()).expect("the list"), before);
    closed(false);
    // Back again, it plays from its file as before.
    let store = scratch.open();
    assert!(matches!(store.audio(&song.id), Audio::Here(_)));
}

#[test]
fn a_rating_is_kept_with_the_saved_copy_and_in_the_playlists() {
    let scratch = Scratch::new("rated");
    let (saved, listed) = (track("a:1", "Artist", "One"), track("b:2", "Artist", "Two"));
    {
        let store = scratch.open();
        save(&store, &saved).expect("saved");
        store
            .create_playlist("Both", vec![saved.clone(), listed.clone()])
            .expect("made");
        store.set_like(&saved.id, LikeStatus::Liked);
        store.set_like(&listed.id, LikeStatus::Disliked);
        // One the store has never seen changes nothing.
        store.set_like(&id("c:3"), LikeStatus::Liked);
    }
    let store = scratch.open();
    assert_eq!(store.saved_tracks()[0].like, LikeStatus::Liked);
    let playlist = store.playlists().remove(0).id;
    let (_, tracks) = store.playlist(&playlist).expect("the playlist");
    let likes: Vec<LikeStatus> = tracks.iter().map(|track| track.like).collect();
    assert_eq!(likes, [LikeStatus::Liked, LikeStatus::Disliked]);
}

#[test]
fn a_folder_another_azmusic_has_open_is_not_opened() {
    let scratch = Scratch::new("in-use");
    let first = scratch.open();
    assert!(matches!(
        Store::open(&scratch.folder()),
        Err(OpenError::InUse)
    ));
    drop(first);
    scratch.open();
    assert!(matches!(
        Store::open(Path::new("saved/songs")),
        Err(OpenError::Relative)
    ));
}

#[test]
fn what_a_provider_says_it_saved_is_checked_before_it_counts() {
    let scratch = Scratch::new("checked");
    let store = scratch.open();
    let song = track("fake:a", "Nadia Rowe", "Paper Lanterns");
    let target = store.target(&song.id).unwrap();
    let audio = target.audio("wav").unwrap();
    let outside = scratch.folder().join("outside.wav");
    fs::write(&outside, b"sound").unwrap();
    let take = |file: &SavedFile| store.take_in(song.clone(), &target, file);
    let only = |audio: PathBuf| SavedFile {
        audio,
        cover: None,
        note: None,
    };

    // A file that is somewhere else, however it is spelt.
    for elsewhere in [
        outside.clone(),
        scratch.files().join("../outside.wav"),
        scratch.files().join(format!("sub/{}.wav", target.stem)),
        scratch.files().join("another.wav"),
        PathBuf::from(format!("{}.wav", target.stem)),
    ] {
        // Left from the try, to be cleared away.
        fs::write(target.scratch(), b"half").unwrap();
        assert_eq!(take(&only(elsewhere)), Err(Refused::Elsewhere));
        assert!(scratch.names().is_empty());
    }
    // A link under the right name.
    std::os::unix::fs::symlink(&outside, &audio).unwrap();
    assert_eq!(take(&only(audio.clone())), Err(Refused::Elsewhere));
    assert!(scratch.names().is_empty(), "the link is removed");
    assert_eq!(
        fs::read(&outside).unwrap(),
        b"sound",
        "what it led to is not"
    );
    // A folder under the right name.
    fs::create_dir(&audio).unwrap();
    assert_eq!(take(&only(audio.clone())), Err(Refused::Elsewhere));
    // Nothing at all.
    assert_eq!(take(&only(audio.clone())), Err(Refused::Elsewhere));
    // A file with nothing in it, as a download that was cut off at once.
    fs::write(&audio, b"").unwrap();
    assert_eq!(take(&only(audio.clone())), Err(Refused::Empty));
    assert!(scratch.names().is_empty());
    // A cover that is elsewhere spoils the save: the provider is not
    // doing as it was told.
    fs::write(&audio, b"sound").unwrap();
    let with_cover = SavedFile {
        audio: audio.clone(),
        cover: Some(outside.clone()),
        note: None,
    };
    assert_eq!(take(&with_cover), Err(Refused::Elsewhere));
    assert!(scratch.names().is_empty());
    // A target of another folder is not this store's to take from.
    let foreign = azmusic_provider::SaveTarget::new(scratch.folder(), target.stem.clone()).unwrap();
    let there = foreign.audio("wav").unwrap();
    fs::write(&there, b"sound").unwrap();
    assert_eq!(
        store.take_in(song.clone(), &foreign, &only(there)),
        Err(Refused::Elsewhere)
    );
    assert!(!store.is_saved(&song.id));
    assert_eq!(store.usage(), OfflineUsage::default());

    // An empty cover is no cover, and the song is saved without it.
    fs::write(&audio, b"sound").unwrap();
    let cover = target.cover("png").unwrap();
    fs::write(&cover, b"").unwrap();
    fs::write(target.scratch(), b"left over").unwrap();
    let file = SavedFile {
        audio,
        cover: Some(cover),
        note: None,
    };
    assert_eq!(take(&file), Ok(true));
    assert_eq!(
        scratch.names(),
        [format!("Nadia Rowe - Paper Lanterns [{}].wav", target.stem)]
    );
    assert_eq!(art(&store.saved_tracks()[0]), art(&song));
}

#[test]
fn whatever_a_song_is_called_its_files_are_plain_names_in_the_folder() {
    let scratch = Scratch::new("hostile");
    let long = "long ".repeat(100);
    let titles = [
        "../../x",
        "/etc/passwd",
        ".hidden",
        "-rf",
        "bell\u{7}and\nline\0end",
        long.as_str(),
        "",
        "   ",
        "..",
        "שלום עולם \u{202e}gnp.exe",
        "東京の夜 / 夜明け",
        "a [0123456789abcdef0123456789abcdef].cover.png",
        "CON: what? <yes> | \"no\" * \\",
    ];
    let songs: Vec<Track> = titles
        .iter()
        .enumerate()
        .map(|(at, title)| {
            let mut song = track(&format!("fake:t{at}"), "", title);
            // The artist is as little to be trusted as the title.
            if at < 4 {
                song.artists[0].name = format!("../{title}/..");
            }
            song
        })
        .collect();
    {
        let store = scratch.open();
        for song in &songs {
            save(&store, song).unwrap();
        }
    }
    // Nothing was written anywhere but in the folder for files.
    assert_eq!(names_in(&scratch.0), ["offline"]);
    assert_eq!(
        names_in(&scratch.folder()),
        ["files", "library.json", "lock"]
    );
    let names = scratch.names();
    assert_eq!(names.len(), songs.len() * 2);
    for name in &names {
        let path = scratch.files().join(name);
        assert_eq!(path.parent(), Some(scratch.files().as_path()), "{name:?}");
        assert!(path.symlink_metadata().unwrap().is_file(), "{name:?}");
        assert!(!name.starts_with(['.', '-', ' ']), "{name:?}");
        assert!(!name.chars().any(char::is_control), "{name:?}");
        assert!(!name.contains(['/', '\\', '\u{202e}']), "{name:?}");
        assert!(name.len() <= 160, "{name:?} is long");
    }
    // What can be read stays readable.
    assert!(
        names
            .iter()
            .any(|name| name.starts_with("東京の夜 _ 夜明け ["))
    );
    assert!(
        names
            .iter()
            .any(|name| name.starts_with("שלום עולם _gnp.exe ["))
    );
    assert!(names.iter().any(|name| name.starts_with("song [")));

    // Opened again, every one of them is found by its recorded name, and
    // removing them leaves the folder empty.
    let store = scratch.open();
    assert_eq!(store.usage().songs, songs.len());
    for song in &songs {
        assert!(
            matches!(store.audio(&song.id), Audio::Here(_)),
            "{:?}",
            song.title
        );
    }
    let all: Vec<TrackId> = songs.iter().map(|song| song.id.clone()).collect();
    assert_eq!(store.forget(&all).len(), songs.len());
    assert!(scratch.names().is_empty());
}

#[test]
fn a_saved_tracks_audio_is_a_file_address_until_the_file_goes() {
    let scratch = Scratch::new("audio");
    let store = scratch.open();
    let song = track("fake:a", "Nadia Rowe", "Paper Lanterns");
    assert_eq!(store.audio(&song.id), Audio::No);
    save(&store, &song).unwrap();
    let Audio::Here(address) = store.audio(&song.id) else {
        panic!("the file is there");
    };
    let name = format!("Nadia Rowe - Paper Lanterns [{}].wav", stem_of(&song.id));
    let path = url::Url::parse(&address).unwrap().to_file_path().unwrap();
    assert_eq!(path, scratch.files().join(&name));
    assert!(address.starts_with("file:///"));
    assert!(address.contains("Nadia%20Rowe"), "{address}");

    // Removed behind azmusic's back: the save is forgotten, and the
    // cover that is left goes too.
    fs::remove_file(path).unwrap();
    assert_eq!(store.audio(&song.id), Audio::Gone);
    assert!(!store.is_saved(&song.id));
    assert_eq!(store.audio(&song.id), Audio::No);
    assert!(scratch.names().is_empty());
}

#[test]
fn forgetting_a_save_removes_its_files_and_leaves_it_in_its_playlists() {
    let scratch = Scratch::new("forget");
    let store = scratch.open();
    let (first, second) = (
        track("fake:a", "Nadia Rowe", "Paper Lanterns"),
        track("fake:b", "Koji Arai", "Low Tide"),
    );
    save(&store, &first).unwrap();
    save(&store, &second).unwrap();
    let (playlist, _) = store.create_playlist("Both", vec![first.clone()]).unwrap();

    let never = id("fake:never-saved");
    let forgotten = store.forget(&[first.id.clone(), never]);
    assert_eq!(ids_of(&forgotten), ["fake:a"]);
    assert_eq!(ids(&store.saved_tracks()), ["fake:b"]);
    assert_eq!(scratch.names().len(), 2);
    let (_, tracks) = store.playlist(&playlist.id).unwrap();
    assert_eq!(ids(&tracks), ["fake:a"]);
    // Listed with the cover it came with, now that the saved one is
    // gone.
    assert_eq!(art(&tracks[0]), art(&first));
    assert_eq!(store.known(&first.id), Some(first.clone()));

    // Saved again, it takes the place of nothing: there is one of it.
    save(&store, &first).unwrap();
    save(&store, &first).unwrap();
    assert_eq!(ids(&store.saved_tracks()), ["fake:a", "fake:b"]);
    assert_eq!(scratch.names().len(), 4);
}

#[test]
fn playlists_are_made_added_to_renamed_and_deleted() {
    let scratch = Scratch::new("playlists");
    let store = scratch.open();
    let (a, b, c) = (
        track("fake:a", "Nadia Rowe", "Paper Lanterns"),
        track("local:b", "Koji Arai", "Low Tide"),
        track("second:c", "Imre Vass", "Quiet Roads"),
    );
    assert!(matches!(
        store.create_playlist("   ", vec![a.clone()]),
        Err(ProviderError::Other(_))
    ));
    // The first thing the store holds may be a playlist.
    let (first, first_thing) = store
        .create_playlist("Mixed", vec![a.clone(), b.clone(), a.clone()])
        .unwrap();
    assert!(first_thing);
    assert_eq!(first.track_count, Some(2), "each track once");
    assert_eq!(first.id.provider().as_str(), OFFLINE_SOURCE);
    assert_eq!(first.id.raw().len(), 16);
    assert!(first.id.raw().bytes().all(|b| b.is_ascii_hexdigit()));
    let (second, first_thing) = store.create_playlist("Empty", Vec::new()).unwrap();
    assert!(!first_thing);
    assert_ne!(second.id, first.id);
    // The one made last comes first.
    let titles = |store: &Store| -> Vec<String> {
        store
            .playlists()
            .into_iter()
            .map(|list| list.title)
            .collect()
    };
    assert_eq!(titles(&store), ["Empty", "Mixed"]);

    let added = store.add_to_playlist(&first.id, vec![b.clone(), c.clone()]);
    assert_eq!(added.unwrap(), 1, "one of the two was there already");
    assert_eq!(
        ids(&store.playlist(&first.id).unwrap().1),
        ["fake:a", "local:b", "second:c"]
    );
    store
        .remove_from_playlist(&first.id, &[b.id.clone(), id("fake:not-there")])
        .unwrap();
    assert_eq!(
        ids(&store.playlist(&first.id).unwrap().1),
        ["fake:a", "second:c"]
    );
    store.rename_playlist(&first.id, " Travelling ").unwrap();
    assert!(store.rename_playlist(&first.id, "").is_err());
    assert_eq!(titles(&store), ["Empty", "Travelling"]);
    // A song only a playlist lists is known, after the saved ones.
    assert_eq!(ids(&store.all_tracks()), ["fake:a", "second:c"]);
    assert_eq!(store.known(&c.id), Some(c.clone()));
    assert_eq!(store.known(&b.id), None);

    store.delete_playlist(&second.id).unwrap();
    assert_eq!(titles(&store), ["Travelling"]);
    let gone: PlaylistId = "offline:0000000000000000".parse().unwrap();
    for refused in [
        store.delete_playlist(&gone),
        store.rename_playlist(&gone, "x"),
        store.remove_from_playlist(&gone, &[]),
        store.add_to_playlist(&gone, vec![a.clone()]).map(|_| ()),
    ] {
        assert!(
            matches!(refused, Err(ProviderError::NotFound(_))),
            "{refused:?}"
        );
    }
    assert!(store.playlist(&gone).is_none());

    // A playlist of another source in the list is none of the store's.
    drop(store);
    let mut index: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(scratch.index()).unwrap()).unwrap();
    let mut foreign = index["playlists"][0].clone();
    foreign["id"] = "fake:p1".into();
    index["playlists"].as_array_mut().unwrap().push(foreign);
    fs::write(scratch.index(), index.to_string()).unwrap();
    assert_eq!(titles(&scratch.open()), ["Travelling"]);
}

#[test]
fn a_change_that_cannot_be_written_is_not_made() {
    let scratch = Scratch::new("unwritten");
    let store = scratch.open();
    let song = track("fake:a", "Nadia Rowe", "Paper Lanterns");
    save(&store, &song).unwrap();
    // Something in the way of the file the list is written through.
    fs::create_dir(scratch.folder().join("library.json.partial")).unwrap();

    assert!(matches!(
        store.create_playlist("Mixed", Vec::new()),
        Err(ProviderError::Other(_))
    ));
    assert!(store.playlists().is_empty());
    let other = track("fake:b", "Koji Arai", "Low Tide");
    assert!(matches!(save(&store, &other), Err(Refused::Unwritten(_))));
    assert!(!store.is_saved(&other.id));
    assert_eq!(scratch.names().len(), 2, "what it wrote is cleared away");
    // Forgetting goes through all the same: the files are gone, and the
    // next start would find that out anyway.
    let forgotten = store.forget(std::slice::from_ref(&song.id));
    assert_eq!(ids_of(&forgotten), ["fake:a"]);
    assert!(!store.is_saved(&song.id));
    assert!(scratch.names().is_empty());
}

fn source(scratch: &Scratch) -> (OfflineSource, Arc<Store>) {
    let store = Arc::new(scratch.open());
    (OfflineSource::new(store.clone()).expect("a source"), store)
}

#[tokio::test]
async fn the_offline_source_keeps_the_rules_of_a_source_with_no_tracks() {
    let scratch = Scratch::new("trackless");
    let (source, _) = source(&scratch);
    assert_eq!(source.id().as_str(), OFFLINE_SOURCE);
    assert_eq!(source.display_name(), "Offline");
    // With nothing in it, it shows nothing.
    assert!(source.home().await.unwrap().shelves.is_empty());
    for part in [LibrarySection::Playlists, LibrarySection::Tracks] {
        assert!(source.library(part).await.unwrap().is_empty());
    }
    check_trackless(&source).await;
    // The two parts of a library it has something in.
    assert_eq!(
        source.library_sections(),
        [LibrarySection::Playlists, LibrarySection::Tracks]
    );
}

fn titles(items: &[Item]) -> Vec<String> {
    items
        .iter()
        .map(|item| match item {
            Item::Track(track) => track.title.clone(),
            Item::Playlist(playlist) => format!("[{}]", playlist.title),
            other => panic!("the offline source lists songs and playlists, not {other:?}"),
        })
        .collect()
}

#[tokio::test]
async fn the_offline_source_lists_what_is_saved_under_the_ids_of_the_sources_that_play_it() {
    let scratch = Scratch::new("source");
    let (source, store) = source(&scratch);
    let (a, b, c) = (
        track("fake:a", "Nadia Rowe", "Paper Lanterns"),
        track("local:b", "Koji Arai", "Low Tide"),
        track("second:c", "Imre Vass", "Quiet Roads"),
    );
    save(&store, &a).unwrap();
    save(&store, &b).unwrap();
    let (playlist, _) = store
        .create_playlist("Night Roads", vec![c.clone(), a.clone()])
        .unwrap();

    // Home: the playlists, then what was saved last.
    let home = source.home().await.unwrap();
    let shelves: Vec<(&str, Vec<String>)> = home
        .shelves
        .iter()
        .map(|shelf| (shelf.title.as_str(), titles(&shelf.items)))
        .collect();
    assert_eq!(
        shelves,
        [
            ("Playlists", vec!["[Night Roads]".to_owned()]),
            (
                "Recently saved",
                vec!["Low Tide".to_owned(), "Paper Lanterns".to_owned()]
            ),
        ]
    );
    // The songs keep the ids of the sources that play them; only the
    // playlist is the Offline source's own.
    let Item::Track(listed) = &home.shelves[1].items[0] else {
        panic!("a song");
    };
    assert_eq!(listed.id, b.id);
    assert_eq!(playlist.id.provider(), source.id());

    // The library: playlists, and the saved songs with the last first.
    let playlists = source.library(LibrarySection::Playlists).await.unwrap();
    assert_eq!(titles(&playlists), ["[Night Roads]"]);
    let saved = source.library(LibrarySection::Tracks).await.unwrap();
    assert_eq!(titles(&saved), ["Low Tide", "Paper Lanterns"]);
    for empty in [LibrarySection::Albums, LibrarySection::Artists] {
        assert!(source.library(empty).await.unwrap().is_empty());
    }
    for (part, missing) in [
        (LibrarySection::Liked, Capability::Rating),
        (LibrarySection::History, Capability::History),
        (LibrarySection::Podcasts, Capability::Podcasts),
        (LibrarySection::Uploads, Capability::Uploads),
    ] {
        let answer = source.library(part).await;
        assert!(
            matches!(answer, Err(ProviderError::Unsupported(found)) if found == missing),
            "{part:?}"
        );
        assert!(!source.capabilities().has(missing));
    }

    // A playlist's page, with its songs in order.
    let (page, tracks) = source.playlist(&playlist.id).await.unwrap();
    assert_eq!(page, playlist);
    assert_eq!(ids(&tracks), ["second:c", "fake:a"]);
    assert!(
        art(&tracks[1]).starts_with("file:///"),
        "saved, so its own cover"
    );
    assert_eq!(
        art(&tracks[0]),
        art(&c),
        "not saved, so the one it came with"
    );

    // It has no albums and no artists, and plays nothing.
    let album = source.album(&"fake:album".parse().unwrap()).await;
    assert!(matches!(album, Err(ProviderError::NotFound(_))));
    let artist = source.artist(&"fake:artist".parse().unwrap()).await;
    assert!(matches!(artist, Err(ProviderError::NotFound(_))));
    let played = source.playback(&a.id, &ResolveOptions::default()).await;
    assert!(matches!(played, Err(ProviderError::NotFound(_))));
}

#[tokio::test]
async fn the_offline_source_is_searched_by_title_artist_album_and_playlist() {
    let scratch = Scratch::new("search");
    let (source, store) = source(&scratch);
    let (a, b, c) = (
        track("fake:a", "Nadia Rowe", "Paper Lanterns"),
        track("local:b", "Koji Arai", "Low Tide"),
        track("second:c", "Imre Vass", "Quiet Roads"),
    );
    save(&store, &a).unwrap();
    save(&store, &b).unwrap();
    store
        .create_playlist("Night Roads", vec![c.clone()])
        .unwrap();
    let search = |text: &str, filter: Option<SearchFilter>| {
        let query = SearchQuery {
            text: text.to_owned(),
            filter,
        };
        let source = &source;
        async move {
            let found = source.search(&query).await.unwrap();
            assert_eq!(found.top, None);
            let rows: Vec<String> = found
                .shelves
                .iter()
                .flat_map(|shelf| titles(&shelf.items))
                .collect();
            rows
        }
    };
    // Whatever the case, in the title, an artist or the album.
    assert_eq!(search("PAPER", None).await, ["Paper Lanterns"]);
    assert_eq!(search("koji", None).await, ["Low Tide"]);
    assert_eq!(search("tide (the album)", None).await, ["Low Tide"]);
    // A song that is only in a playlist, and the playlist by its title.
    assert_eq!(
        search(" roads ", None).await,
        ["Quiet Roads", "[Night Roads]"]
    );
    assert_eq!(
        search("roads", Some(SearchFilter::Tracks)).await,
        ["Quiet Roads"]
    );
    assert_eq!(
        search("roads", Some(SearchFilter::Playlists)).await,
        ["[Night Roads]"]
    );
    assert!(search("roads", Some(SearchFilter::Albums)).await.is_empty());
    assert!(search("nothing like it", None).await.is_empty());
    assert!(search("   ", None).await.is_empty());
}

#[tokio::test]
async fn the_offline_source_edits_playlists_of_tracks_it_has_seen() {
    let scratch = Scratch::new("editing");
    let (source, store) = source(&scratch);
    let (a, b) = (
        track("fake:a", "Nadia Rowe", "Paper Lanterns"),
        track("local:b", "Koji Arai", "Low Tide"),
    );
    save(&store, &a).unwrap();
    let new = |title: &str, tracks: &[&Track]| NewPlaylist {
        title: title.to_owned(),
        description: "not kept".into(),
        privacy: PlaylistPrivacy::Public,
        tracks: tracks.iter().map(|track| track.id.clone()).collect(),
    };

    let empty = source.playlist_create(&new("Empty", &[])).await.unwrap();
    assert_eq!(empty.track_count, Some(0));
    assert!(empty.editable);
    let made = source.playlist_create(&new("Saved", &[&a])).await.unwrap();
    assert_eq!(made.track_count, Some(1));
    // A track it has never seen is an id and nothing more: not listed.
    let unknown = source.playlist_create(&new("Unknown", &[&b])).await;
    assert!(matches!(unknown, Err(ProviderError::NotFound(_))));
    let added = source
        .playlist_add(&empty.id, std::slice::from_ref(&b.id))
        .await;
    assert!(matches!(added, Err(ProviderError::NotFound(_))));
    assert_eq!(store.playlists().len(), 2);

    source
        .playlist_add(&empty.id, std::slice::from_ref(&a.id))
        .await
        .unwrap();
    source
        .playlist_edit(&empty.id, Some("Full"), Some("not kept"))
        .await
        .unwrap();
    source
        .playlist_edit(&empty.id, None, Some("still not kept"))
        .await
        .unwrap();
    let (page, tracks) = source.playlist(&empty.id).await.unwrap();
    assert_eq!(
        (page.title.as_str(), ids(&tracks)),
        ("Full", vec!["fake:a".to_owned()])
    );
    source
        .playlist_remove(&empty.id, std::slice::from_ref(&a.id))
        .await
        .unwrap();
    assert!(source.playlist(&empty.id).await.unwrap().1.is_empty());
    source.playlist_delete(&empty.id).await.unwrap();
    assert!(matches!(
        source.playlist(&empty.id).await,
        Err(ProviderError::NotFound(_))
    ));
    // Deleting playlists removes no saved song.
    source.playlist_delete(&made.id).await.unwrap();
    assert!(store.is_saved(&a.id));
    assert_eq!(scratch.names().len(), 2);

    // A playlist of another source is none of its business.
    let foreign: PlaylistId = "fake:p1".parse().unwrap();
    for refused in [
        source.playlist_delete(&foreign).await,
        source.playlist_edit(&foreign, Some("x"), None).await,
        source.playlist_add(&foreign, &[]).await,
        source.playlist_remove(&foreign, &[]).await,
    ] {
        assert!(
            matches!(refused, Err(ProviderError::NotFound(_))),
            "{refused:?}"
        );
    }
}
