// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The provider against folders of music the tests write themselves.

mod files;

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _, symlink};
use std::path::{Path, PathBuf};
use std::time::Duration;
use std::{fs, time::SystemTime};

use azmusic_model::{
    AlbumId, Item, ProviderId, SearchFilter, SearchQuery, SearchResults, Track, TrackId,
};
use azmusic_provider::testkit::check_conformance;
use azmusic_provider::{
    Capability, LibrarySection, Playback, Provider, ProviderError, ResolveOptions, StreamDescriptor,
};
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::tag::{ItemKey, ItemValue, TagItem};

use crate::{LocalFiles, ScanStatus};
use files::{Scratch, flac, m4a, mp3, opus, tag, wav};

/// The first bytes of a JPEG. Nothing here draws it.
const JPEG: &[u8] = b"\xff\xd8\xff\xe0 made up";

async fn scanned(folder: &Path) -> LocalFiles {
    let local = LocalFiles::new(None);
    local.set_folders(vec![folder.to_owned()]);
    wait(&local).await;
    local
}

/// Waits for the scan, but not for ever.
async fn wait(local: &LocalFiles) -> ScanStatus {
    tokio::time::timeout(Duration::from_secs(60), local.scan_finished())
        .await
        .expect("the scan ends")
}

async fn again(local: &LocalFiles) -> ScanStatus {
    local.rescan();
    wait(local).await
}

async fn section(local: &LocalFiles, section: LibrarySection) -> Vec<Item> {
    local.library(section).await.expect("the library opens")
}

async fn tracks(local: &LocalFiles) -> Vec<Track> {
    section(local, LibrarySection::Tracks)
        .await
        .iter()
        .filter_map(|item| item.track().cloned())
        .collect()
}

async fn track_named(local: &LocalFiles, title: &str) -> Track {
    let all = tracks(local).await;
    let found = all.iter().find(|track| track.title == title);
    found
        .unwrap_or_else(|| panic!("no {title:?} in {:?}", titles(&all)))
        .clone()
}

fn titles(tracks: &[Track]) -> Vec<&str> {
    tracks.iter().map(|track| track.title.as_str()).collect()
}

/// What an item is called, whatever it is.
fn name(item: &Item) -> &str {
    match item {
        Item::Track(track) => &track.title,
        Item::Album(album) => &album.title,
        Item::Artist(artist) => &artist.name,
        Item::Playlist(playlist) => &playlist.title,
        other => panic!("the folders have no such item: {other:?}"),
    }
}

fn names(items: &[Item]) -> Vec<&str> {
    items.iter().map(name).collect()
}

fn shelf<'a>(results: &'a SearchResults, title: &str) -> Vec<&'a str> {
    results
        .shelves
        .iter()
        .find(|shelf| shelf.title == title)
        .map(|shelf| names(&shelf.items))
        .unwrap_or_default()
}

async fn stream(local: &LocalFiles, track: &Track) -> StreamDescriptor {
    match local.playback(&track.id, &ResolveOptions::default()).await {
        Ok(Playback::Stream(stream)) => stream,
        other => panic!("expected a stream, got {other:?}"),
    }
}

fn picture_of(track: &Track) -> Option<&str> {
    track.artwork.0.first().map(|picture| picture.url.as_str())
}

/// Two albums, one of them by several artists, and a song on neither.
fn small_library(music: &Scratch) {
    use ItemKey::{
        AlbumArtist, AlbumTitle, DiscNumber, RecordingDate, TrackArtist, TrackNumber, TrackTitle,
    };
    let harbour = |number: &'static str, title: &'static str| {
        [
            (TrackTitle, title),
            (TrackArtist, "Ánna Brack"),
            (AlbumTitle, "Harbour Lights"),
            (AlbumArtist, "Ánna Brack"),
            (TrackNumber, number),
            (RecordingDate, "2019-04-01"),
        ]
    };
    // Named so that the order of the files is not that of the album.
    tag(
        &music.file("harbour/a.flac", &flac(5)),
        &harbour("2", "Slow Ferry"),
    );
    tag(
        &music.file("harbour/b.flac", &flac(4)),
        &harbour("1", "Low Tide"),
    );
    let various = |disc: &'static str, title: &'static str, artist: &'static str| {
        [
            (TrackTitle, title),
            (TrackArtist, artist),
            (AlbumTitle, "Night Buses"),
            (DiscNumber, disc),
            (TrackNumber, "1"),
        ]
    };
    tag(
        &music.file("buses/CD1/1.mp3", &mp3(40)),
        &various("1", "Last Stop", "The Kerbs"),
    );
    tag(
        &music.file("buses/CD2/1.mp3", &mp3(40)),
        &various("2", "Depot", "Ánna Brack"),
    );
    music.file("untagged song.wav", &wav(3));
}

#[tokio::test]
async fn passes_the_conformance_suite() {
    let music = Scratch::new();
    small_library(&music);
    music.file("list.m3u", b"harbour/a.flac\n");
    let local = scanned(music.path()).await;
    let known = track_named(&local, "Low Tide").await;
    check_conformance(&local, &known.id).await;
    // There is nothing to sign in to and nothing to install.
    assert!(!local.capabilities().has(Capability::Auth));
    assert!(local.requirements().await.is_empty());
}

#[tokio::test]
async fn has_nothing_before_it_is_given_a_folder() {
    let local = LocalFiles::new(None);
    local.set_folders(Vec::new());
    assert_eq!(wait(&local).await, ScanStatus::default());
    assert!(tracks(&local).await.is_empty());
    assert!(local.home().await.unwrap().shelves.is_empty());
}

#[tokio::test]
async fn groups_what_the_tags_say_into_albums_and_artists() {
    let music = Scratch::new();
    small_library(&music);
    let local = scanned(music.path()).await;
    let status = local.status();
    assert_eq!((status.tracks, status.read, status.unreadable), (5, 5, 0));
    assert!(!status.scanning && status.finished_at.is_some());

    let albums = section(&local, LibrarySection::Albums).await;
    assert_eq!(names(&albums), ["Harbour Lights", "Night Buses"]);
    let Item::Album(harbour) = &albums[0] else {
        panic!("not an album")
    };
    let (album, on_it) = local.album(&harbour.id).await.unwrap();
    assert_eq!(&album, harbour);
    assert_eq!(album.year, Some(2019));
    assert_eq!(album.artists[0].name, "Ánna Brack");
    assert_eq!(titles(&on_it), ["Low Tide", "Slow Ferry"]);
    assert_eq!(on_it[0].duration, Some(Duration::from_secs(4)));

    // No album artist: the two discs are one album all the same, in the
    // order of the discs, and it is by nobody in particular.
    let Item::Album(buses) = &albums[1] else {
        panic!("not an album")
    };
    let (album, on_it) = local.album(&buses.id).await.unwrap();
    assert_eq!(titles(&on_it), ["Last Stop", "Depot"]);
    assert_eq!(album.artists[0].name, "Various artists");
    assert_eq!(album.artists[0].id, None);

    let artists = section(&local, LibrarySection::Artists).await;
    assert_eq!(names(&artists), ["Ánna Brack", "The Kerbs"]);
    let Item::Artist(anna) = &artists[0] else {
        panic!("not an artist")
    };
    let (artist, page) = local.artist(&anna.id).await.unwrap();
    assert_eq!(artist.name, "Ánna Brack");
    assert_eq!(page.shelves[0].title, "Songs");
    assert_eq!(names(&page.shelves[0].items).len(), 3);
    assert_eq!(page.shelves[1].title, "Albums");
    assert_eq!(
        names(&page.shelves[1].items),
        ["Harbour Lights", "Night Buses"]
    );

    // Nothing is known about a file with no tags but its name.
    let untagged = track_named(&local, "untagged song").await;
    assert!(untagged.artists.is_empty() && untagged.album.is_none());
    assert_eq!(untagged.duration, Some(Duration::from_secs(3)));

    let home = local.home().await.unwrap();
    let shelves: Vec<&str> = home.shelves.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(shelves, ["Recently added", "From your albums"]);
    assert_eq!(home.shelves[0].items.len(), 3, "two albums and a song");
}

/// Many programs that take a disc in write no disc number, and put each
/// disc in a folder of its own.
#[tokio::test]
async fn discs_that_only_their_folders_tell_apart_play_one_after_the_other() {
    let music = Scratch::new();
    for (file, title, number) in [
        ("Live/CD 1/a.flac", "One", "1"),
        ("Live/CD 1/b.flac", "Two", "2"),
        ("Live/CD 2/a.flac", "Three", "1"),
        ("Live/CD 2/b.flac", "Four", "2"),
    ] {
        tag(
            &music.file(file, &flac(1)),
            &[
                (ItemKey::TrackTitle, title),
                (ItemKey::TrackArtist, "The Kerbs"),
                (ItemKey::AlbumTitle, "Live"),
                (ItemKey::TrackNumber, number),
            ],
        );
    }
    let local = scanned(music.path()).await;
    let in_order = ["One", "Two", "Three", "Four"];
    assert_eq!(titles(&tracks(&local).await), in_order);
    let album = track_named(&local, "One").await.album.unwrap().id.unwrap();
    let (_, on_it) = local.album(&album).await.unwrap();
    assert_eq!(titles(&on_it), in_order);
}

#[tokio::test]
async fn parts_of_the_library_it_does_not_have_say_so() {
    let local = LocalFiles::new(None);
    for (part, missing) in [
        (LibrarySection::Liked, Capability::Rating),
        (LibrarySection::History, Capability::History),
        (LibrarySection::Uploads, Capability::Uploads),
        (LibrarySection::Podcasts, Capability::Podcasts),
    ] {
        assert!(matches!(
            local.library(part).await,
            Err(ProviderError::Unsupported(what)) if what == missing
        ));
    }
}

/// Each format in its own words: ID3v2, Vorbis comments, iTunes' atoms.
#[tokio::test]
async fn reads_the_tags_of_every_common_format() {
    let music = Scratch::new();
    let formats = [
        ("one.wav", wav(2)),
        ("one.mp3", mp3(77)),
        ("one.flac", flac(2)),
        ("one.opus", opus(2)),
        ("one.m4a", m4a(2)),
    ];
    for (file, bytes) in &formats {
        tag(
            &music.file(file, bytes),
            &[
                (ItemKey::TrackTitle, file),
                (ItemKey::TrackArtist, "Someone"),
                (ItemKey::AlbumTitle, "Formats"),
                (ItemKey::AlbumArtist, "Someone"),
                (ItemKey::TrackNumber, "7"),
                (ItemKey::RecordingDate, "2001"),
            ],
        );
    }
    let local = scanned(music.path()).await;
    let albums = section(&local, LibrarySection::Albums).await;
    let [Item::Album(album)] = albums.as_slice() else {
        panic!("one album, not {albums:?}")
    };
    assert_eq!(album.year, Some(2001));
    let (_, on_it) = local.album(&album.id).await.unwrap();
    assert_eq!(on_it.len(), formats.len());
    for (file, _) in &formats {
        let track = track_named(&local, file).await;
        assert_eq!(track.artist_line(), "Someone", "{file}");
        let length = track.duration.unwrap_or_default().as_millis();
        assert!((1900..=2100).contains(&length), "{file}: {length} ms");
    }
}

#[tokio::test]
async fn a_file_with_several_artists_names_each() {
    let music = Scratch::new();
    let path = music.file("duet.flac", &flac(1));
    let mut comments = files::tag_of(&path, &[(ItemKey::TrackTitle, "Duet")]);
    for artist in ["Comma, Jr.", "Second/Slash"] {
        comments.push(TagItem::new(
            ItemKey::TrackArtist,
            ItemValue::Text(artist.into()),
        ));
    }
    files::save(&comments, &path);
    let local = scanned(music.path()).await;
    // Taken as they are written: a comma or a slash is part of a name.
    let artists = track_named(&local, "Duet").await.artists;
    let named: Vec<&str> = artists.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(named, ["Comma, Jr.", "Second/Slash"]);
}

#[tokio::test]
async fn a_search_ignores_case_and_accents() {
    let music = Scratch::new();
    small_library(&music);
    music.file("Ferries.m3u", b"harbour/a.flac\n");
    let local = scanned(music.path()).await;
    let ask = |text: &str, filter| {
        let query = SearchQuery {
            text: text.into(),
            filter,
        };
        let local = &local;
        async move { local.search(&query).await.unwrap() }
    };

    let results = ask("ANNA brack", None).await;
    assert_eq!(shelf(&results, "Artists"), ["Ánna Brack"]);
    assert_eq!(shelf(&results, "Albums"), ["Harbour Lights"]);
    assert_eq!(shelf(&results, "Songs").len(), 3);

    // Words of the title and of the artist together, in any order.
    let results = ask("ferry anna", None).await;
    assert_eq!(shelf(&results, "Songs"), ["Slow Ferry"]);

    // The one that is called that comes before those that are on it.
    let results = ask("depot", Some(SearchFilter::Tracks)).await;
    assert_eq!(shelf(&results, "Songs"), ["Depot"]);
    let results = ask("ferries", Some(SearchFilter::Playlists)).await;
    assert_eq!(shelf(&results, "Playlists"), ["Ferries"]);

    for nothing in ["  ", "no such song"] {
        assert_eq!(ask(nothing, None).await, SearchResults::default());
    }
    let podcasts = ask("a", Some(SearchFilter::Podcasts)).await;
    assert!(podcasts.shelves.is_empty());
}

#[tokio::test]
async fn ids_stay_the_same_and_unchanged_files_are_not_read_again() {
    let music = Scratch::new();
    small_library(&music);
    let local = scanned(music.path()).await;
    let ids = |items: Vec<Item>| -> Vec<String> {
        let mut ids: Vec<String> = items
            .iter()
            .map(|item| match item {
                Item::Track(track) => track.id.to_string(),
                Item::Album(album) => album.id.to_string(),
                Item::Artist(artist) => artist.id.to_string(),
                other => panic!("{other:?}"),
            })
            .collect();
        ids.sort();
        ids
    };
    let all = |local: &LocalFiles| {
        let index = local.index();
        ids([index.all_tracks(), index.all_albums(), index.all_artists()].concat())
    };
    let before = all(&local);

    assert_eq!(again(&local).await.read, 0);
    assert_eq!(all(&local), before);

    // A new file is the only one read and changes no id of the others.
    music.file("aaa.wav", &wav(1));
    let status = again(&local).await;
    assert_eq!((status.read, status.tracks), (1, 6));
    let after = all(&local);
    assert!(before.iter().all(|id| after.contains(id)));

    // Another provider altogether, as after a restart, gives the same.
    assert_eq!(all(&scanned(music.path()).await), after);

    // A changed file is read again and is still the same track.
    let path = music.path().join("aaa.wav");
    let id = track_named(&local, "aaa").await.id;
    tag(&path, &[(ItemKey::TrackTitle, "Named now")]);
    assert_eq!(again(&local).await.read, 1);
    assert_eq!(track_named(&local, "Named now").await.id, id);
}

#[tokio::test]
async fn a_file_that_is_gone_is_no_longer_a_track() {
    let music = Scratch::new();
    small_library(&music);
    let local = scanned(music.path()).await;
    let gone = track_named(&local, "untagged song").await;
    fs::remove_file(music.path().join("untagged song.wav")).unwrap();

    // Before the next scan it is said in words.
    let refused = local.playback(&gone.id, &ResolveOptions::default()).await;
    assert!(matches!(refused, Err(ProviderError::Unplayable(_))));

    assert_eq!(again(&local).await.tracks, 4);
    assert!(matches!(
        local.track(&gone.id).await,
        Err(ProviderError::NotFound(_))
    ));
}

#[tokio::test]
async fn broken_files_are_counted_and_left_out() {
    let music = Scratch::new();
    music.file("good.wav", &wav(1));
    music.file("empty.mp3", b"");
    music.file("words.flac", b"this is not music at all");
    music.file("noise.m4a", &[0xa5; 5000]);
    music.file("cut.opus", &opus(2)[..40]);
    let mut lies = flac(1);
    lies.truncate(20);
    music.file("cut.flac", &lies);
    // Called like a song and never answers whoever opens it.
    let pipe = music.path().join("pipe.mp3");
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    fs::create_dir(music.path().join("folder.mp3")).unwrap();

    let local = scanned(music.path()).await;
    let status = local.status();
    assert_eq!(titles(&tracks(&local).await), ["good"]);
    assert_eq!((status.read, status.unreadable), (6, 5));
    // They are not read again either.
    let status = again(&local).await;
    assert_eq!((status.read, status.unreadable), (0, 5));
}

/// The reader does not know it and mpv does: a track with nothing but a
/// name, and above all with no length that is not true.
#[tokio::test]
async fn flac_in_an_ogg_file_goes_by_its_name() {
    let music = Scratch::new();
    let mut bytes = opus(2);
    bytes[28..33].copy_from_slice(b"\x7fFLAC");
    music.file("odd.oga", &bytes);
    let local = scanned(music.path()).await;
    assert_eq!(track_named(&local, "odd").await.duration, None);
}

/// The sound is there and the tag in front of it is nonsense.
#[tokio::test]
async fn a_broken_tag_does_not_lose_the_track() {
    let music = Scratch::new();
    let mut bytes =
        b"ID3\x04\x00\x00\x00\x00\x00\x14TIT2\x7f\x7f\x7f\x7f\x00\x00garbage!!".to_vec();
    bytes.extend(mp3(40));
    music.file("still plays.mp3", &bytes);
    let local = scanned(music.path()).await;
    let track = track_named(&local, "still plays").await;
    assert!(track.duration.is_some());
}

#[tokio::test]
async fn links_and_folders_inside_each_other_give_each_file_once() {
    let music = Scratch::new();
    let elsewhere = Scratch::new();
    music.file("inner/one.wav", &wav(1));
    let two = elsewhere.file("two.wav", &wav(1));
    symlink(music.path(), music.path().join("inner/loop")).unwrap();
    symlink(elsewhere.path(), music.path().join("other disk")).unwrap();
    symlink(&two, music.path().join("two again.wav")).unwrap();
    symlink("/nowhere/at/all", music.path().join("dangling.mp3")).unwrap();

    let local = LocalFiles::new(None);
    local.set_folders(vec![
        music.path().to_owned(),
        music.path().join("inner"),
        music.path().join("inner/loop"),
    ]);
    let status = wait(&local).await;
    assert_eq!(titles(&tracks(&local).await), ["one", "two"]);
    assert_eq!((status.unreadable, status.missing.len()), (0, 0));
}

#[tokio::test]
async fn hidden_files_are_passed_over() {
    let music = Scratch::new();
    music.file(".Trash-1000/gone.wav", &wav(1));
    music.file("._song.wav", &wav(1));
    music.file("...And So On/song.wav", &wav(1));
    let local = scanned(music.path()).await;
    assert_eq!(titles(&tracks(&local).await), ["song"]);
}

#[tokio::test]
async fn a_folder_that_is_away_is_named_and_comes_back_unread() {
    let music = Scratch::new();
    let drive = Scratch::new();
    music.file("here.wav", &wav(1));
    drive.file("usb/away.wav", &wav(1));
    let usb = drive.path().join("usb");
    let local = LocalFiles::new(None);
    local.set_folders(vec![
        music.path().to_owned(),
        usb.clone(),
        "relative".into(),
    ]);
    let status = wait(&local).await;
    assert_eq!(status.tracks, 2);
    assert_eq!(status.missing, [PathBuf::from("relative")]);

    let unplugged = drive.path().join("unplugged");
    fs::rename(&usb, &unplugged).unwrap();
    let status = again(&local).await;
    assert_eq!(status.tracks, 1);
    assert_eq!(status.missing, [usb.clone(), "relative".into()]);

    fs::rename(&unplugged, &usb).unwrap();
    let status = again(&local).await;
    assert_eq!((status.tracks, status.read), (2, 0));
}

/// The folder a drive is mounted at stays behind with nothing in it, and
/// `~/Music` is often a link to one.
#[tokio::test]
async fn a_drive_that_is_not_mounted_comes_back_unread() {
    let (home, drive) = (Scratch::new(), Scratch::new());
    home.file("here.wav", &wav(1));
    drive.file("mount/Music/one.wav", &wav(1));
    let (mount, unplugged) = (drive.path().join("mount"), drive.path().join("unplugged"));
    let link = home.path().join("link");
    symlink(mount.join("Music"), &link).unwrap();
    for folder in [mount.clone(), link] {
        let local = scanned(&folder).await;
        assert_eq!(titles(&tracks(&local).await), ["one"]);
        fs::rename(&mount, &unplugged).unwrap();
        fs::create_dir(&mount).unwrap();
        assert_eq!(again(&local).await.tracks, 0);
        fs::remove_dir(&mount).unwrap();
        fs::rename(&unplugged, &mount).unwrap();
        let status = again(&local).await;
        assert_eq!((status.tracks, status.read), (1, 0), "{folder:?}");
    }
}

#[tokio::test]
async fn a_folder_that_was_closed_for_a_while_is_not_read_again() {
    let music = Scratch::new();
    music.file("open/one.wav", &wav(1));
    music.file("closed/two.wav", &wav(1));
    let closed = music.path().join("closed");
    let let_in = |mode| fs::set_permissions(&closed, fs::Permissions::from_mode(mode)).unwrap();
    let local = scanned(music.path()).await;
    let_in(0o000);
    if fs::read_dir(&closed).is_ok() {
        // Nothing is closed to whoever runs this.
        return;
    }
    let status = again(&local).await;
    let_in(0o700);
    assert_eq!((status.tracks, status.unreadable), (1, 1));
    let status = again(&local).await;
    assert_eq!((status.tracks, status.read), (2, 0));
}

/// Folders may be taken out of the settings and put back: the music is
/// gone and there again.
#[tokio::test]
async fn folders_that_are_taken_away_and_given_back_are_not_read_again() {
    let (music, cache) = (Scratch::new(), Scratch::new());
    small_library(&music);
    with_cover(&music.file("one.flac", &flac(1)), "One", JPEG);
    let local = LocalFiles::new(Some(cache.path().to_owned()));
    local.set_folders(vec![music.path().to_owned()]);
    assert_eq!(wait(&local).await.read, 6);
    local.set_folders(Vec::new());
    let status = wait(&local).await;
    assert!(!status.scanning && status.finished_at.is_some());
    assert_eq!((status.tracks, status.missing.len()), (0, 0));
    assert!(tracks(&local).await.is_empty());
    local.set_folders(vec![music.path().to_owned()]);
    let status = wait(&local).await;
    assert_eq!((status.tracks, status.read), (6, 0));
    assert!(picture_of(&track_named(&local, "One").await).is_some());
}

/// A song in the queue, or in a playlist that outlives the run, is asked
/// for whether or not its source is on.
#[tokio::test]
async fn a_song_still_plays_while_the_source_is_off() {
    let (one, two, cache) = (Scratch::new(), Scratch::new(), Scratch::new());
    small_library(&one);
    two.file("other.wav", &wav(1));
    let both = || vec![one.path().to_owned(), two.path().to_owned()];
    let local = LocalFiles::new(Some(cache.path().to_owned()));
    local.set_folders(both());
    wait(&local).await;
    let listed = tracks(&local).await;
    let song = listed.iter().find(|track| track.album.is_some()).unwrap();
    let other = track_named(&local, "other").await;
    let url = stream(&local, song).await.url;

    let off = async |local: &LocalFiles| {
        let status = wait(local).await;
        assert_eq!((status.scanning, status.tracks), (false, 0));
        assert!(tracks(local).await.is_empty(), "it lists nothing");
        assert_eq!(stream(local, song).await.url, url);
        assert_eq!(&local.track(&song.id).await.unwrap(), song);
        let album = song.album.as_ref().and_then(|album| album.id.clone());
        let (album, songs) = local.album(&album.unwrap()).await.unwrap();
        assert!(songs.contains(song), "{} has its song", album.title);
        let artist = song.artists[0].id.clone().unwrap();
        local.artist(&artist).await.expect("the artist opens");
    };
    local.switch_off(both());
    off(&local).await;
    // Nor is a folder looked through for any of that.
    one.file("new.wav", &wav(1));
    local.switch_off(both());
    off(&local).await;
    assert_eq!(local.status().looked_at, 0);

    // The same in a run that never had it on.
    let later = LocalFiles::new(Some(cache.path().to_owned()));
    later.switch_off(both());
    assert_eq!(later.status(), ScanStatus::default(), "nothing is started");
    off(&later).await;

    // A folder that is taken out goes with its songs, off or not.
    assert!(later.track(&other.id).await.is_ok());
    later.switch_off(vec![one.path().to_owned()]);
    wait(&later).await;
    let gone = later.playback(&other.id, &ResolveOptions::default()).await;
    assert!(matches!(gone, Err(ProviderError::NotFound(_))), "{gone:?}");
    off(&later).await;

    // On again it has everything, what is new included.
    later.set_folders(both());
    assert_eq!(wait(&later).await.read, 1);
    assert_eq!(tracks(&later).await.len(), listed.len() + 1);
}

/// With nowhere to keep it, what was read stays with the provider.
#[tokio::test]
async fn a_song_plays_while_the_source_is_off_without_a_cache() {
    let music = Scratch::new();
    small_library(&music);
    let local = scanned(music.path()).await;
    let song = tracks(&local).await.remove(0);
    local.switch_off(vec![music.path().to_owned()]);
    wait(&local).await;
    assert!(tracks(&local).await.is_empty());
    assert!(stream(&local, &song).await.url.starts_with("file://"));
    local.set_folders(vec![music.path().to_owned()]);
    assert_eq!(wait(&local).await.read, 0, "nothing is read again");
}

#[tokio::test]
async fn taking_a_folder_out_takes_its_music_out() {
    let (one, two) = (Scratch::new(), Scratch::new());
    one.file("one.wav", &wav(1));
    two.file("two.wav", &wav(1));
    let local = LocalFiles::new(None);
    // Asked twice in a row: only the last answer counts.
    local.set_folders(vec![one.path().to_owned()]);
    local.set_folders(vec![one.path().to_owned(), two.path().to_owned()]);
    assert_eq!(wait(&local).await.tracks, 2);
    local.set_folders(vec![two.path().to_owned()]);
    wait(&local).await;
    assert_eq!(titles(&tracks(&local).await), ["two"]);

    // The same folders again are no reason to look.
    let finished = local.status().finished_at;
    local.set_folders(vec![two.path().to_owned()]);
    assert_eq!(wait(&local).await.finished_at, finished);
}

#[tokio::test]
async fn an_awkward_path_becomes_a_proper_address() {
    let music = Scratch::new();
    music.file("50% off #1?/ä b;c&d.wav", &wav(1));
    let local = scanned(music.path()).await;
    let track = track_named(&local, "ä b;c&d").await;
    let stream = stream(&local, &track).await;
    let base = format!("file://{}", music.path().display());
    assert_eq!(
        stream.url,
        format!("{base}/50%25%20off%20%231%3F/%C3%A4%20b;c&d.wav")
    );
    assert_eq!(stream.duration, Some(Duration::from_secs(1)));
    assert!(stream.headers.is_empty() && stream.expires_at.is_none());
}

#[tokio::test]
async fn a_path_that_is_not_utf8_plays_too() {
    let music = Scratch::new();
    let name = Path::new(OsStr::from_bytes(b"\xe9t\xe9.wav"));
    let path = music.path().join(name);
    if fs::write(&path, wav(1)).is_err() {
        // Some file systems take no such name.
        return;
    }
    let cache = Scratch::new();
    let local = LocalFiles::new(Some(cache.path().to_owned()));
    local.set_folders(vec![music.path().to_owned()]);
    assert_eq!(wait(&local).await.tracks, 1);
    let track = tracks(&local).await.remove(0);
    let stream = stream(&local, &track).await;
    assert!(stream.url.ends_with("/%E9t%E9.wav"), "{}", stream.url);
}

#[tokio::test]
async fn an_id_that_names_no_scanned_file_opens_nothing() {
    let music = Scratch::new();
    let outside = Scratch::new();
    let secret = outside.file("secret.wav", &wav(1));
    music.file("song.wav", &wav(1));
    let local = scanned(music.path()).await;
    let path = secret.to_str().unwrap();
    for raw in [
        path.to_owned(),
        format!("file://{path}"),
        format!("../{path}"),
        music.path().join("song.wav").to_str().unwrap().to_owned(),
        "/etc/passwd".into(),
    ] {
        let id = TrackId::new(ProviderId::new("local").unwrap(), raw.as_str()).unwrap();
        let answer = local.playback(&id, &ResolveOptions::default()).await;
        assert!(matches!(answer, Err(ProviderError::NotFound(_))), "{raw}");
        let id = AlbumId::new(ProviderId::new("local").unwrap(), raw.as_str()).unwrap();
        assert!(matches!(
            local.album(&id).await,
            Err(ProviderError::NotFound(_))
        ));
    }
    // And an id says nothing about where the file is.
    let id = tracks(&local).await.remove(0).id;
    assert!(id.raw().len() == 32 && id.raw().bytes().all(|b| b.is_ascii_hexdigit()));
}

#[tokio::test]
async fn a_cover_beside_the_tracks_is_theirs() {
    let music = Scratch::new();
    small_library(&music);
    music.file("harbour/Folder.jpg", JPEG);
    let cover = music.file("harbour/cover.png", b"\x89PNG\r\n\x1a\n made up");
    let above = music.file("buses/cover.jpg", JPEG);
    let local = scanned(music.path()).await;

    let wanted = format!("file://{}", cover.display());
    let track = track_named(&local, "Low Tide").await;
    assert_eq!(picture_of(&track), Some(wanted.as_str()));
    let album = track.album.unwrap().id.unwrap();
    let (album, _) = local.album(&album).await.unwrap();
    assert_eq!(album.artwork.0[0].url, wanted);

    // One disc of an album has it in the folder above.
    let wanted = format!("file://{}", above.display());
    let track = track_named(&local, "Depot").await;
    assert_eq!(picture_of(&track), Some(wanted.as_str()));

    let track = track_named(&local, "untagged song").await;
    assert_eq!(picture_of(&track), None);

    // A cover that is taken away is gone with no file read again.
    fs::remove_file(cover).unwrap();
    fs::remove_file(music.path().join("harbour/Folder.jpg")).unwrap();
    assert_eq!(again(&local).await.read, 0);
    assert_eq!(picture_of(&track_named(&local, "Low Tide").await), None);
}

/// As the programs on Windows wrote an `.m3u` for twenty years.
#[tokio::test]
async fn a_playlist_that_is_not_in_utf_8_keeps_its_songs_and_its_name() {
    let music = Scratch::new();
    music.file("Été/Don’t Wait.wav", &wav(1));
    music.file("Plain.wav", &wav(1));
    let list = b"#PLAYLIST:D\xe9part \x96 Nuit\r\n\xc9t\xe9\\Don\x92t Wait.wav\r\nPlain.wav\r\n";
    music.file("list.m3u", list);
    let local = scanned(music.path()).await;
    let lists = section(&local, LibrarySection::Playlists).await;
    assert_eq!(names(&lists), ["Départ – Nuit"]);
    let Item::Playlist(list) = &lists[0] else {
        panic!("not a playlist")
    };
    let (_, on_it) = local.playlist(&list.id).await.unwrap();
    assert_eq!(titles(&on_it), ["Don’t Wait", "Plain"]);
}

/// What is given out before the folders were looked through is not always
/// all there is: a song may be behind a link, and lists are not kept.
#[tokio::test]
async fn a_start_with_nothing_changed_has_everything_the_last_one_had() {
    let (music, elsewhere, cache) = (Scratch::new(), Scratch::new(), Scratch::new());
    music.file("here/one.wav", &wav(1));
    let linked = elsewhere.file("two.wav", &wav(1));
    let link = music.path().join("two.wav");
    symlink(linked, &link).unwrap();
    let list = music.path().join("list.m3u");
    fs::write(&list, "here/one.wav\n").unwrap();
    let start = async || {
        let local = LocalFiles::new(Some(cache.path().to_owned()));
        local.set_folders(vec![music.path().to_owned()]);
        let status = wait(&local).await;
        let lists = section(&local, LibrarySection::Playlists).await.len();
        assert_eq!(tracks(&local).await.len(), status.tracks);
        (status.tracks, status.read, lists)
    };
    assert_eq!(start().await, (2, 2, 1));
    assert_eq!(start().await, (2, 0, 1));
    fs::remove_file(list).unwrap();
    assert_eq!(start().await, (2, 0, 0));
    fs::remove_file(link).unwrap();
    assert_eq!(start().await, (1, 0, 0));
    assert_eq!(start().await, (1, 0, 0));
}

#[tokio::test]
async fn the_index_is_written_when_something_changed_and_only_then() {
    let (music, cache) = (Scratch::new(), Scratch::new());
    small_library(&music);
    let index = cache.path().join("index.json");
    // It is written beside the old one and takes its place.
    let written = || fs::metadata(&index).unwrap().ino();
    let start = || {
        let local = LocalFiles::new(Some(cache.path().to_owned()));
        local.set_folders(vec![music.path().to_owned()]);
        local
    };
    let local = start();
    wait(&local).await;
    let mut last = written();
    again(&local).await;
    wait(&start()).await;
    assert_eq!(written(), last);

    music.file("harbour/cover.jpg", JPEG);
    assert_eq!(again(&local).await.read, 0);
    assert_ne!(std::mem::replace(&mut last, written()), last);
    fs::remove_file(music.path().join("harbour/b.flac")).unwrap();
    assert_eq!(again(&local).await.read, 0);
    assert_ne!(std::mem::replace(&mut last, written()), last);
    music.file("new.wav", &wav(1));
    assert_eq!(again(&local).await.read, 1);
    assert_ne!(written(), last);

    // All of it is known in the next run.
    let local = start();
    let status = wait(&local).await;
    assert_eq!((status.tracks, status.read), (5, 0));
    let ferry = track_named(&local, "Slow Ferry").await;
    assert!(picture_of(&ferry).is_some());
}

#[tokio::test]
async fn a_cover_that_is_a_link_out_of_the_folders_is_not_shown() {
    let music = Scratch::new();
    let outside = Scratch::new();
    music.file("song.wav", &wav(1));
    let private = outside.file("private.jpg", JPEG);
    symlink(private, music.path().join("cover.jpg")).unwrap();
    let local = scanned(music.path()).await;
    assert_eq!(picture_of(&track_named(&local, "song").await), None);
}

fn with_cover(path: &Path, title: &str, picture: &[u8]) {
    let mut comments = files::tag_of(path, &[(ItemKey::TrackTitle, title)]);
    comments.push_picture(
        Picture::unchecked(picture.to_vec())
            .pic_type(PictureType::CoverFront)
            // What the tag says it is counts for nothing.
            .mime_type(MimeType::Gif)
            .build(),
    );
    files::save(&comments, path);
}

/// An M4A file keeps its words and its covers in one piece, which the tag
/// reader takes in whole or not at all.
#[tokio::test]
async fn a_cover_too_large_to_be_kept_takes_no_words_with_it() {
    let (music, cache) = (Scratch::new(), Scratch::new());
    let scan = [JPEG, &[0; 20 * 1024 * 1024]].concat();
    music.file("a.m4a", &files::m4a_with_cover("Low Tide", &scan));
    let local = LocalFiles::new(Some(cache.path().to_owned()));
    local.set_folders(vec![music.path().to_owned()]);
    wait(&local).await;
    assert_eq!(titles(&tracks(&local).await), ["Low Tide"]);
}

#[tokio::test]
async fn a_cover_inside_a_file_is_kept_in_the_cache() {
    let (music, cache) = (Scratch::new(), Scratch::new());
    let folder = cache.path().join("local");
    let one = music.file("one.flac", &flac(1));
    with_cover(&one, "One", JPEG);
    with_cover(&music.file("two.flac", &flac(1)), "Two", JPEG);
    with_cover(&music.file("svg.flac", &flac(1)), "Svg", b"<svg/>");
    let start = || {
        let local = LocalFiles::new(Some(folder.clone()));
        local.set_folders(vec![music.path().to_owned()]);
        local
    };
    let local = start();
    wait(&local).await;
    let picture = |track: &Track| picture_of(track).map(str::to_owned);
    let kept = picture(&track_named(&local, "One").await).expect("a cover");
    let file = PathBuf::from(kept.strip_prefix("file://").unwrap());
    assert!(file.starts_with(folder.join("art")), "{file:?}");
    assert_eq!(fs::read(&file).unwrap(), JPEG);
    // The two tracks share it, and what is not a JPEG or PNG is not kept.
    assert_eq!(picture(&track_named(&local, "Two").await), Some(kept));
    assert_eq!(picture(&track_named(&local, "Svg").await), None);
    assert_eq!(fs::read_dir(folder.join("art")).unwrap().count(), 1);

    // The next start reads nothing, unless the picture was cleared away.
    drop(local);
    let local = start();
    assert_eq!(wait(&local).await.read, 0);
    // One of the two brings it back for both.
    fs::remove_file(&file).unwrap();
    assert_eq!(again(&local).await.read, 1);
    assert!(file.is_file());

    // So does one that a loss of power left empty.
    fs::write(&file, b"").unwrap();
    assert_eq!(again(&local).await.read, 1);
    assert_eq!(fs::read(&file).unwrap(), JPEG);

    // With the last file that has it gone, so is the picture.
    fs::remove_file(one).unwrap();
    fs::remove_file(music.path().join("two.flac")).unwrap();
    again(&local).await;
    assert!(!file.exists());

    // The music folder holds nothing but the music.
    assert_eq!(fs::read_dir(music.path()).unwrap().count(), 1);
}

#[tokio::test]
async fn a_kept_index_that_was_tampered_with_shows_no_other_file() {
    let (music, cache) = (Scratch::new(), Scratch::new());
    music.file("song.wav", &wav(1));
    let start = || {
        let local = LocalFiles::new(Some(cache.path().to_owned()));
        local.set_folders(vec![music.path().to_owned()]);
        local
    };
    wait(&start()).await;
    let index = cache.path().join("index.json");
    let kept = fs::read_to_string(&index).unwrap();
    let changed = kept
        .replace(r#""cover":null"#, r#""cover":"/etc/passwd""#)
        .replace(
            r#""inside":"nothing""#,
            r#""inside":{"kept":"../../x.jpg"}"#,
        );
    assert!(changed.contains("/etc/passwd") && changed.contains("../../x.jpg"));
    fs::write(&index, changed).unwrap();
    let local = start();
    let mut status = local.subscribe();
    // Also while the walk is not over yet.
    status.wait_for(|status| status.tracks == 1).await.unwrap();
    assert_eq!(picture_of(&track_named(&local, "song").await), None);
    wait(&local).await;
    assert_eq!(picture_of(&track_named(&local, "song").await), None);

    // One that is no index at all is gone without.
    fs::write(&index, "{").unwrap();
    assert_eq!(wait(&start()).await.read, 1);
}

#[tokio::test]
async fn playlists_hold_the_scanned_tracks_they_name() {
    let music = Scratch::new();
    small_library(&music);
    let outside = Scratch::new();
    let secret = outside.file("secret.wav", &wav(1));
    let list = format!(
        "\u{feff}#EXTM3U\r\n#PLAYLIST:On the way\r\n#EXTINF:5,Whatever\r\n\
         ../harbour/a.flac\r\n..\\buses\\CD1\\1.mp3\r\nfile://{}/untagged%20song.wav\r\n\
         ../harbour/a.flac\r\n{}\r\nhttps://example.org/x.mp3\r\n/etc/passwd\r\n",
        music.path().display(),
        secret.display(),
    );
    music.file("lists/way.m3u8", list.as_bytes());
    music.file("lists/stream.m3u8", b"#EXTM3U\nsegment0.ts\n");
    let local = scanned(music.path()).await;

    let lists = section(&local, LibrarySection::Playlists).await;
    let [Item::Playlist(way)] = lists.as_slice() else {
        panic!("one playlist, not {lists:?}")
    };
    assert_eq!(
        (way.title.as_str(), way.track_count),
        ("On the way", Some(4))
    );
    assert!(!way.editable);
    let (_, on_it) = local.playlist(&way.id).await.unwrap();
    assert_eq!(
        titles(&on_it),
        ["Slow Ferry", "Last Stop", "untagged song", "Slow Ferry"]
    );
}

#[tokio::test]
async fn the_newest_files_are_first_on_the_home_page() {
    let music = Scratch::new();
    let now = SystemTime::now();
    for (name, days) in [("old", 30), ("new", 1), ("older", 60)] {
        let path = music.file(&format!("{name}.wav"), &wav(1));
        let file = fs::File::options().write(true).open(path).unwrap();
        let then = now - Duration::from_secs(days * 24 * 60 * 60);
        file.set_modified(then).unwrap();
    }
    let local = scanned(music.path()).await;
    let home = local.home().await.unwrap();
    assert_eq!(names(&home.shelves[0].items), ["new", "old", "older"]);
}

/// The binary may set the folders before its runtime runs, and quitting in
/// the middle of a scan must not wait for it.
#[test]
fn a_scan_needs_no_runtime() {
    let music = Scratch::new();
    music.file("song.wav", &wav(1));
    let local = LocalFiles::new(None);
    local.set_folders(vec![music.path().to_owned()]);
    let started = SystemTime::now();
    while local.status().scanning {
        assert!(started.elapsed().unwrap() < Duration::from_secs(60));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(local.status().tracks, 1);
}
