// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tests of saving songs to play with no network, of the playlists kept
//! on this computer alone, and of playing a saved song from its file.
//!
//! Every test keeps its songs in a folder of its own under the system's
//! temporary one, and nothing here asks a network anything.

use azmusic_model::{Artwork, Thumbnail};
use azmusic_provider::testkit::{FakePlayer, FakeSave};
use azmusic_provider::{SaveTarget, SavedFile};

use super::*;
use crate::offline::tests::Scratch;
use crate::{OFFLINE_SOURCE, OfflineUsage, SaveNotice, SaveState, Saves};

/// What the made-up service says before it saves, in the tests about
/// that.
const NOTICE: &str = "Saving from Fake Music uses your account there.";

/// A second service that can save: the made-up one's tracks under an id
/// of its own, and if it is given a player, played in that and not in
/// the engine.
struct Other {
    id: ProviderId,
    inner: FakeProvider,
    player: Option<FakePlayer>,
    /// The tracks it was asked to play or to find the stream of.
    asked: Arc<Mutex<Vec<String>>>,
}

impl Other {
    /// The made-up service's track that is this one under its own id.
    fn twin(&self, track: &TrackId) -> TrackId {
        TrackId::new(self.inner.id().clone(), track.raw()).expect("a valid id")
    }
}

#[async_trait::async_trait]
impl Provider for Other {
    fn id(&self) -> &ProviderId {
        &self.id
    }

    fn display_name(&self) -> &str {
        "Other Music"
    }

    fn capabilities(&self) -> azmusic_provider::Capabilities {
        let own_player = self.player.is_some().then_some(Capability::OwnPlayer);
        own_player.into_iter().chain([Capability::Saving]).collect()
    }

    async fn playback(
        &self,
        track: &TrackId,
        options: &ResolveOptions,
    ) -> azmusic_provider::Result<Playback> {
        self.asked
            .lock()
            .expect("not poisoned")
            .push(track.raw().to_owned());
        match &self.player {
            Some(player) => Ok(Playback::Session(player.session(track))),
            None => self.inner.playback(&self.twin(track), options).await,
        }
    }

    async fn save(
        &self,
        track: &Track,
        target: &SaveTarget,
        options: &ResolveOptions,
    ) -> azmusic_provider::Result<SavedFile> {
        let mut twin = track.clone();
        twin.id = self.twin(&track.id);
        self.inner.save(&twin, target, options).await
    }
}

/// An azmusic with a folder to save into, the made-up service, and
/// whatever other sources a test wants.
struct Saving {
    fx: Fixture,
    /// The made-up service, to ask what it was asked and to make its
    /// saves go wrong.
    fake: FakeProvider,
    /// What the second service saves through, when there is one.
    other: FakeProvider,
    /// What the second service was asked to play.
    other_asked: Arc<Mutex<Vec<String>>>,
    events: broadcast::Receiver<Event>,
    scratch: Scratch,
}

/// What a test's azmusic is made of, beside the made-up service.
#[derive(Default)]
struct Setup {
    /// What the made-up service says before it saves.
    notice: Option<&'static str>,
    /// A second service, `other`, which saves.
    other: bool,
    /// The player the second service plays in, if not the engine.
    player: Option<FakePlayer>,
    /// A third, `second`, which does nothing: its songs stand for files
    /// on this computer, which nobody can save.
    second: bool,
    /// How many songs the made-up service has, if more than the usual.
    songs: usize,
}

impl Saving {
    fn new(name: &str) -> Self {
        Self::with(name, Setup::default())
    }

    fn with(name: &str, setup: Setup) -> Self {
        let scratch = Scratch::new(&format!("app-{name}"));
        Self::over(scratch, setup, Settings::default())
    }

    fn over(scratch: Scratch, setup: Setup, mut settings: Settings) -> Self {
        // Five songs and six more, for the tests that want many.
        let more = setup.songs.saturating_sub(5).max(6);
        let catalogue = || FakeProvider::new().with_generated(more);
        let fake = match setup.notice {
            Some(words) => catalogue().with_save_notice(words),
            None => catalogue(),
        };
        let tracks = fake.tracks().to_vec();
        let other = catalogue();
        let other_asked = Arc::<Mutex<Vec<String>>>::default();
        let mut providers = vec![Arc::new(fake.clone()) as Arc<dyn Provider>];
        if setup.other || setup.player.is_some() {
            providers.push(Arc::new(Other {
                id: id("other"),
                inner: other.clone(),
                player: setup.player,
                asked: other_asked.clone(),
            }));
        }
        if setup.second {
            providers.push(Arc::new(Second));
        }
        let engine = Arc::new(NullEngine::new());
        let audio = engine.subscribe();
        let app = App::with_offline(providers, engine.clone(), scratch.folder());
        app.set_delays(Duration::ZERO, Duration::ZERO);
        app.set_save_pace(Duration::ZERO, Duration::from_secs(60));
        settings.playback.autoplay = false;
        app.restore(settings);
        let events = app.subscribe();
        Self {
            fx: Fixture {
                app,
                engine,
                tracks,
                audio,
                asked: Arc::default(),
            },
            fake,
            other,
            other_asked,
            events,
            scratch,
        }
    }

    fn app(&self) -> &App {
        &self.fx.app
    }

    /// The made-up service's track at `index`.
    fn track(&self, index: usize) -> Track {
        self.fx.tracks[index].clone()
    }

    /// The same track of another service.
    fn of(&self, provider: &str, index: usize) -> Track {
        let mut track = self.track(index);
        track.id = TrackId::new(id(provider), track.id.raw()).expect("a valid id");
        track
    }

    async fn send(&mut self, command: Command) {
        self.fx.send(command).await;
    }

    /// Asks for tracks to be saved and waits until nothing more can be.
    async fn save(&mut self, tracks: Vec<Track>) {
        self.send(Command::SaveTracks(tracks)).await;
        self.app().saves_settled().await;
    }

    async fn play(&mut self, tracks: Vec<Track>) {
        self.send(Command::PlayTracks { tracks, start: 0 }).await;
        self.fx.settle().await;
    }

    fn state(&self, track: &Track) -> SaveState {
        self.app().save_state(&track.id)
    }

    /// Everything heard since the last time this was asked.
    fn heard(&mut self) -> Vec<Event> {
        let mut heard = Vec::new();
        loop {
            match self.events.try_recv() {
                Ok(event) => heard.push(event),
                Err(broadcast::error::TryRecvError::Lagged(_)) => {}
                Err(_) => return heard,
            }
        }
    }

    /// The states the tracks were said to be in since the last time this
    /// or [`Saving::heard`] was asked, each as the track's short id and
    /// the state.
    fn said(&mut self) -> Vec<(String, SaveState)> {
        self.heard()
            .into_iter()
            .flat_map(|event| match event {
                Event::SaveChanged { tracks, state } => tracks
                    .iter()
                    .map(|track| (track.raw().to_owned(), state.clone()))
                    .collect(),
                _ => Vec::new(),
            })
            .collect()
    }

    /// What the made-up service was asked to save, by short id.
    fn saves_asked(&self) -> Vec<String> {
        let asked = self.fake.saves_asked();
        asked.iter().map(|(id, _)| id.raw().to_owned()).collect()
    }

    /// What the made-up service was asked the stream of, by short id.
    fn streams_asked(&self) -> Vec<String> {
        let asked = self.fake.asked();
        asked.iter().map(|(id, _)| id.raw().to_owned()).collect()
    }

    /// The address the engine was last given.
    fn loaded(&self) -> String {
        self.fx.engine.loaded_url().expect("something is loaded")
    }

    /// Waits until the engine has been handed what plays next: a saved
    /// file, or a stream that is none.
    async fn queued(&mut self, what: &str, file: bool) {
        for _ in 0..5_000 {
            self.fx.settle().await;
            let queued = self.fx.engine.queued_url();
            if queued.is_some_and(|url| url.starts_with("file:///") == file) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        panic!("waited too long for {what} to be handed to the engine");
    }

    fn offline(&self) -> ProviderId {
        id(OFFLINE_SOURCE)
    }

    /// The one offline playlist there is.
    fn playlist(&self) -> Playlist {
        let mut playlists = self.app().offline_playlists();
        assert_eq!(playlists.len(), 1, "{playlists:?}");
        playlists.remove(0)
    }

    /// The short ids of the tracks an offline playlist lists.
    async fn listed(&self, playlist: &PlaylistId) -> Vec<String> {
        let (_, tracks) = self.app().playlist(playlist).await.expect("the playlist");
        tracks.iter().map(|track| track.id.to_string()).collect()
    }
}

/// Waits until something is so that another thread is to bring about.
async fn until(what: &str, mut so: impl FnMut() -> bool) {
    for _ in 0..5_000 {
        if so() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    panic!("waited too long for {what}");
}

fn short(track: &Track) -> String {
    track.id.raw().to_owned()
}

fn failed(saves: &Saves) -> Vec<(String, String)> {
    saves
        .failed
        .iter()
        .map(|failed| (short(&failed.track), failed.reason.clone()))
        .collect()
}

#[tokio::test]
async fn a_track_is_saved_and_from_then_on_plays_from_its_file() {
    let mut s = Saving::new("saved");
    let track = s.track(0);
    assert_eq!(s.state(&track), SaveState::No);
    assert_eq!(s.app().offline_source(), Some(s.offline()));

    s.save(vec![track.clone()]).await;
    assert_eq!(s.state(&track), SaveState::Saved);
    let heard = s.heard();
    let states: Vec<&SaveState> = heard
        .iter()
        .filter_map(|event| match event {
            Event::SaveChanged { tracks, state } if **tracks == [track.id.clone()] => Some(state),
            _ => None,
        })
        .collect();
    assert_eq!(
        states,
        [&SaveState::Waiting, &SaveState::Saving, &SaveState::Saved]
    );
    assert!(heard.contains(&Event::SavesChanged));
    assert!(heard.contains(&Event::SourceRefreshed(s.offline())));
    assert!(!heard.iter().any(|event| matches!(event, Event::Error(_))));
    // Asked for once, at the quality songs are saved at.
    assert_eq!(
        s.fake.saves_asked(),
        [(track.id.clone(), AudioQuality::High)]
    );
    let saves = s.app().saves();
    assert_eq!((saves.waiting, saves.done, saves.busy()), (0, 1, false));
    assert_eq!(saves.current, None);
    let usage = s.app().offline_usage();
    assert_eq!(usage.songs, 1);
    assert!(usage.bytes > 2_000, "{usage:?}");
    // Audio and a cover, under a name a person can read.
    let names = s.scratch.names();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(names.iter().all(|name| name.contains(&track.title)));

    // Played, it comes from the file, and the service is asked for no
    // stream.
    s.play(vec![track.clone()]).await;
    let loaded = s.loaded();
    assert!(loaded.starts_with("file:///"), "{loaded}");
    assert!(loaded.ends_with(".wav"), "{loaded}");
    assert!(s.streams_asked().is_empty());
    assert_eq!(s.fx.playing(), Some(short(&track)));

    // The Offline source lists it, with the saved cover.
    let saved = s
        .app()
        .library(&s.offline(), LibrarySection::Tracks)
        .await
        .unwrap();
    let [Item::Track(listed)] = saved.as_slice() else {
        panic!("one song is saved, not {saved:?}");
    };
    assert_eq!(listed.id, track.id);
    assert!(listed.artwork.0[0].url.starts_with("file:///"));
}

#[tokio::test]
async fn tracks_are_saved_one_at_a_time_in_the_order_asked() {
    let mut s = Saving::new("order");
    let tracks = [s.track(0), s.track(1), s.track(2)];
    s.fake.set_saves(FakeSave::Waits);
    s.send(Command::SaveTracks(tracks.to_vec())).await;

    for at in 0..3 {
        until("a save to begin", || s.saves_asked().len() == at + 1).await;
        // One is being saved, the ones before it are, the rest wait.
        let states: Vec<SaveState> = tracks.iter().map(|track| s.state(track)).collect();
        let mut expected = vec![SaveState::Saved; at];
        expected.push(SaveState::Saving);
        expected.resize(3, SaveState::Waiting);
        assert_eq!(states, expected);
        let saves = s.app().saves();
        assert_eq!(saves.current.as_ref(), Some(&tracks[at]));
        assert_eq!((saves.waiting, saves.done), (2 - at, at));
        assert!(saves.busy());
        s.fake.let_a_save_go();
        until("the save to end", || {
            s.state(&tracks[at]) == SaveState::Saved
        })
        .await;
    }
    s.app().saves_settled().await;
    assert_eq!(s.saves_asked(), ["t1", "t2", "t3"]);
    assert_eq!(s.app().saves().done, 3);
    assert_eq!(s.app().offline_usage().songs, 3);
    // Newest first in the library.
    let saved = s
        .app()
        .library(&s.offline(), LibrarySection::Tracks)
        .await
        .unwrap();
    let ids: Vec<String> = saved
        .iter()
        .filter_map(|item| item.track().map(short))
        .collect();
    assert_eq!(ids, ["t3", "t2", "t1"]);
}

#[tokio::test(start_paused = true)]
async fn there_is_a_pause_between_two_saves() {
    let mut s = Saving::new("gap");
    let gap = Duration::from_millis(1_500);
    s.app().set_save_pace(gap, Duration::from_secs(60));
    let (first, second) = (s.track(0), s.track(1));
    let begun = tokio::time::Instant::now();
    s.send(Command::SaveTracks(vec![first.clone(), second.clone()]))
        .await;

    until("the first save", || s.state(&first) == SaveState::Saved).await;
    assert!(begun.elapsed() < gap, "the first is saved at once");
    assert_eq!(s.state(&second), SaveState::Waiting);
    assert_eq!(s.saves_asked(), ["t1"]);
    until("the second save", || s.state(&second) == SaveState::Saved).await;
    assert!(begun.elapsed() >= gap, "{:?}", begun.elapsed());
    // And none after the last: there is nothing to wait for.
    let ended = tokio::time::Instant::now();
    s.app().saves_settled().await;
    assert!(ended.elapsed() < gap);
}

#[tokio::test]
async fn a_track_is_not_saved_twice() {
    let mut s = Saving::new("twice");
    let (first, second) = (s.track(0), s.track(1));
    s.fake.set_saves(FakeSave::Waits);
    s.send(Command::SaveTracks(vec![
        first.clone(),
        second.clone(),
        first.clone(),
    ]))
    .await;
    until("a save to begin", || s.saves_asked().len() == 1).await;
    // Asked for again while one is being saved and the other waits.
    s.send(Command::SaveTracks(vec![second.clone(), first.clone()]))
        .await;
    assert_eq!(s.app().saves().waiting, 1);
    s.fake.set_saves(FakeSave::Works);
    s.fake.let_a_save_go();
    s.app().saves_settled().await;
    // And once more now that both are saved.
    s.heard();
    s.save(vec![first.clone(), second.clone()]).await;
    assert_eq!(s.saves_asked(), ["t1", "t2"]);
    assert!(s.heard().is_empty(), "nothing changed, so nothing is said");
    assert_eq!(s.app().offline_usage().songs, 2);
}

#[tokio::test]
async fn saving_is_cancelled_and_leaves_nothing_behind() {
    let mut s = Saving::new("cancel");
    let tracks = [s.track(0), s.track(1), s.track(2)];
    s.fake.set_saves(FakeSave::Waits);
    s.send(Command::SaveTracks(tracks.to_vec())).await;
    until("a save to begin", || s.saves_asked().len() == 1).await;
    assert_eq!(s.scratch.names().len(), 1, "half a song is in hand");
    s.said();

    s.send(Command::CancelSaves).await;
    for track in &tracks {
        assert_eq!(s.state(track), SaveState::No);
    }
    let mut said = s.said();
    said.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        said,
        [
            ("t1".to_owned(), SaveState::No),
            ("t2".to_owned(), SaveState::No),
            ("t3".to_owned(), SaveState::No),
        ]
    );
    s.app().saves_settled().await;
    assert_eq!(s.app().saves(), Saves::default());
    // What the provider had in hand went with the save: it was dropped.
    assert!(s.scratch.names().is_empty());
    assert_eq!(
        s.saves_asked(),
        ["t1"],
        "the ones that waited were not asked for"
    );
    assert_eq!(s.app().offline_usage(), OfflineUsage::default());
    assert!(s.said().is_empty());
    // Cancelling with nothing under way says nothing.
    s.send(Command::CancelSaves).await;
    assert!(s.heard().is_empty());

    // What was saved before is not touched by a cancel.
    s.fake.set_saves(FakeSave::Works);
    s.save(vec![tracks[0].clone()]).await;
    s.fake.set_saves(FakeSave::Waits);
    s.send(Command::SaveTracks(vec![tracks[1].clone()])).await;
    until("a save to begin", || s.saves_asked().len() == 3).await;
    s.send(Command::CancelSaves).await;
    s.app().saves_settled().await;
    assert_eq!(s.state(&tracks[0]), SaveState::Saved);
    assert_eq!(s.state(&tracks[1]), SaveState::No);
    assert_eq!(s.scratch.names().len(), 2);
}

#[tokio::test]
async fn a_saved_track_is_removed_and_plays_from_its_service_again() {
    let mut s = Saving::new("remove");
    let tracks = [s.track(0), s.track(1), s.track(2), s.track(3)];
    s.save(vec![tracks[0].clone()]).await;
    // One saved, one being saved, one waiting, and one that failed.
    s.fake
        .set_save_of(&tracks[3].id, FakeSave::Fails("no".into()));
    s.save(vec![tracks[3].clone()]).await;
    s.fake.set_saves(FakeSave::Waits);
    s.send(Command::SaveTracks(vec![
        tracks[1].clone(),
        tracks[2].clone(),
    ]))
    .await;
    until("a save to begin", || s.saves_asked().len() == 3).await;
    assert!(matches!(s.state(&tracks[3]), SaveState::Failed(_)));
    s.heard();

    let all: Vec<TrackId> = tracks.iter().map(|track| track.id.clone()).collect();
    s.send(Command::RemoveSaved(all)).await;
    s.app().saves_settled().await;
    for track in &tracks {
        assert_eq!(s.state(track), SaveState::No);
    }
    let heard = s.heard();
    assert!(heard.contains(&Event::SourceRefreshed(s.offline())));
    assert!(heard.contains(&Event::SavesChanged));
    let said: Vec<usize> = heard
        .iter()
        .filter_map(|event| match event {
            Event::SaveChanged {
                tracks,
                state: SaveState::No,
            } => Some(tracks.len()),
            _ => None,
        })
        .collect();
    assert_eq!(said, [4], "said once, of all four");
    assert_eq!(s.app().saves(), Saves::default());
    assert_eq!(s.app().offline_usage(), OfflineUsage::default());
    assert!(s.scratch.names().is_empty());

    s.play(vec![tracks[0].clone()]).await;
    assert_eq!(s.streams_asked(), ["t1"]);
    assert!(!s.loaded().starts_with("file:"));
    // Removing what is not saved is no failure and says nothing.
    s.heard();
    s.send(Command::RemoveSaved(vec![tracks[0].id.clone()]))
        .await;
    let about_saving = |event: &Event| {
        matches!(
            event,
            Event::SaveChanged { .. } | Event::SavesChanged | Event::SourceRefreshed(_)
        )
    };
    assert!(!s.heard().iter().any(about_saving));
}

#[tokio::test]
async fn songs_a_source_does_not_save_are_told_and_not_counted_against_it() {
    let mut s = Saving::new("refusals");
    let tracks: Vec<Track> = (0..6).map(|at| s.track(at)).collect();
    for track in &tracks[..4] {
        s.fake
            .set_save_of(&track.id, FakeSave::Refuses("For listening only.".into()));
    }
    s.save(tracks.clone()).await;

    // Four in a row, and the two after them are saved all the same.
    assert_eq!(s.saves_asked(), ["t1", "t2", "t3", "t4", "t5", "g1"]);
    let saves = s.app().saves();
    assert_eq!((saves.waiting, saves.done, saves.busy()), (0, 2, false));
    let failures = failed(&saves);
    assert_eq!(failures.len(), 4);
    for (at, (track, reason)) in failures.iter().enumerate() {
        assert_eq!(track, &short(&tracks[at]));
        assert_eq!(reason, "For listening only.");
        assert_eq!(s.state(&tracks[at]), SaveState::Failed(reason.clone()));
    }
    assert_eq!(s.state(&tracks[4]), SaveState::Saved);
    assert_eq!(s.state(&tracks[5]), SaveState::Saved);
    // The user hears of the first, as of any song that was not saved.
    let errors: Vec<String> = s
        .heard()
        .into_iter()
        .filter_map(|event| match event {
            Event::Error(message) => Some(message),
            _ => None,
        })
        .collect();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("For listening only."), "{}", errors[0]);
}

#[tokio::test]
async fn a_song_a_source_does_not_save_does_not_break_a_row_of_failures() {
    let mut s = Saving::new("refusal-between");
    let tracks: Vec<Track> = (0..6).map(|at| s.track(at)).collect();
    s.fake
        .set_saves(FakeSave::Fails("the service said no".into()));
    s.fake.set_save_of(
        &tracks[1].id,
        FakeSave::Refuses("For listening only.".into()),
    );
    s.save(tracks.clone()).await;

    // Two failures, a song that is not for saving, and the third failure
    // ends it: the source was asked three times and said no each time.
    assert_eq!(s.saves_asked(), ["t1", "t2", "t3", "t4"]);
    let failures = failed(&s.app().saves());
    assert_eq!(failures.len(), 6);
    assert_eq!(failures[1].1, "For listening only.");
    assert!(failures[4].1.starts_with("Not tried"), "{}", failures[4].1);
    assert!(failures[5].1.starts_with("Not tried"), "{}", failures[5].1);
}

#[tokio::test]
async fn three_failures_in_a_row_end_the_batch_and_the_first_is_told() {
    let mut s = Saving::new("failures");
    let tracks: Vec<Track> = (0..5).map(|at| s.track(at)).collect();
    s.fake
        .set_saves(FakeSave::Fails("the service said no".into()));
    s.save(tracks.clone()).await;

    assert_eq!(s.saves_asked(), ["t1", "t2", "t3"], "the rest is not tried");
    let saves = s.app().saves();
    assert_eq!((saves.waiting, saves.done, saves.busy()), (0, 0, false));
    let failures = failed(&saves);
    assert_eq!(failures.len(), 5);
    for (at, (track, reason)) in failures.iter().enumerate() {
        assert_eq!(track, &short(&tracks[at]));
        let not_tried = reason.starts_with("Not tried");
        assert_eq!(not_tried, at >= 3, "{reason}");
        assert_eq!(s.state(&tracks[at]), SaveState::Failed(reason.clone()));
    }
    assert!(failures[0].1.contains("the service said no"));
    // One message for the lot, about the first.
    let errors: Vec<String> = s
        .heard()
        .into_iter()
        .filter_map(|event| match event {
            Event::Error(message) => Some(message),
            _ => None,
        })
        .collect();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains(&tracks[0].title), "{}", errors[0]);
    assert!(errors[0].contains("the service said no"));
    assert!(s.scratch.names().is_empty());

    // Asked again, they are tried again, and the next batch tells its
    // own first failure.
    s.fake.set_saves(FakeSave::Works);
    s.fake
        .set_save_of(&tracks[4].id, FakeSave::Fails("still no".into()));
    s.save(tracks.clone()).await;
    let saves = s.app().saves();
    assert_eq!(saves.done, 4);
    assert_eq!(
        failed(&saves),
        [("t5".to_owned(), "still no".to_owned())],
        "what was saved is no longer listed as failed"
    );
    let errors = s
        .heard()
        .into_iter()
        .filter(|event| matches!(event, Event::Error(_)))
        .count();
    assert_eq!(errors, 1);
}

#[tokio::test]
async fn what_a_source_says_of_a_saved_song_is_passed_on_once_a_batch() {
    let mut s = Saving::new("noted");
    let tracks: Vec<Track> = (0..3).map(|at| s.track(at)).collect();
    s.fake
        .set_saves(FakeSave::Noted("It came at less than asked.".into()));
    s.save(tracks.clone()).await;

    // Saved all the same: it is no failure.
    let saves = s.app().saves();
    assert_eq!((saves.waiting, saves.done, saves.busy()), (0, 3, false));
    assert!(failed(&saves).is_empty());
    for track in &tracks {
        assert_eq!(s.state(track), SaveState::Saved);
    }
    // One message for the lot, about the first.
    let said = |s: &mut Saving| -> Vec<String> {
        s.heard()
            .into_iter()
            .filter_map(|event| match event {
                Event::Error(message) => Some(message),
                _ => None,
            })
            .collect()
    };
    let messages = said(&mut s);
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(messages[0].contains(&tracks[0].title), "{}", messages[0]);
    assert!(messages[0].contains("was saved for offline"));
    assert!(messages[0].ends_with("It came at less than asked."));

    // The next batch says its own, and a song with nothing to say about
    // it says nothing.
    let more: Vec<Track> = (3..5).map(|at| s.track(at)).collect();
    s.fake.set_save_of(&more[0].id, FakeSave::Works);
    s.save(more.clone()).await;
    let messages = said(&mut s);
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(messages[0].contains(&more[1].title), "{}", messages[0]);
}

#[tokio::test]
async fn failures_that_are_not_in_a_row_do_not_end_the_batch() {
    let mut s = Saving::new("apart");
    let tracks: Vec<Track> = (0..7).map(|at| s.track(at)).collect();
    for at in [0, 1, 3, 4, 6] {
        s.fake
            .set_save_of(&tracks[at].id, FakeSave::Fails("no".into()));
    }
    s.save(tracks.clone()).await;
    assert_eq!(s.saves_asked().len(), 7, "every one was tried");
    let saves = s.app().saves();
    assert_eq!(saves.done, 2);
    assert_eq!(saves.failed.len(), 5);
    let errors = s
        .heard()
        .into_iter()
        .filter(|event| matches!(event, Event::Error(_)))
        .count();
    assert_eq!(errors, 1, "only the first failure is a message");
}

#[tokio::test]
async fn a_provider_that_does_not_do_as_it_was_told_is_not_believed() {
    let mut s = Saving::new("unbelieved");
    let (outside, link, empty, fine) = (s.track(0), s.track(1), s.track(2), s.track(3));
    s.fake.set_save_of(&outside.id, FakeSave::Outside);
    s.fake.set_save_of(&link.id, FakeSave::Link);
    s.fake.set_save_of(&empty.id, FakeSave::Empty);
    // One at a time, so that three in a row do not end the batch.
    for track in [&outside, &link, &empty] {
        s.save(vec![track.clone()]).await;
        let SaveState::Failed(reason) = s.state(track) else {
            panic!("{} was believed", track.title);
        };
        assert!(reason.contains("Fake Music"), "{reason}");
        assert!(
            s.scratch.names().is_empty(),
            "{:?} was left behind",
            s.scratch.names()
        );
        // Played, it is asked of its service as any unsaved song is.
        s.play(vec![track.clone()]).await;
        assert!(!s.loaded().starts_with("file:"));
    }
    assert_eq!(s.app().offline_usage(), OfflineUsage::default());
    // What the provider wrote beside the folder is not azmusic's to
    // remove, and was not.
    let beside: Vec<String> = std::fs::read_dir(s.scratch.folder())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".wav"))
        .collect();
    assert_eq!(beside.len(), 2, "{beside:?}");
    // The Offline source was not switched on for nothing.
    assert!(
        !s.app()
            .settings()
            .sources
            .enabled
            .contains(&"offline".into())
    );

    s.save(vec![fine.clone()]).await;
    assert_eq!(s.state(&fine), SaveState::Saved);
}

#[tokio::test]
async fn a_save_that_takes_too_long_is_given_up() {
    let mut s = Saving::new("too-long");
    let (stuck, next) = (s.track(0), s.track(1));
    s.app()
        .set_save_pace(Duration::ZERO, Duration::from_millis(40));
    s.fake.set_save_of(&stuck.id, FakeSave::Waits);
    s.save(vec![stuck.clone(), next.clone()]).await;
    let SaveState::Failed(reason) = s.state(&stuck) else {
        panic!("a save that never ends was waited for");
    };
    assert!(reason.contains("too long"), "{reason}");
    // The next one is saved all the same, and nothing of the first is
    // left.
    assert_eq!(s.state(&next), SaveState::Saved);
    assert_eq!(s.scratch.names().len(), 2);
}

#[tokio::test]
async fn a_source_that_is_off_or_cannot_save_is_asked_nothing() {
    let mut s = Saving::with(
        "not-asked",
        Setup {
            other: true,
            second: true,
            ..Setup::default()
        },
    );
    // `other` can save and is switched off; `second` is on and cannot.
    s.send(Command::SetSourceEnabled {
        provider: id("second"),
        on: true,
    })
    .await;
    let (off, unable, unknown) = (s.of("other", 0), s.of("second", 1), s.of("nobody", 2));
    s.save(vec![off.clone(), unable.clone(), unknown.clone()])
        .await;

    assert!(s.other.saves_asked().is_empty());
    assert_eq!(
        s.state(&off),
        SaveState::Failed("Other Music is switched off.".into())
    );
    assert_eq!(
        s.state(&unable),
        SaveState::Failed("Second Music cannot save songs to play offline.".into())
    );
    assert!(matches!(s.state(&unknown), SaveState::Failed(_)));
    assert!(s.scratch.names().is_empty());

    // Switched on, it is asked.
    s.send(Command::SetSourceEnabled {
        provider: id("other"),
        on: true,
    })
    .await;
    s.save(vec![off.clone()]).await;
    assert_eq!(s.state(&off), SaveState::Saved);
    assert_eq!(s.other.saves_asked().len(), 1);
}

#[tokio::test]
async fn a_saved_file_removed_behind_azmusics_back_is_forgotten_and_the_service_asked() {
    let mut s = Saving::new("gone");
    let track = s.track(0);
    s.save(vec![track.clone()]).await;
    for name in s.scratch.names() {
        if name.ends_with(".wav") {
            std::fs::remove_file(s.scratch.files().join(name)).unwrap();
        }
    }
    // Nobody has looked yet.
    assert_eq!(s.state(&track), SaveState::Saved);
    s.heard();

    s.play(vec![track.clone()]).await;
    assert_eq!(s.streams_asked(), ["t1"]);
    assert!(!s.loaded().starts_with("file:"));
    assert_eq!(s.fx.playing(), Some("t1".into()));
    assert_eq!(s.state(&track), SaveState::No);
    let heard = s.heard();
    assert!(heard.contains(&Event::SaveChanged {
        tracks: [track.id.clone()].into(),
        state: SaveState::No,
    }));
    assert!(heard.contains(&Event::SourceRefreshed(s.offline())));
    assert!(!heard.iter().any(|event| matches!(event, Event::Error(_))));
    assert_eq!(s.app().offline_usage(), OfflineUsage::default());
    assert!(s.scratch.names().is_empty(), "its cover went with it");
}

#[tokio::test]
async fn a_saved_track_of_a_service_with_its_own_player_plays_in_the_engine() {
    let player = FakePlayer::new();
    let mut s = Saving::with(
        "own-player",
        Setup {
            player: Some(player.clone()),
            ..Setup::default()
        },
    );
    s.send(Command::SetSourceEnabled {
        provider: id("other"),
        on: true,
    })
    .await;
    let (saved, not_saved, lost) = (s.of("other", 0), s.of("other", 1), s.of("other", 3));
    s.save(vec![saved.clone(), lost.clone()]).await;
    assert_eq!(s.state(&saved), SaveState::Saved);
    assert_eq!(s.state(&lost), SaveState::Saved);
    let asked = |s: &Saving| s.other_asked.lock().unwrap().clone();

    // The saved one plays in the engine from its file; the service's
    // player is not asked, before its turn or at it.
    s.play(vec![s.track(2), saved.clone(), not_saved.clone()])
        .await;
    s.send(Command::Next).await;
    s.fx.settle().await;
    assert!(s.loaded().starts_with("file:///"), "{}", s.loaded());
    assert!(!s.app().snapshot().own_player);
    assert!(asked(&s).is_empty());
    assert!(player.take_commands().is_empty());
    // The one after it is not saved, and plays in the player as before.
    s.send(Command::Next).await;
    s.fx.settle().await;
    assert_eq!(asked(&s), ["t2"]);
    assert!(s.app().snapshot().own_player);

    // One whose file has gone is the player's again, asked when it is
    // its turn and not before.
    for name in s.scratch.names() {
        std::fs::remove_file(s.scratch.files().join(name)).unwrap();
    }
    s.play(vec![s.track(2), lost.clone()]).await;
    s.fx.settle().await;
    assert_eq!(asked(&s), ["t2"], "not asked ahead of its turn");
    s.send(Command::Next).await;
    s.fx.settle().await;
    assert_eq!(asked(&s), ["t2", "t4"]);
    assert!(s.app().snapshot().own_player);
    assert_eq!(s.state(&lost), SaveState::No);
    let errors = |event: &Event| matches!(event, Event::Error(_));
    assert!(!s.heard().iter().any(errors));
}

#[tokio::test]
async fn the_track_that_follows_plays_from_its_file_once_it_is_saved() {
    let mut s = Saving::new("follows");
    let (first, second, third) = (s.track(0), s.track(1), s.track(2));
    s.play(vec![first.clone(), second.clone(), third.clone()])
        .await;
    s.queued("the next stream", false).await;
    assert_eq!(s.streams_asked(), ["t1", "t2"]);

    // Saved while it waits its turn: the stream kept for it is dropped,
    // and the file is what the engine is handed.
    s.save(vec![second.clone(), third.clone()]).await;
    s.queued("the saved file", true).await;
    s.send(Command::Next).await;
    s.fx.settle().await;
    assert!(s.loaded().starts_with("file:///"), "{}", s.loaded());
    assert_eq!(s.fx.playing(), Some("t2".into()));
    // Nothing more of the queue was asked about because of the saves.
    s.queued("the saved file of the one after", true).await;
    assert_eq!(s.streams_asked(), ["t1", "t2"]);

    // Removed while it follows, the one after is the service's again.
    s.send(Command::RemoveSaved(vec![third.id.clone()])).await;
    s.queued("the stream of the one no longer saved", false)
        .await;
    assert_eq!(s.streams_asked(), ["t1", "t2", "t3"]);
}

#[tokio::test]
async fn an_offline_playlist_mixes_sources_and_saves_what_can_be_saved() {
    let mut s = Saving::with(
        "playlist",
        Setup {
            other: true,
            second: true,
            ..Setup::default()
        },
    );
    for provider in ["other", "second"] {
        s.send(Command::SetSourceEnabled {
            provider: id(provider),
            on: true,
        })
        .await;
    }
    // A song of each: two that can be saved and a file of this
    // computer's, which cannot and need not be.
    let (a, b, file) = (s.track(0), s.of("other", 1), s.of("second", 2));
    s.heard();
    s.send(Command::CreateOfflinePlaylist {
        title: " On the road ".into(),
        tracks: vec![a.clone(), file.clone(), b.clone()],
    })
    .await;
    s.app().saves_settled().await;

    let playlist = s.playlist();
    assert_eq!(playlist.title, "On the road");
    assert_eq!(playlist.id.provider(), &s.offline());
    assert_eq!(playlist.track_count, Some(3));
    assert!(playlist.editable);
    let heard = s.heard();
    let made = heard.iter().find_map(|event| match event {
        Event::PlaylistCreated(made) => Some(made.id.clone()),
        _ => None,
    });
    assert_eq!(made, Some(playlist.id.clone()));
    assert_eq!(
        s.listed(&playlist.id).await,
        ["fake:t1", "second:t3", "other:t2"]
    );
    // What can be saved was; the file was asked nothing and is no
    // failure.
    assert_eq!(s.state(&a), SaveState::Saved);
    assert_eq!(s.state(&b), SaveState::Saved);
    assert_eq!(s.state(&file), SaveState::No);
    assert!(s.app().saves().failed.is_empty());
    assert_eq!((s.saves_asked().len(), s.other.saves_asked().len()), (1, 1));
    assert!(!heard.iter().any(|event| matches!(event, Event::Error(_))));

    // Added to: once each, and the new one is saved.
    let c = s.track(3);
    s.send(Command::AddToOfflinePlaylist {
        playlist: playlist.id.clone(),
        tracks: vec![a.clone(), c.clone()],
    })
    .await;
    s.app().saves_settled().await;
    assert!(
        s.heard()
            .contains(&Event::PlaylistChanged(playlist.id.clone()))
    );
    assert_eq!(
        s.listed(&playlist.id).await,
        ["fake:t1", "second:t3", "other:t2", "fake:t4"]
    );
    assert_eq!(s.state(&c), SaveState::Saved);
    assert_eq!(
        s.saves_asked(),
        ["t1", "t4"],
        "the one saved is not saved again"
    );

    // The commands every source's playlists take reach it too.
    s.send(Command::EditPlaylist {
        playlist: playlist.id.clone(),
        title: Some("Road".into()),
        description: None,
    })
    .await;
    assert!(s.heard().contains(&Event::PlaylistEdited {
        playlist: playlist.id.clone(),
        title: Some("Road".into()),
        description: None,
    }));
    assert_eq!(s.playlist().title, "Road");
    s.send(Command::RemoveFromPlaylist {
        playlist: playlist.id.clone(),
        tracks: vec![a.id.clone()],
    })
    .await;
    assert!(
        s.heard()
            .contains(&Event::PlaylistChanged(playlist.id.clone()))
    );
    assert_eq!(
        s.listed(&playlist.id).await,
        ["second:t3", "other:t2", "fake:t4"]
    );
    assert_eq!(s.state(&a), SaveState::Saved, "taken out, and still saved");
    // By id alone, a track the library has seen can be added.
    s.send(Command::AddToPlaylist {
        playlist: playlist.id.clone(),
        tracks: vec![a.id.clone()],
    })
    .await;
    assert!(
        s.heard()
            .contains(&Event::PlaylistChanged(playlist.id.clone()))
    );
    assert_eq!(s.listed(&playlist.id).await.last().unwrap(), "fake:t1");
    // One it has never seen is an id and nothing else.
    let unseen = s.track(4);
    let refused = s
        .app()
        .dispatch(Command::AddToPlaylist {
            playlist: playlist.id.clone(),
            tracks: vec![unseen.id.clone()],
        })
        .await;
    assert!(refused.is_err());
    assert!(matches!(s.heard().as_slice(), [Event::Error(_)]));

    // A second one through the command every source takes.
    s.send(Command::CreatePlaylist {
        provider: s.offline(),
        title: "Second".into(),
        description: "not kept".into(),
        privacy: azmusic_provider::PlaylistPrivacy::Public,
        tracks: vec![b.id.clone()],
    })
    .await;
    let second = s.app().offline_playlists().remove(0);
    assert_eq!(
        (second.title.as_str(), second.track_count),
        ("Second", Some(1))
    );
    assert!(s.heard().contains(&Event::PlaylistCreated(second.clone())));

    // Deleted, with nothing that was saved removed.
    let files = s.scratch.names();
    for gone in [&second.id, &playlist.id] {
        s.send(Command::DeletePlaylist(gone.clone())).await;
        assert!(s.heard().contains(&Event::PlaylistDeleted(gone.clone())));
    }
    assert!(s.app().offline_playlists().is_empty());
    assert_eq!(s.scratch.names(), files);
    assert_eq!(s.app().offline_usage().songs, 3);
}

#[tokio::test]
async fn the_offline_source_is_switched_on_once_when_the_library_first_holds_something() {
    // With no source named in the settings the first one is on, and
    // stays on beside the new one.
    let mut s = Saving::with(
        "switch-on",
        Setup {
            second: true,
            ..Setup::default()
        },
    );
    assert!(s.app().settings().sources.enabled.is_empty());
    let on = |s: &Saving| -> Vec<(String, bool, bool)> { listed(s.app()) };
    assert_eq!(
        on(&s),
        [
            ("fake".into(), true, true),
            ("second".into(), false, false),
            ("offline".into(), false, false)
        ]
    );
    s.heard();
    s.save(vec![s.track(0)]).await;
    assert_eq!(s.app().settings().sources.enabled, ["fake", "offline"]);
    assert_eq!(
        on(&s),
        [
            ("fake".into(), true, true),
            ("second".into(), false, false),
            ("offline".into(), true, false)
        ]
    );
    let heard = s.heard();
    assert!(heard.contains(&Event::SettingsChanged));
    assert!(
        !heard.contains(&Event::SourceChanged),
        "the window stays where it is"
    );

    // Switched off by the user, it stays off whatever is saved next.
    s.send(Command::SetSourceEnabled {
        provider: s.offline(),
        on: false,
    })
    .await;
    s.save(vec![s.track(1)]).await;
    s.send(Command::CreateOfflinePlaylist {
        title: "More".into(),
        tracks: vec![s.track(2)],
    })
    .await;
    s.app().saves_settled().await;
    assert_eq!(s.app().settings().sources.enabled, ["fake"]);
    assert_eq!(s.app().offline_usage().songs, 3);
}

#[tokio::test]
async fn switching_the_offline_source_on_leaves_the_sources_that_were_named_on() {
    let scratch = Scratch::new("app-switch-on-named");
    let mut settings = Settings::default();
    // Named in another order than they are listed in, with one that is
    // no source of this run.
    settings.sources.enabled = vec!["second".into(), "elsewhere".into(), "fake".into()];
    let setup = Setup {
        second: true,
        ..Setup::default()
    };
    let mut s = Saving::over(scratch, setup, settings);
    // A playlist is enough: the library holds something.
    s.send(Command::CreateOfflinePlaylist {
        title: "Empty".into(),
        tracks: Vec::new(),
    })
    .await;
    assert_eq!(
        s.app().settings().sources.enabled,
        ["elsewhere", "fake", "second", "offline"]
    );
    let on: Vec<(String, bool)> = listed(s.app())
        .into_iter()
        .map(|(id, on, _)| (id, on))
        .collect();
    assert_eq!(
        on,
        [
            ("fake".into(), true),
            ("second".into(), true),
            ("offline".into(), true)
        ]
    );
}

#[tokio::test]
async fn songs_are_saved_at_the_quality_the_settings_name() {
    let mut s = Saving::new("quality");
    assert_eq!(s.app().settings().offline.quality, AudioQuality::High);
    s.send(Command::SetAudioQuality(AudioQuality::Low)).await;
    s.save(vec![s.track(0)]).await;
    s.heard();
    s.send(Command::SetOfflineQuality(AudioQuality::Normal))
        .await;
    assert_eq!(s.heard(), [Event::SettingsChanged]);
    s.save(vec![s.track(1)]).await;
    let asked: Vec<AudioQuality> = s
        .fake
        .saves_asked()
        .into_iter()
        .map(|(_, quality)| quality)
        .collect();
    // Not the quality songs are played at, which is another setting.
    assert_eq!(asked, [AudioQuality::High, AudioQuality::Normal]);

    // Kept with the rest of the settings.
    let settings = s.app().settings();
    let text = settings.to_toml().unwrap();
    assert!(text.contains("[offline]"), "{text}");
    assert_eq!(Settings::from_toml(&text).unwrap(), settings);
    // And settings brought from the old application, which knew nothing
    // of saving, leave it as it is.
    s.send(Command::ImportSettings(Box::default())).await;
    assert_eq!(s.app().settings().offline.quality, AudioQuality::Normal);
}

fn notice_setup() -> Setup {
    Setup {
        notice: Some(NOTICE),
        other: true,
        ..Setup::default()
    }
}

#[tokio::test]
async fn a_source_with_something_to_say_first_saves_nothing_until_the_user_agrees() {
    let mut s = Saving::with("notice", notice_setup());
    s.send(Command::SetSourceEnabled {
        provider: id("other"),
        on: true,
    })
    .await;
    assert_eq!(s.app().save_notice(), None);
    let (held, also_held, free) = (s.track(0), s.track(1), s.of("other", 2));
    s.heard();
    s.save(vec![held.clone(), free.clone(), also_held.clone()])
        .await;

    // The other source's song is not held up by it.
    assert_eq!(s.state(&free), SaveState::Saved);
    assert_eq!(s.state(&held), SaveState::Waiting);
    assert_eq!(s.state(&also_held), SaveState::Waiting);
    assert!(s.saves_asked().is_empty(), "nothing was asked of it");
    let notice = SaveNotice {
        provider: id("fake"),
        name: "Fake Music".into(),
        words: NOTICE.into(),
        waiting: 2,
    };
    assert_eq!(s.app().save_notice(), Some(notice.clone()));
    let heard = s.heard();
    let changes = heard
        .iter()
        .filter(|event| event == &&Event::SaveNoticeChanged)
        .count();
    assert_eq!(changes, 1, "said once, when it came up");
    let saves = s.app().saves();
    assert_eq!((saves.waiting, saves.done), (2, 1));

    // One more of them, and the notice counts it.
    let third = s.track(3);
    s.save(vec![third.clone()]).await;
    assert_eq!(s.app().save_notice().map(|notice| notice.waiting), Some(3));
    assert_eq!(
        s.heard()
            .iter()
            .filter(|event| event == &&Event::SaveNoticeChanged)
            .count(),
        1
    );

    // Agreed: kept in the settings, and the songs are saved.
    s.send(Command::AnswerSaveNotice {
        provider: id("fake"),
        agreed: true,
    })
    .await;
    s.app().saves_settled().await;
    assert_eq!(s.app().settings().offline.agreed, ["fake"]);
    assert_eq!(s.app().save_notice(), None);
    for track in [&held, &also_held, &third] {
        assert_eq!(s.state(track), SaveState::Saved);
    }
    assert_eq!(s.saves_asked(), ["t1", "t2", "t4"]);
    let heard = s.heard();
    assert!(heard.contains(&Event::SaveNoticeChanged));
    assert!(heard.contains(&Event::SettingsChanged));
    // From then on nothing is asked of the user.
    let later = s.track(4);
    s.save(vec![later.clone()]).await;
    assert_eq!(s.state(&later), SaveState::Saved);
    assert!(!s.heard().contains(&Event::SaveNoticeChanged));

    // And that is remembered by the settings, in another azmusic.
    let text = s.app().settings().to_toml().unwrap();
    let kept = Settings::from_toml(&text).unwrap();
    assert_eq!(kept.offline.agreed, ["fake"]);
    let scratch = Scratch::new("app-notice-again");
    let mut again = Saving::over(scratch, notice_setup(), kept);
    let track = again.track(0);
    again.save(vec![track.clone()]).await;
    assert_eq!(again.state(&track), SaveState::Saved);
    assert_eq!(again.app().save_notice(), None);
}

#[tokio::test]
async fn saying_no_to_a_source_drops_its_songs_and_asks_again_next_time() {
    let mut s = Saving::with("notice-no", notice_setup());
    let (first, second) = (s.track(0), s.track(1));
    s.send(Command::CreateOfflinePlaylist {
        title: "Kept".into(),
        tracks: vec![first.clone(), second.clone()],
    })
    .await;
    s.app().saves_settled().await;
    assert_eq!(s.app().save_notice().map(|notice| notice.waiting), Some(2));
    s.heard();

    s.send(Command::AnswerSaveNotice {
        provider: id("fake"),
        agreed: false,
    })
    .await;
    s.app().saves_settled().await;
    assert_eq!(s.app().save_notice(), None);
    assert_eq!(s.state(&first), SaveState::No);
    assert_eq!(s.state(&second), SaveState::No);
    assert_eq!(s.app().saves(), Saves::default());
    assert!(s.saves_asked().is_empty());
    assert!(s.app().settings().offline.agreed.is_empty());
    let heard = s.heard();
    assert!(heard.contains(&Event::SaveNoticeChanged));
    assert!(heard.contains(&Event::SavesChanged));
    assert!(!heard.contains(&Event::SettingsChanged));
    // The playlist keeps them: they play from the service.
    let playlist = s.playlist();
    assert_eq!(s.listed(&playlist.id).await, ["fake:t1", "fake:t2"]);

    // Asked for again, the user is asked again.
    s.save(vec![first.clone()]).await;
    assert_eq!(s.state(&first), SaveState::Waiting);
    assert_eq!(s.app().save_notice().map(|notice| notice.waiting), Some(1));
    // A "no" about a source that asked nothing changes nothing.
    s.send(Command::AnswerSaveNotice {
        provider: id("other"),
        agreed: false,
    })
    .await;
    assert_eq!(s.state(&first), SaveState::Waiting);
    // Cancelling drops what is held, and the notice with it.
    s.send(Command::CancelSaves).await;
    assert_eq!(s.app().save_notice(), None);
    assert_eq!(s.state(&first), SaveState::No);
}

#[tokio::test]
async fn closing_azmusic_gives_up_the_save_under_way() {
    let mut s = Saving::new("shut-down");
    s.fake.set_saves(FakeSave::Waits);
    s.send(Command::SaveTracks(vec![s.track(0), s.track(1)]))
        .await;
    until("a save to begin", || s.saves_asked().len() == 1).await;
    assert_eq!(s.scratch.names().len(), 1);

    s.app().shut_down().await;
    assert!(
        s.scratch.names().is_empty(),
        "what was in hand is cleared away"
    );
    assert!(!s.app().saves().busy());
    assert_eq!(s.app().offline_usage(), OfflineUsage::default());
}

#[tokio::test]
async fn a_save_asked_for_after_azmusic_closed_asks_no_source() {
    let mut s = Saving::new("after-shut-down");
    s.app().shut_down().await;

    s.send(Command::SaveTracks(vec![s.track(0), s.track(1)]))
        .await;
    tokio::task::yield_now().await;
    assert!(s.saves_asked().is_empty());
    assert!(!s.app().saves().busy());
    assert!(s.scratch.names().is_empty());
}

#[tokio::test]
async fn without_a_folder_nothing_is_saved_and_the_commands_say_so() {
    let mut fx = Fixture::new();
    let track = fx.tracks[0].clone();
    let mut events = fx.app.subscribe();
    assert_eq!(fx.app.offline_source(), None);
    assert!(listed(&fx.app).iter().all(|(id, ..)| id != OFFLINE_SOURCE));

    let playlist: PlaylistId = "offline:0000000000000000".parse().unwrap();
    for command in [
        Command::SaveTracks(vec![track.clone()]),
        Command::RemoveSaved(vec![track.id.clone()]),
        Command::CreateOfflinePlaylist {
            title: "One".into(),
            tracks: Vec::new(),
        },
        Command::AddToOfflinePlaylist {
            playlist,
            tracks: vec![track.clone()],
        },
    ] {
        let answer = fx.app.dispatch(command).await;
        assert!(
            matches!(answer, Err(CoreError::NoOfflineLibrary)),
            "{answer:?}"
        );
        assert!(matches!(events.try_recv(), Ok(Event::Error(_))));
    }
    // Cancelling nothing is no failure.
    fx.send(Command::CancelSaves).await;
    assert_eq!(fx.app.save_state(&track.id), SaveState::No);
    assert_eq!(fx.app.saves(), Saves::default());
    assert_eq!(fx.app.save_notice(), None);
    assert!(fx.app.offline_playlists().is_empty());
    assert_eq!(fx.app.offline_usage(), OfflineUsage::default());
    // And it plays as it always did.
    fx.send(Command::PlayTracks {
        tracks: vec![track],
        start: 0,
    })
    .await;
    assert_eq!(fx.playing(), Some("t1".into()));
}

#[tokio::test]
async fn a_second_azmusic_runs_without_the_folder_the_first_has_open() {
    let first = Saving::new("two");
    let second = App::with_offline(
        [Arc::new(FakeProvider::new()) as Arc<dyn Provider>],
        Arc::new(NullEngine::new()),
        first.scratch.folder(),
    );
    assert_eq!(second.offline_source(), None);
    assert_eq!(listed(&second).len(), 1);
    // Which is how an extra one is meant to run, so nothing is said.
    let (_, early) = second.subscribe_from_the_start();
    assert!(early.is_empty(), "{early:?}");
    assert!(first.app().offline_source().is_some());
}

#[tokio::test]
async fn a_list_of_saved_songs_that_cannot_be_read_is_told_to_the_window() {
    let scratch = Scratch::new("app-unreadable");
    std::fs::create_dir_all(scratch.folder()).unwrap();
    std::fs::write(scratch.index(), "not a list of songs").unwrap();
    let app = App::with_offline(
        [Arc::new(FakeProvider::new()) as Arc<dyn Provider>],
        Arc::new(NullEngine::new()),
        scratch.folder(),
    );
    // It starts with nothing saved, and saving works.
    assert!(app.offline_source().is_some());
    assert_eq!(app.offline_usage(), OfflineUsage::default());
    let (_, early) = app.subscribe_from_the_start();
    let [told] = early.as_slice() else {
        panic!("one thing to tell, not {early:?}");
    };
    assert!(told.contains("library.json.unreadable"), "{told}");
    assert_eq!(
        std::fs::read_to_string(scratch.folder().join("library.json.unreadable")).unwrap(),
        "not a list of songs"
    );

    // A place that cannot be a folder at all: it runs without, and says
    // so.
    let file = scratch.folder().join("lock");
    let app = App::with_offline(
        [Arc::new(FakeProvider::new()) as Arc<dyn Provider>],
        Arc::new(NullEngine::new()),
        &file,
    );
    assert_eq!(app.offline_source(), None);
    let (_, early) = app.subscribe_from_the_start();
    assert_eq!(early.len(), 1, "{early:?}");
}

#[tokio::test]
async fn whatever_a_song_is_called_it_is_saved_inside_the_folder() {
    let mut s = Saving::new("titles");
    let titles = [
        "../../x",
        "/etc/passwd",
        ".hidden",
        "tab\tand\nline",
        "",
        "שלום עולם",
        "東京の夜",
    ];
    let long = "long ".repeat(100);
    let mut tracks = Vec::new();
    for (at, title) in titles.iter().copied().chain([long.as_str()]).enumerate() {
        let mut track = s.track(at);
        track.title = title.to_owned();
        track.artists[0].name = format!("../{title}");
        tracks.push(track);
    }
    // One at a time: the pause between saves is nothing here.
    s.save(tracks.clone()).await;
    for track in &tracks {
        assert_eq!(s.state(track), SaveState::Saved, "{:?}", track.title);
    }
    let names = s.scratch.names();
    assert_eq!(names.len(), tracks.len() * 2);
    for name in &names {
        let path = s.scratch.files().join(name);
        assert_eq!(path.parent(), Some(s.scratch.files().as_path()));
        assert!(path.symlink_metadata().unwrap().is_file(), "{name:?}");
        assert!(
            !name.starts_with('.') && !name.contains(['/', '\n', '\t']),
            "{name:?}"
        );
    }
    // Nothing beside the folder for files but the list and the lock.
    let mut beside: Vec<String> = std::fs::read_dir(s.scratch.folder())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    beside.sort();
    assert_eq!(beside, ["files", "library.json", "lock"]);
    // And each plays from where it was put.
    s.play(vec![tracks[0].clone()]).await;
    assert!(s.loaded().starts_with("file:///"));
    assert!(s.streams_asked().is_empty());
}

/// The messages among what was heard.
fn errors(heard: &[Event]) -> Vec<String> {
    heard
        .iter()
        .filter_map(|event| match event {
            Event::Error(message) => Some(message.clone()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_source_that_refuses_does_not_end_the_batch_for_another() {
    let mut s = Saving::with(
        "per-source",
        Setup {
            other: true,
            ..Setup::default()
        },
    );
    s.send(Command::SetSourceEnabled {
        provider: id("other"),
        on: true,
    })
    .await;
    s.other.set_saves(FakeSave::Fails("no".into()));
    let refused: Vec<Track> = (0..4).map(|at| s.of("other", at)).collect();
    let fine: Vec<Track> = (0..3).map(|at| s.track(at)).collect();
    s.save([refused.clone(), fine.clone()].concat()).await;

    assert_eq!(s.other.saves_asked().len(), 3, "the fourth is not tried");
    let SaveState::Failed(reason) = s.state(&refused[3]) else {
        panic!("the fourth is told it was not tried");
    };
    assert!(reason.starts_with("Not tried"), "{reason}");
    // The other source refused nothing, and its songs are saved.
    for track in &fine {
        assert_eq!(s.state(track), SaveState::Saved);
    }
    assert_eq!(s.app().saves().done, 3);
}

#[tokio::test]
async fn songs_nobody_could_be_asked_about_do_not_end_the_batch() {
    let mut s = Saving::with(
        "not-counted",
        Setup {
            other: true,
            second: true,
            ..Setup::default()
        },
    );
    s.send(Command::SetSourceEnabled {
        provider: id("second"),
        on: true,
    })
    .await;
    // Three songs of a source that is off, three of one that cannot
    // save, then songs that can be saved: a page of an offline playlist,
    // say. The first six are passed over, with no failure and no
    // message, and the rest is saved.
    let off: Vec<Track> = (0..3).map(|at| s.of("other", at)).collect();
    let unable: Vec<Track> = (0..3).map(|at| s.of("second", at)).collect();
    let fine: Vec<Track> = (0..4).map(|at| s.track(at)).collect();
    s.heard();
    s.save([off.clone(), unable.clone(), fine.clone()].concat())
        .await;
    for track in &fine {
        assert_eq!(s.state(track), SaveState::Saved);
    }
    for track in off.iter().chain(&unable) {
        assert_eq!(s.state(track), SaveState::No);
    }
    assert!(s.app().saves().failed.is_empty());
    assert!(errors(&s.heard()).is_empty());

    // A playlist made of the same songs saves the same ones, and its
    // other songs are listed without a word.
    let mut s = Saving::with(
        "not-counted-list",
        Setup {
            other: true,
            ..Setup::default()
        },
    );
    let off: Vec<Track> = (0..3).map(|at| s.of("other", at)).collect();
    let fine: Vec<Track> = (0..4).map(|at| s.track(at)).collect();
    s.heard();
    s.send(Command::CreateOfflinePlaylist {
        title: "Mixed".into(),
        tracks: [off.clone(), fine.clone()].concat(),
    })
    .await;
    s.app().saves_settled().await;
    for track in &fine {
        assert_eq!(s.state(track), SaveState::Saved);
    }
    assert!(s.app().saves().failed.is_empty());
    assert!(errors(&s.heard()).is_empty());
    assert_eq!(s.listed(&s.playlist().id).await.len(), 7);
}

#[tokio::test]
async fn what_waited_for_an_answer_is_a_batch_of_its_own() {
    let mut s = Saving::with("notice-batch", notice_setup());
    s.send(Command::SetSourceEnabled {
        provider: id("other"),
        on: true,
    })
    .await;
    // The other source's songs fail while the made-up one's wait for
    // the user's answer.
    s.other.set_saves(FakeSave::Fails("no".into()));
    let refused: Vec<Track> = (0..3).map(|at| s.of("other", at)).collect();
    let held: Vec<Track> = (0..4).map(|at| s.track(at)).collect();
    s.save([refused, held.clone()].concat()).await;
    assert_eq!(errors(&s.heard()).len(), 1);
    assert_eq!(s.state(&held[0]), SaveState::Waiting);

    // Agreed to, they are tried, every one, and their own first failure
    // is told.
    s.fake
        .set_save_of(&held[0].id, FakeSave::Fails("not this one".into()));
    s.send(Command::AnswerSaveNotice {
        provider: id("fake"),
        agreed: true,
    })
    .await;
    s.app().saves_settled().await;
    assert_eq!(s.saves_asked().len(), 4);
    for track in &held[1..] {
        assert_eq!(s.state(track), SaveState::Saved);
    }
    let told = errors(&s.heard());
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("not this one"), "{}", told[0]);
}

#[tokio::test]
async fn a_song_saved_while_its_own_player_plays_it_goes_on_there() {
    let player = FakePlayer::new();
    let mut s = Saving::with(
        "saved-while-playing",
        Setup {
            player: Some(player.clone()),
            ..Setup::default()
        },
    );
    s.send(Command::SetSourceEnabled {
        provider: id("other"),
        on: true,
    })
    .await;
    let track = s.of("other", 0);
    s.play(vec![track.clone()]).await;
    assert!(s.app().snapshot().own_player);

    s.save(vec![track.clone()]).await;
    assert_eq!(s.state(&track), SaveState::Saved);
    // It still plays in the service's player, and the window is told
    // so: a speed set now would do nothing.
    assert!(s.app().snapshot().own_player);
    assert!(s.fx.engine.loaded_url().is_none());
}

#[tokio::test]
async fn a_song_listed_by_the_offline_source_keeps_its_own_picture() {
    let mut s = Saving::new("own-picture");
    let mut track = s.track(0);
    track.artwork = Artwork(vec![Thumbnail {
        url: "https://covers.invalid/one.jpg".into(),
        width: None,
        height: None,
    }]);
    let own = track.artwork.clone();
    s.save(vec![track.clone()]).await;

    // As the Offline source lists it, it shows its saved cover.
    let offline = s.offline();
    let listed = s
        .app()
        .library(&offline, LibrarySection::Tracks)
        .await
        .expect("the saved songs");
    let Item::Track(shown) = listed[0].clone() else {
        panic!("a saved song is a track");
    };
    assert!(shown.artwork.0[0].url.starts_with("file:///"));

    // Put in a playlist from there, and the saved copy then removed: the
    // playlist lists it with the picture it came with, not with the
    // address of a file that has gone.
    s.send(Command::CreateOfflinePlaylist {
        title: "From the list".into(),
        tracks: vec![shown.clone()],
    })
    .await;
    s.app().saves_settled().await;
    s.send(Command::RemoveSaved(vec![track.id.clone()])).await;
    let (_, tracks) = s
        .app()
        .playlist(&s.playlist().id)
        .await
        .expect("the playlist");
    assert_eq!(tracks[0].artwork, own);

    // Saved again from the list's own row, the provider is handed the
    // song's own picture to fetch.
    s.save(vec![shown]).await;
    assert_eq!(s.state(&track), SaveState::Saved);
    s.send(Command::RemoveSaved(vec![track.id.clone()])).await;
    let (_, tracks) = s
        .app()
        .playlist(&s.playlist().id)
        .await
        .expect("the playlist");
    assert_eq!(tracks[0].artwork, own);
}

#[tokio::test]
async fn a_rating_reaches_the_saved_copy_and_the_playlists() {
    let mut s = Saving::new("rated");
    s.send(Command::SignIn {
        provider: id("fake"),
        credentials: FakeProvider::credentials(),
    })
    .await;
    let (saved, listed) = (s.track(0), s.track(1));
    s.fake.set_save_of(&listed.id, FakeSave::Fails("no".into()));
    s.send(Command::CreateOfflinePlaylist {
        title: "Rated".into(),
        tracks: vec![saved.clone(), listed.clone()],
    })
    .await;
    s.app().saves_settled().await;
    for track in [&saved, &listed] {
        s.send(Command::Rate {
            track: track.id.clone(),
            status: LikeStatus::Liked,
        })
        .await;
    }

    let likes = |tracks: Vec<Track>| -> Vec<LikeStatus> {
        tracks.into_iter().map(|track| track.like).collect()
    };
    let (_, tracks) = s
        .app()
        .playlist(&s.playlist().id)
        .await
        .expect("the playlist");
    assert_eq!(likes(tracks), [LikeStatus::Liked, LikeStatus::Liked]);
}

#[tokio::test]
async fn an_import_from_the_old_app_leaves_the_sources_as_they_are() {
    let mut s = Saving::with(
        "import",
        Setup {
            other: true,
            ..Setup::default()
        },
    );
    s.send(Command::SetSourceEnabled {
        provider: id("other"),
        on: true,
    })
    .await;
    s.save(vec![s.track(0)]).await;
    let before = s.app().settings().sources;
    assert!(before.enabled.iter().any(|on| on == OFFLINE_SOURCE));

    s.send(Command::ImportSettings(Box::default())).await;
    assert_eq!(s.app().settings().sources, before);
}

/// Many songs of one service, which itself knows none of them.
fn many(s: &Saving, provider: &str, count: usize) -> Vec<Track> {
    (0..count)
        .map(|at| {
            let mut track = s.track(0);
            track.id = TrackId::new(id(provider), format!("many{at}")).expect("a valid id");
            track
        })
        .collect()
}

/// What was heard, which has to be everything: nothing was sent faster
/// than the channel holds.
fn heard_all(s: &mut Saving) -> Vec<Event> {
    let mut heard = Vec::new();
    loop {
        match s.events.try_recv() {
            Ok(event) => heard.push(event),
            Err(broadcast::error::TryRecvError::Empty) => return heard,
            Err(error) => panic!("events were lost: {error}"),
        }
    }
}

/// How many tracks were said to be in a state, and in how many events.
fn told_of(heard: &[Event], wanted: impl Fn(&SaveState) -> bool) -> (usize, usize) {
    let counts: Vec<usize> = heard
        .iter()
        .filter_map(|event| match event {
            Event::SaveChanged { tracks, state } if wanted(state) => Some(tracks.len()),
            _ => None,
        })
        .collect();
    (counts.iter().sum(), counts.len())
}

#[tokio::test]
async fn thousands_of_songs_are_told_of_in_a_few_events() {
    let mut s = Saving::with(
        "thousands",
        Setup {
            songs: 3_005,
            ..Setup::default()
        },
    );
    let tracks = s.fx.tracks.clone();
    let ids: Vec<TrackId> = tracks.iter().map(|track| track.id.clone()).collect();
    s.fake.set_saves(FakeSave::Waits);
    let waiting = |state: &SaveState| state == &SaveState::Waiting;
    let not = |state: &SaveState| state == &SaveState::No;

    // Asked for: every one is said to wait, at once.
    s.send(Command::SaveTracks(tracks.clone())).await;
    until("a save to begin", || s.saves_asked().len() == 1).await;
    let heard = heard_all(&mut s);
    assert_eq!(told_of(&heard, waiting), (3_005, 1));
    assert!(heard.len() < 10, "{} events", heard.len());

    // Given up, and asked for again, and removed.
    s.send(Command::CancelSaves).await;
    s.app().saves_settled().await;
    let heard = heard_all(&mut s);
    assert_eq!(told_of(&heard, not), (3_005, 1));
    assert!(heard.len() < 10, "{} events", heard.len());
    s.send(Command::SaveTracks(tracks.clone())).await;
    s.send(Command::RemoveSaved(ids)).await;
    s.app().saves_settled().await;
    let heard = heard_all(&mut s);
    assert_eq!(told_of(&heard, not), (3_005, 1));
    assert!(heard.len() < 15, "{} events", heard.len());

    // Three refused, and the rest not tried.
    s.fake.set_saves(FakeSave::Fails("no".into()));
    s.save(tracks.clone()).await;
    let heard = heard_all(&mut s);
    let refused = |state: &SaveState| matches!(state, SaveState::Failed(_));
    assert_eq!(told_of(&heard, refused), (3_005, 4));
    assert!(heard.len() < 30, "{} events", heard.len());
    let saves = s.app().saves();
    assert_eq!((saves.not_saved, saves.failed.len()), (3_005, 3_005));

    // Put into an offline playlist.
    s.fake.set_saves(FakeSave::Waits);
    s.send(Command::CreateOfflinePlaylist {
        title: "Long".into(),
        tracks: tracks[..2].to_vec(),
    })
    .await;
    heard_all(&mut s);
    let playlist = s.playlist().id;
    s.send(Command::AddToOfflinePlaylist { playlist, tracks })
        .await;
    let heard = heard_all(&mut s);
    assert_eq!(told_of(&heard, waiting), (3_003, 1));
    assert!(heard.len() < 15, "{} events", heard.len());
    s.send(Command::CancelSaves).await;
    s.app().saves_settled().await;
}

#[tokio::test]
async fn a_long_list_of_a_source_that_cannot_be_asked_fails_at_once() {
    let mut s = Saving::with(
        "thousands-off",
        Setup {
            other: true,
            ..Setup::default()
        },
    );
    // `other` is off, and nothing else is asked for, so its songs are
    // queued to be told why.
    let tracks = many(&s, "other", 3_005);
    s.save(tracks.clone()).await;
    let heard = heard_all(&mut s);
    assert!(heard.len() < 15, "{} events", heard.len());
    let off = SaveState::Failed("Other Music is switched off.".into());
    assert_eq!(told_of(&heard, |state| state == &off).0, 3_005);
    for track in [&tracks[0], &tracks[1], &tracks[3_004]] {
        assert_eq!(s.state(track), off);
    }
    assert_eq!(errors(&heard).len(), 1);
}

#[tokio::test]
async fn saying_no_to_a_source_is_one_event_for_all_its_songs() {
    let mut s = Saving::with("thousands-notice", notice_setup());
    let tracks = many(&s, "fake", 3_005);
    s.send(Command::SaveTracks(tracks)).await;
    heard_all(&mut s);
    s.send(Command::AnswerSaveNotice {
        provider: id("fake"),
        agreed: false,
    })
    .await;
    let heard = heard_all(&mut s);
    assert_eq!(told_of(&heard, |state| state == &SaveState::No), (3_005, 1));
    assert!(heard.len() < 10, "{} events", heard.len());
}

#[tokio::test]
async fn how_a_song_stands_is_right_to_read_after_missed_events() {
    let mut s = Saving::with(
        "missed",
        Setup {
            songs: 1_000,
            ..Setup::default()
        },
    );
    let tracks = s.fx.tracks.clone();
    let mut listener = s.app().listen();
    s.fake.set_saves(FakeSave::Waits);
    s.send(Command::SaveTracks(tracks.clone())).await;
    until("a save to begin", || s.saves_asked().len() == 1).await;
    s.send(Command::NoteSourceRefreshed(id("fake"))).await;
    for _ in 0..1_000 {
        s.send(Command::SetVolume(0.5)).await;
    }

    // The saving was missed, and is there to be read; that a source's
    // pages are out of date is not, and is said after all.
    assert_eq!(listener.try_recv(), Some(Heard::Missed));
    assert_eq!(s.state(&tracks[0]), SaveState::Saving);
    assert_eq!(s.state(&tracks[999]), SaveState::Waiting);
    assert_eq!(
        listener.try_recv(),
        Some(Heard::Event(Event::SourceRefreshed(id("fake"))))
    );
    s.send(Command::CancelSaves).await;
    s.app().saves_settled().await;
}
