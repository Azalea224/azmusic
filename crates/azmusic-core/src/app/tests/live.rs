// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tests of a broadcast ([`StreamDescriptor::live`]): a stream with no
//! length and no end, alone and in one queue with songs.

use super::*;

/// A directory of radio stations: nobody signs in to it, every track of
/// it is a broadcast, and it counts what is listened to.
struct Stations {
    id: ProviderId,
    /// The stations whose stream was asked for, in order.
    asked: Arc<Mutex<Vec<String>>>,
    /// The stations it was told were listened to, in order.
    counted: Arc<Mutex<Vec<String>>>,
}

#[async_trait::async_trait]
impl Provider for Stations {
    fn id(&self) -> &ProviderId {
        &self.id
    }

    fn display_name(&self) -> &str {
        "Stations"
    }

    fn capabilities(&self) -> azmusic_provider::Capabilities {
        azmusic_provider::Capabilities::none().with(Capability::PlayReporting)
    }

    async fn playback(
        &self,
        track: &TrackId,
        _options: &ResolveOptions,
    ) -> azmusic_provider::Result<Playback> {
        self.asked
            .lock()
            .expect("not poisoned")
            .push(track.raw().to_owned());
        Ok(Playback::Stream(StreamDescriptor {
            live: true,
            // What an engine may make of the part it has read so far.
            duration: Some(Duration::from_secs(7)),
            ..StreamDescriptor::from_url(format!("http://radio.example/{}", track.raw()))
        }))
    }

    async fn report_played(&self, track: &TrackId) -> azmusic_provider::Result<()> {
        self.counted
            .lock()
            .expect("not poisoned")
            .push(track.raw().to_owned());
        Ok(())
    }
}

struct Radio {
    fx: Fixture,
    asked: Arc<Mutex<Vec<String>>>,
    counted: Arc<Mutex<Vec<String>>>,
}

impl Radio {
    fn new() -> Self {
        let asked = Arc::<Mutex<Vec<String>>>::default();
        let counted = Arc::<Mutex<Vec<String>>>::default();
        let stations = Stations {
            id: ProviderId::new("stations").expect("a valid id"),
            asked: asked.clone(),
            counted: counted.clone(),
        };
        let fake = FakeProvider::new();
        let tracks = fake.tracks().to_vec();
        let engine = Arc::new(NullEngine::new());
        let audio = engine.subscribe();
        let app = App::new(
            [
                Arc::new(fake) as Arc<dyn Provider>,
                Arc::new(stations) as Arc<dyn Provider>,
            ],
            engine.clone(),
        );
        app.set_delays(Duration::ZERO, Duration::ZERO);
        let mut settings = Settings::default();
        settings.playback.autoplay = false;
        app.restore(settings);
        Self {
            fx: Fixture {
                app,
                engine,
                tracks,
                audio,
                asked: Arc::default(),
            },
            asked,
            counted,
        }
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().expect("not poisoned").clone()
    }

    fn counted(&self) -> Vec<String> {
        self.counted.lock().expect("not poisoned").clone()
    }

    fn song(&self, index: usize) -> Track {
        self.fx.tracks[index].clone()
    }
}

fn station(raw: &str) -> Track {
    Track {
        id: format!("stations:{raw}").parse().expect("a valid id"),
        title: format!("Radio {raw}"),
        artists: Vec::new(),
        album: None,
        duration: None,
        artwork: azmusic_model::Artwork::default(),
        explicit: false,
        like: LikeStatus::Indifferent,
    }
}

fn errors(events: &mut broadcast::Receiver<Event>) -> Vec<String> {
    let mut said = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let Event::Error(message) = event {
            said.push(message);
        }
    }
    said
}

#[tokio::test]
async fn a_station_is_shown_as_live_with_no_length() {
    let mut radio = Radio::new();
    let tracks = vec![station("one")];
    radio
        .fx
        .send(Command::PlayTracks { tracks, start: 0 })
        .await;
    radio.fx.settle().await;

    let now = radio.fx.app.snapshot();
    assert_eq!(now.status, PlayerStatus::Playing);
    assert!(now.live);
    assert_eq!(now.duration, None, "whatever the engine made of it");
    assert_eq!(
        radio.fx.engine.loaded_url().as_deref(),
        Some("http://radio.example/one")
    );

    // Stopped, nothing is live: there is no track.
    radio.fx.send(Command::Stop).await;
    assert!(!radio.fx.app.snapshot().live);
}

#[tokio::test]
async fn a_song_after_a_station_is_no_longer_live() {
    let mut radio = Radio::new();
    let tracks = vec![station("one"), radio.song(0)];
    radio
        .fx
        .send(Command::PlayTracks { tracks, start: 0 })
        .await;
    radio.fx.settle().await;
    assert!(radio.fx.app.snapshot().live);

    radio.fx.send(Command::Next).await;
    radio.fx.settle().await;
    let now = radio.fx.app.snapshot();
    assert!(!now.live);
    assert_eq!(now.duration, radio.song(0).duration);
}

#[tokio::test]
async fn there_is_nowhere_in_a_station_to_seek_to() {
    let mut radio = Radio::new();
    let tracks = vec![radio.song(0), station("one")];
    radio
        .fx
        .send(Command::PlayTracks { tracks, start: 1 })
        .await;
    radio.fx.settle().await;

    // Refused without a word: a media key may ask without knowing.
    radio
        .fx
        .app
        .dispatch(Command::Seek(Duration::from_secs(30)))
        .await
        .expect("a seek in a broadcast is no failure");
    radio.fx.pump().await;
    assert_eq!(radio.fx.app.snapshot().position, Duration::ZERO);

    // Listened to for a while, Previous still goes to the track before:
    // a broadcast has no start to go back to.
    radio
        .fx
        .app
        .on_audio_event(AudioEvent::Position(Duration::from_secs(40)))
        .await;
    assert_eq!(radio.fx.app.snapshot().position, Duration::from_secs(40));
    radio.fx.send(Command::Previous).await;
    radio.fx.settle().await;
    assert_eq!(radio.fx.app.snapshot().queue_index, Some(0));
    assert!(!radio.fx.app.snapshot().live);
}

#[tokio::test]
async fn a_station_plays_at_normal_speed_and_the_song_after_at_the_set_one() {
    let mut radio = Radio::new();
    radio.fx.send(Command::SetSpeed(1.5)).await;
    let tracks = vec![station("one"), radio.song(0)];
    radio
        .fx
        .send(Command::PlayTracks { tracks, start: 0 })
        .await;
    radio.fx.settle().await;
    assert_eq!(radio.fx.engine.speed(), 1.0);
    assert_eq!(radio.fx.app.snapshot().speed, 1.0);

    // A speed chosen meanwhile is kept, for the next song.
    radio.fx.send(Command::SetSpeed(1.25)).await;
    assert_eq!(radio.fx.engine.speed(), 1.0);
    assert_eq!(radio.fx.app.snapshot().speed, 1.0);
    assert_eq!(radio.fx.app.settings().playback.speed, 1.25);
    // One that is no speed is refused as it is while a song plays.
    let refused = radio.fx.app.dispatch(Command::SetSpeed(9.0)).await;
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(radio.fx.app.settings().playback.speed, 1.25);

    radio.fx.send(Command::Next).await;
    radio.fx.settle().await;
    assert_eq!(radio.fx.engine.speed(), 1.25);
    assert_eq!(radio.fx.app.snapshot().speed, 1.25);
}

#[tokio::test]
async fn nothing_is_found_or_queued_to_follow_a_station() {
    let mut radio = Radio::new();
    let tracks = vec![station("one"), station("two"), radio.song(0)];
    radio
        .fx
        .send(Command::PlayTracks { tracks, start: 0 })
        .await;
    radio.fx.settle().await;
    assert_eq!(radio.asked(), ["one"], "the one after was not asked about");
    assert_eq!(radio.fx.engine.queued_url(), None);

    // Asked for when it is its turn.
    radio.fx.send(Command::Next).await;
    radio.fx.settle().await;
    assert_eq!(radio.asked(), ["one", "two"]);
    assert_eq!(radio.fx.playing().as_deref(), Some("two"));
    assert_eq!(radio.fx.engine.queued_url(), None);
}

#[tokio::test]
async fn a_station_after_a_song_is_loaded_when_the_song_ends_and_not_before() {
    let mut radio = Radio::new();
    let tracks = vec![radio.song(0), station("one")];
    radio
        .fx
        .send(Command::PlayTracks { tracks, start: 0 })
        .await;
    radio.fx.settle().await;
    // Where it is was found ahead of time, as for any track; the engine
    // was not handed it, or it would open the station now.
    assert_eq!(radio.asked(), ["one"]);
    assert_eq!(radio.fx.engine.queued_url(), None);
    assert!(!radio.fx.app.snapshot().live);

    radio.fx.engine.finish();
    radio.fx.settle().await;
    assert_eq!(radio.fx.playing().as_deref(), Some("one"));
    assert!(radio.fx.app.snapshot().live);
    assert_eq!(radio.asked(), ["one"], "and was not asked about again");
}

#[tokio::test]
async fn a_station_that_stops_sending_stops_playback_and_says_so_once() {
    let mut radio = Radio::new();
    let mut events = radio.fx.app.subscribe();
    let tracks = vec![station("one"), radio.song(0)];
    radio
        .fx
        .send(Command::PlayTracks { tracks, start: 0 })
        .await;
    radio.fx.settle().await;
    assert!(errors(&mut events).is_empty());

    // The line broke, which an engine tells as the end of the stream.
    radio.fx.engine.finish();
    radio.fx.settle().await;
    let now = radio.fx.app.snapshot();
    assert_eq!(now.status, PlayerStatus::Stopped);
    assert_eq!(
        now.queue_index,
        Some(0),
        "it did not move on as after a song"
    );
    assert_eq!(radio.fx.engine.loaded_url(), None);
    assert_eq!(
        errors(&mut events),
        ["Radio one stopped sending. Start it again to go on listening."]
    );

    // Play asks for the station again.
    radio.fx.send(Command::TogglePlayPause).await;
    radio.fx.settle().await;
    let now = radio.fx.app.snapshot();
    assert_eq!(now.status, PlayerStatus::Playing);
    assert!(now.live);
    assert_eq!(radio.fx.playing().as_deref(), Some("one"));
    assert!(errors(&mut events).is_empty());
}

#[tokio::test]
async fn a_station_that_cannot_be_opened_stops_playback_too() {
    let mut radio = Radio::new();
    let mut events = radio.fx.app.subscribe();
    let tracks = vec![station("one"), radio.song(0)];
    radio
        .fx
        .send(Command::PlayTracks { tracks, start: 0 })
        .await;
    radio.fx.settle().await;
    radio
        .fx
        .app
        .on_audio_event(AudioEvent::Position(Duration::from_secs(9)))
        .await;

    radio
        .fx
        .app
        .on_audio_event(AudioEvent::Failed(AudioError::Stream("it broke".into())))
        .await;
    radio.fx.settle().await;
    let now = radio.fx.app.snapshot();
    assert_eq!(now.status, PlayerStatus::Stopped);
    assert_eq!(now.queue_index, Some(0));
    assert!(!now.live);
    assert_eq!(errors(&mut events).len(), 1);
}

#[tokio::test]
async fn the_end_of_a_station_let_go_of_is_not_the_next_tracks() {
    let mut radio = Radio::new();
    let mut events = radio.fx.app.subscribe();
    let tracks = vec![station("one"), radio.song(0)];
    radio
        .fx
        .send(Command::PlayTracks { tracks, start: 0 })
        .await;
    radio.fx.settle().await;

    // The user moves on, and the station's end is heard of only then,
    // before the engine's first word of the song.
    let next = radio.fx.app.dispatch(Command::Next).await;
    next.expect("command succeeds");
    radio.fx.app.on_audio_event(AudioEvent::Finished).await;
    radio.fx.settle().await;
    // The song plays on, and its own end moves the queue as ever.
    assert_eq!(radio.fx.app.snapshot().status, PlayerStatus::Playing);
    assert_eq!(radio.fx.app.snapshot().queue_index, Some(1));
    assert!(errors(&mut events).is_empty());
}

#[tokio::test]
async fn a_directory_nobody_signs_in_to_is_told_of_each_start() {
    let mut radio = Radio::new();
    assert!(radio.fx.app.settings().playback.report_plays);
    let tracks = vec![station("one"), station("two")];
    radio
        .fx
        .send(Command::PlayTracks { tracks, start: 0 })
        .await;
    radio.fx.settle().await;
    assert_eq!(radio.counted(), ["one"]);

    // A pause and a resume are the same listen.
    radio.fx.send(Command::TogglePlayPause).await;
    radio.fx.send(Command::TogglePlayPause).await;
    radio.fx.settle().await;
    assert_eq!(radio.counted(), ["one"]);

    radio.fx.send(Command::Next).await;
    radio.fx.settle().await;
    assert_eq!(radio.counted(), ["one", "two"]);
}

#[tokio::test]
async fn nobody_is_told_of_a_station_with_telling_switched_off() {
    let mut radio = Radio::new();
    radio.fx.send(Command::SetReportPlays(false)).await;
    let tracks = vec![station("one")];
    radio
        .fx
        .send(Command::PlayTracks { tracks, start: 0 })
        .await;
    radio.fx.settle().await;
    assert_eq!(radio.fx.app.snapshot().status, PlayerStatus::Playing);
    assert!(radio.counted().is_empty());
}
