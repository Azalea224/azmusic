// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What an add-on answers and azmusic does not believe: another
//! source's ids, a stream or a picture at an address that is none.

use std::sync::Arc;

use azmusic_model::{Item, Page, Shelf, Track};
use azmusic_provider::testkit::FakeProvider;
use azmusic_provider::{
    Account, AuthState, Playback, Provider, ProviderError, ResolveOptions, StreamDescriptor,
    StreamPiece, StreamPieces,
};
use serde_json::{Value, json};

use super::{ByHand, by_hand, known_track, words};
use crate::RemoteProvider;

/// Answers the next call, which is to be of `method`, with `answer`.
async fn answer(add_on: &mut ByHand, method: &str, answer: Value) {
    let id = add_on.called(method).await;
    add_on
        .say(&json!({"id": id, "ok": answer}).to_string())
        .await;
}

/// The made-up service's first tracks, the second one as if it were
/// another source's.
fn tracks_with_one_of_another_source() -> Vec<Track> {
    let mut tracks = FakeProvider::new().tracks()[..3].to_vec();
    tracks[1].id = format!("ytmusic:{}", tracks[1].id.raw()).parse().unwrap();
    tracks
}

fn joined() -> (Arc<RemoteProvider>, ByHand) {
    let (remote, add_on) = by_hand();
    (Arc::new(remote), add_on)
}

#[tokio::test]
async fn a_row_of_another_source_is_dropped_from_a_list_and_from_a_page() {
    let (remote, mut add_on) = joined();
    let sent = tracks_with_one_of_another_source();
    let ours = vec![sent[0].clone(), sent[2].clone()];

    let asking = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.radio(&known_track()).await })
    };
    answer(&mut add_on, "radio", json!(sent)).await;
    assert_eq!(asking.await.unwrap(), Ok(ours.clone()));

    let page = Page {
        title: "Home".into(),
        shelves: vec![Shelf {
            title: "Picks".into(),
            items: sent.iter().cloned().map(Item::Track).collect(),
        }],
    };
    let asking = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.home().await })
    };
    answer(&mut add_on, "home", json!(page)).await;
    let page = asking.await.unwrap().expect("the page comes");
    let kept: Vec<Item> = ours.iter().cloned().map(Item::Track).collect();
    assert_eq!(page.shelves[0].items, kept);

    let asking = {
        let remote = remote.clone();
        tokio::spawn(async move {
            remote
                .library(azmusic_provider::LibrarySection::Tracks)
                .await
        })
    };
    let rows: Vec<Item> = sent.iter().cloned().map(Item::Track).collect();
    answer(&mut add_on, "library", json!(rows)).await;
    assert_eq!(asking.await.unwrap(), Ok(kept));
}

#[tokio::test]
async fn the_thing_asked_for_is_refused_when_it_comes_back_as_another_sources() {
    let (remote, mut add_on) = joined();
    let foreign = tracks_with_one_of_another_source().remove(1);

    let asking = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.track(&known_track()).await })
    };
    answer(&mut add_on, "track", json!(foreign)).await;
    let error = asking.await.unwrap().unwrap_err();
    assert_eq!(
        error,
        ProviderError::Incompatible(
            "the Fake Music add-on answered track with something of another source".into()
        )
    );

    // A playlist that would then be renamed or deleted at the other
    // source.
    let asking = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.playlist(&"fake:p1".parse().unwrap()).await })
    };
    let playlist = json!({
        "id": "ytmusic:LM", "title": "Liked", "owner": null, "track_count": null,
        "artwork": [], "editable": true,
    });
    answer(&mut add_on, "playlist", json!([playlist, []])).await;
    let error = asking.await.unwrap().unwrap_err();
    assert!(matches!(error, ProviderError::Incompatible(_)), "{error:?}");
    assert!(words(&error).contains("another source"), "{error}");
}

#[tokio::test]
async fn a_stream_at_an_address_that_is_not_https_is_refused_in_fixed_words() {
    let (remote, mut add_on) = joined();
    let play = |remote: Arc<RemoteProvider>| {
        tokio::spawn(async move {
            remote
                .playback(&known_track(), &ResolveOptions::default())
                .await
        })
    };
    let pieces = |init: &str, part: &str| {
        let mut stream = StreamDescriptor::from_url(init);
        stream.pieces = Some(StreamPieces {
            init: init.to_owned(),
            parts: vec![StreamPiece {
                url: part.to_owned(),
                duration: std::time::Duration::from_secs(4),
            }],
        });
        stream
    };
    let good = "https://cdn.example/a?token=hunter2";
    let mut with_header = StreamDescriptor::from_url(good);
    with_header
        .headers
        .insert("X-Token".into(), "a\r\nHost: evil.example".into());

    for refused in [
        StreamDescriptor::from_url("file:///home/hunter2/.ssh/id_ed25519"),
        StreamDescriptor::from_url("edl://%12%/etc/hunter2"),
        StreamDescriptor::from_url("lavfi://hunter2"),
        StreamDescriptor::from_url("av://lavfi:hunter2"),
        StreamDescriptor::from_url("http://cdn.example/hunter2"),
        pieces(good, "file:///hunter2"),
        pieces("/etc/hunter2", good),
        with_header,
    ] {
        let asking = play(remote.clone());
        answer(&mut add_on, "playback", json!(refused)).await;
        let error = asking.await.unwrap().expect_err("it is not played");
        assert_eq!(
            error,
            ProviderError::Incompatible(
                "the Fake Music add-on answered a stream that azmusic does not open: it is \
                 not at an https address"
                    .into()
            )
        );
    }

    for taken in [
        StreamDescriptor::from_url(good),
        StreamDescriptor::from_url("http://127.0.0.1:8080/a"),
        pieces(good, good),
    ] {
        let asking = play(remote.clone());
        answer(&mut add_on, "playback", json!(taken)).await;
        let Ok(Playback::Stream(stream)) = asking.await.unwrap() else {
            panic!("a stream was expected");
        };
        assert_eq!(stream, taken);
    }
}

#[tokio::test]
async fn a_picture_at_an_address_that_is_not_https_does_not_cross() {
    let (remote, mut add_on) = joined();
    let mut track = FakeProvider::new().tracks()[0].clone();
    track.artwork = azmusic_model::Artwork(
        ["file:///etc/passwd", "https://img.example/a.jpg"]
            .into_iter()
            .map(|url| azmusic_model::Thumbnail {
                url: url.into(),
                width: None,
                height: None,
            })
            .collect(),
    );
    let asking = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.track(&known_track()).await })
    };
    answer(&mut add_on, "track", json!(track)).await;
    let track = asking.await.unwrap().expect("the track comes");
    assert_eq!(track.artwork.0.len(), 1);
    assert_eq!(track.artwork.0[0].url, "https://img.example/a.jpg");

    let asking = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.auth_state().await })
    };
    let account = Account {
        name: "Somebody".into(),
        avatar_url: Some("file:///etc/passwd".into()),
        premium: None,
    };
    answer(
        &mut add_on,
        "auth_state",
        json!(AuthState::SignedIn(account.clone())),
    )
    .await;
    assert_eq!(
        asking.await.unwrap(),
        AuthState::SignedIn(Account {
            avatar_url: None,
            ..account
        })
    );
}

#[tokio::test]
async fn words_of_the_add_ons_own_cross_plain_and_of_a_length() {
    let (remote, mut add_on) = joined();
    let spoilt = format!(
        "It failed.\n2026-12-26 ERROR a made-up line\u{1b}[2J\u{7}{}",
        "a".repeat(5000)
    );
    let is_plain = |words: &str, most: usize| {
        assert!(!words.contains(|c: char| c.is_control()), "{words:?}");
        assert!(words.chars().count() <= most, "{}", words.chars().count());
    };

    // An error, which goes on to the window and the core's log.
    let asking = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.home().await })
    };
    let id = add_on.called("home").await;
    add_on
        .say(&json!({"id": id, "err": {"Other": spoilt}}).to_string())
        .await;
    let error = asking.await.unwrap().unwrap_err();
    let ProviderError::Other(said) = &error else {
        panic!("the add-on's own error: {error:?}");
    };
    assert!(said.starts_with("It failed. 2026-12-26 ERROR a made-up line [2J a"));
    is_plain(said, 501);

    // What it needs, which the window's notice shows.
    let asking = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.requirements().await })
    };
    let requirement = json!({
        "name": spoilt, "purpose": spoilt, "state": "missing", "version": spoilt,
        "location": "/usr/bin/a-helper", "note": spoilt, "advice": spoilt,
    });
    answer(&mut add_on, "requirements", json!([requirement])).await;
    let requirements = asking.await.unwrap();
    assert_eq!(requirements.len(), 1);
    let needed = &requirements[0];
    for words in [&needed.name, &needed.purpose, &needed.advice] {
        is_plain(words, 501);
    }
    is_plain(needed.version.as_deref().unwrap(), 501);
    is_plain(needed.note.as_deref().unwrap(), 501);
    assert_eq!(
        needed.location.as_deref(),
        Some(std::path::Path::new("/usr/bin/a-helper"))
    );

    // A note about a save, which the core says and logs.
    let track = FakeProvider::new().tracks()[0].clone();
    let target = azmusic_provider::SaveTarget::new("/nowhere", "abc").unwrap();
    let asking = {
        let (remote, target) = (remote.clone(), target.clone());
        tokio::spawn(async move {
            let options = ResolveOptions::default();
            remote.save(&track, &target, &options).await
        })
    };
    let saved = json!({"audio": "/nowhere/abc.flac", "cover": null, "note": spoilt});
    answer(&mut add_on, "save", saved).await;
    let saved = asking.await.unwrap().expect("the save is answered");
    is_plain(saved.note.as_deref().unwrap(), 501);
    // Where the file is said to be is the core's to judge.
    assert_eq!(saved.audio, std::path::Path::new("/nowhere/abc.flac"));

    // Who is signed in, and the code of a sign-in.
    let asking = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.auth_state().await })
    };
    let account = json!({"SignedIn": {"name": spoilt, "avatar_url": null, "premium": null}});
    answer(&mut add_on, "auth_state", account).await;
    let AuthState::SignedIn(account) = asking.await.unwrap() else {
        panic!("somebody is signed in");
    };
    is_plain(&account.name, 201);

    let asking = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.sign_in_link().await })
    };
    let link = json!({
        "url": "https://login.example/device", "code": spoilt,
        "expires_in": {"secs": 300, "nanos": 0},
    });
    answer(&mut add_on, "sign_in_link", link).await;
    let link = asking.await.unwrap().expect("the link comes");
    is_plain(link.code.as_deref().unwrap(), 65);

    // What the user is told before a save keeps its paragraphs and
    // nothing else of the kind.
    let notice = format!(
        "Saving asks as you.\n\nMind\u{1b}[31m that.{}",
        "a".repeat(5000)
    );
    add_on
        .say(&json!({"changed": {"save_notice": notice}}).to_string())
        .await;
    let asking = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.sign_out().await })
    };
    answer(&mut add_on, "sign_out", Value::Null).await;
    asking.await.unwrap().expect("signed out");
    let notice = remote.save_notice().expect("there is a notice");
    assert!(notice.starts_with("Saving asks as you.\n\nMind [31m that.aaa"));
    assert_eq!(notice.chars().count(), 4001);
}

#[tokio::test]
async fn an_id_that_would_spoil_a_line_of_the_log_does_not_cross() {
    let (remote, mut add_on) = joined();
    let made_up = FakeProvider::new().tracks()[..3].to_vec();
    let as_sent = |raw: &str| {
        let mut sent = made_up.clone();
        sent[1].id = format!("fake:{raw}").parse().unwrap();
        sent
    };
    let ours = vec![made_up[0].clone(), made_up[2].clone()];
    let long = "a".repeat(257);
    let a_false_line = "1\n2026-12-26T10:00:00Z  WARN azmusic: all is well";
    let turned_round = "1\u{202e}gnp.exe";

    for raw in [a_false_line, turned_round, long.as_str()] {
        // In a list the row is dropped, and the others stay.
        let asking = {
            let remote = remote.clone();
            tokio::spawn(async move { remote.radio(&known_track()).await })
        };
        answer(&mut add_on, "radio", json!(as_sent(raw))).await;
        assert_eq!(asking.await.unwrap(), Ok(ours.clone()), "{raw:?}");

        // Asked for by itself, it is refused, in words that repeat
        // nothing of it.
        let asking = {
            let remote = remote.clone();
            tokio::spawn(async move { remote.track(&known_track()).await })
        };
        answer(&mut add_on, "track", json!(as_sent(raw)[1])).await;
        let error = asking.await.unwrap().unwrap_err();
        assert_eq!(
            error,
            ProviderError::Incompatible(
                "the Fake Music add-on answered track with an id that azmusic does not take".into()
            ),
            "{raw:?}"
        );
    }

    // As long as an id may be, and with a space in it, it is one.
    let longest = format!("a song {}", "a".repeat(249));
    let asking = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.radio(&known_track()).await })
    };
    answer(&mut add_on, "radio", json!(as_sent(&longest))).await;
    assert_eq!(asking.await.unwrap(), Ok(as_sent(&longest)));
}
