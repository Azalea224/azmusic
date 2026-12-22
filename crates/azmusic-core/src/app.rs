// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The App API: queries, commands and events.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use azmusic_audio::{AudioEngine, AudioError, AudioEvent, EngineState};
use azmusic_model::{ProviderId, SearchQuery, SearchResults, Track};
use azmusic_provider::{Playback, Provider, ProviderError};
use tokio::sync::broadcast;

use crate::{Queue, RepeatMode};

/// Why the core could not do what was asked.
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    /// No provider with this id is registered.
    #[error("unknown provider {0}")]
    UnknownProvider(ProviderId),
    /// The provider reported a failure.
    #[error(transparent)]
    Provider(#[from] ProviderError),
    /// The audio engine reported a failure.
    #[error(transparent)]
    Audio(#[from] AudioError),
    /// The provider wants to drive its own player, which is not built yet.
    #[error("{0} uses its own player, which azmusic does not support yet")]
    SessionPlaybackUnsupported(ProviderId),
}

/// What the player is doing, as shown to the user.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PlayerStatus {
    /// Nothing is loaded.
    #[default]
    Stopped,
    /// Finding or buffering the stream.
    Loading,
    /// Playing.
    Playing,
    /// Paused.
    Paused,
}

/// Everything a client needs to draw the player at one moment.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlayerSnapshot {
    /// Transport state.
    pub status: PlayerStatus,
    /// The current track.
    pub track: Option<Track>,
    /// Position in the current track.
    pub position: Duration,
    /// Length of the current track, when known.
    pub duration: Option<Duration>,
    /// Volume, 0.0 to 1.0.
    pub volume: f32,
    /// Playback speed, 1.0 is normal.
    pub speed: f32,
    /// Cursor position in the queue.
    pub queue_index: Option<usize>,
    /// Number of tracks in the queue.
    pub queue_len: usize,
    /// Repeat mode.
    pub repeat: RepeatMode,
}

/// A request to change something.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Replace the queue with `tracks` and start playing at `start`.
    PlayTracks {
        /// The new queue.
        tracks: Vec<Track>,
        /// Index of the track to start with.
        start: usize,
    },
    /// Add tracks to the end of the queue.
    Enqueue(Vec<Track>),
    /// Play this track after the current one.
    PlayNext(Track),
    /// Jump to a queue position.
    JumpTo(usize),
    /// Resume.
    Play,
    /// Pause.
    Pause,
    /// Pause when playing, resume when paused.
    TogglePlayPause,
    /// Stop and clear the current track. The queue is kept.
    Stop,
    /// Next track.
    Next,
    /// Previous track.
    Previous,
    /// Seek within the current track.
    Seek(Duration),
    /// Set volume, 0.0 to 1.0.
    SetVolume(f32),
    /// Set playback speed.
    SetSpeed(f32),
    /// Set the repeat mode.
    SetRepeat(RepeatMode),
    /// Bring the window to the front. Sent by clients with no window of
    /// their own, such as MPRIS, the tray or a second launch; the interface
    /// hears it as [`Event::ShowWindowRequested`].
    ShowWindow,
    /// Close the application. The interface hears it as
    /// [`Event::QuitRequested`].
    Quit,
}

/// Something that changed, or that one client asked of another.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Status, track, volume, speed or repeat changed. Carries the new state.
    Player(Box<PlayerSnapshot>),
    /// Only the position moved. Sent often; kept separate so listeners that
    /// do not show a progress bar can ignore it cheaply.
    Position(Duration),
    /// The queue's contents or cursor changed.
    QueueChanged,
    /// A track could not be loaded or played, whoever asked for it. Shown
    /// to the user as a notification.
    Error(String),
    /// A client asked for the window to be brought to the front.
    ShowWindowRequested,
    /// A client asked for the application to close.
    QuitRequested,
}

#[derive(Debug)]
struct State {
    queue: Queue,
    status: PlayerStatus,
    position: Duration,
    duration: Option<Duration>,
    volume: f32,
    speed: f32,
}

/// The application core. Cheap to clone; all clones share one state.
#[derive(Clone)]
pub struct App {
    providers: Arc<BTreeMap<ProviderId, Arc<dyn Provider>>>,
    engine: Arc<dyn AudioEngine>,
    state: Arc<Mutex<State>>,
    events: broadcast::Sender<Event>,
}

impl std::fmt::Debug for App {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("App")
            .field("providers", &self.providers.keys())
            .finish_non_exhaustive()
    }
}

impl App {
    /// Builds the core around a set of providers and an audio engine.
    pub fn new(
        providers: impl IntoIterator<Item = Arc<dyn Provider>>,
        engine: Arc<dyn AudioEngine>,
    ) -> Self {
        let providers = providers.into_iter().map(|p| (p.id().clone(), p)).collect();
        let (events, _) = broadcast::channel(256);
        let state = State {
            queue: Queue::new(),
            status: PlayerStatus::Stopped,
            position: Duration::ZERO,
            duration: None,
            volume: 1.0,
            speed: 1.0,
        };
        Self {
            providers: Arc::new(providers),
            engine,
            state: Arc::new(Mutex::new(state)),
            events,
        }
    }

    /// Starts the task that feeds audio engine events into the core. Call
    /// once, from inside a Tokio runtime.
    pub fn spawn_engine_listener(&self) -> tokio::task::JoinHandle<()> {
        let app = self.clone();
        let mut audio = self.engine.subscribe();
        tokio::spawn(async move {
            loop {
                match audio.recv().await {
                    Ok(event) => app.on_audio_event(event).await,
                    Err(broadcast::error::RecvError::Lagged(missed)) => {
                        tracing::warn!(missed, "fell behind on audio events");
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        })
    }

    /// The ids and display names of the registered providers.
    pub fn providers(&self) -> Vec<(ProviderId, String)> {
        self.providers
            .iter()
            .map(|(id, p)| (id.clone(), p.display_name().to_owned()))
            .collect()
    }

    /// A new receiver of core events.
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    /// The player's current state.
    pub fn snapshot(&self) -> PlayerSnapshot {
        Self::snapshot_of(&self.lock())
    }

    /// The queue's tracks, in order.
    pub fn queue(&self) -> Vec<Track> {
        self.lock().queue.tracks().to_vec()
    }

    /// Searches one provider.
    pub async fn search(
        &self,
        provider: &ProviderId,
        query: &SearchQuery,
    ) -> Result<SearchResults, CoreError> {
        Ok(self.provider(provider)?.search(query).await?)
    }

    /// Carries out a command.
    pub async fn dispatch(&self, command: Command) -> Result<(), CoreError> {
        match command {
            Command::PlayTracks { tracks, start } => {
                self.lock().queue.replace(tracks, start);
                self.emit(Event::QueueChanged);
                self.load_current(true).await
            }
            Command::Enqueue(tracks) => {
                self.lock().queue.append(tracks);
                self.emit(Event::QueueChanged);
                Ok(())
            }
            Command::PlayNext(track) => {
                self.lock().queue.play_next(track);
                self.emit(Event::QueueChanged);
                Ok(())
            }
            Command::JumpTo(index) => {
                let found = self.lock().queue.jump(index).is_some();
                if found {
                    self.emit(Event::QueueChanged);
                    self.load_current(true).await
                } else {
                    Ok(())
                }
            }
            Command::Play => Ok(self.engine.play()?),
            Command::Pause => Ok(self.engine.pause()?),
            Command::TogglePlayPause => {
                let status = self.lock().status;
                match status {
                    PlayerStatus::Playing | PlayerStatus::Loading => Ok(self.engine.pause()?),
                    PlayerStatus::Paused => Ok(self.engine.play()?),
                    // Nothing loaded: start the queue if there is one.
                    PlayerStatus::Stopped => self.load_current(true).await,
                }
            }
            Command::Stop => {
                self.engine.stop()?;
                Ok(())
            }
            Command::Next => {
                let moved = self.lock().queue.skip_next().is_some();
                self.after_cursor_move(moved).await
            }
            Command::Previous => {
                // Like most players: go back to the start of the track first,
                // and to the previous track only when already near the start.
                let restart = self.lock().position > Duration::from_secs(3);
                if restart {
                    return Ok(self.engine.seek(Duration::ZERO)?);
                }
                let moved = self.lock().queue.skip_previous().is_some();
                self.after_cursor_move(moved).await
            }
            Command::Seek(position) => Ok(self.engine.seek(position)?),
            Command::SetVolume(volume) => {
                self.engine.set_volume(volume)?;
                self.lock().volume = volume.clamp(0.0, 1.0);
                self.emit_player();
                Ok(())
            }
            Command::SetSpeed(speed) => {
                self.engine.set_speed(speed)?;
                self.lock().speed = speed;
                self.emit_player();
                Ok(())
            }
            Command::SetRepeat(repeat) => {
                self.lock().queue.set_repeat(repeat);
                self.emit_player();
                Ok(())
            }
            Command::ShowWindow => {
                self.emit(Event::ShowWindowRequested);
                Ok(())
            }
            Command::Quit => {
                self.emit(Event::QuitRequested);
                Ok(())
            }
        }
    }

    /// Feeds one audio engine event into the core. Called by the listener
    /// task; public so tests can drive the core deterministically.
    pub async fn on_audio_event(&self, event: AudioEvent) {
        match event {
            AudioEvent::State(engine_state) => {
                {
                    let mut state = self.lock();
                    // While a track is being resolved the engine is idle, but
                    // the user should keep seeing "loading".
                    if engine_state == EngineState::Idle && state.status == PlayerStatus::Loading {
                        return;
                    }
                    state.status = match engine_state {
                        EngineState::Idle => PlayerStatus::Stopped,
                        EngineState::Buffering => PlayerStatus::Loading,
                        EngineState::Playing => PlayerStatus::Playing,
                        EngineState::Paused => PlayerStatus::Paused,
                    };
                }
                self.emit_player();
            }
            AudioEvent::Position(position) => {
                self.lock().position = position;
                self.emit(Event::Position(position));
            }
            AudioEvent::Duration(duration) => {
                self.lock().duration = Some(duration);
                self.emit_player();
            }
            AudioEvent::Finished => {
                let moved = self.lock().queue.advance().is_some();
                // A failure has already been reported by `load_current`.
                let _ = self.after_cursor_move(moved).await;
            }
            AudioEvent::Failed(error) => {
                self.lock().status = PlayerStatus::Stopped;
                self.emit_player();
                self.emit(Event::Error(error.to_string()));
            }
        }
    }

    async fn after_cursor_move(&self, moved: bool) -> Result<(), CoreError> {
        if moved {
            self.emit(Event::QueueChanged);
            self.load_current(true).await
        } else {
            Ok(())
        }
    }

    /// Resolves the track under the cursor and hands it to the engine.
    ///
    /// A failure is returned to the caller and also sent as an
    /// [`Event::Error`], so the window shows it whichever client asked: a
    /// media key pressed through MPRIS has nowhere else to report it.
    async fn load_current(&self, autoplay: bool) -> Result<(), CoreError> {
        let Some(track) = self.lock().queue.current().cloned() else {
            return Ok(());
        };
        {
            let mut state = self.lock();
            state.status = PlayerStatus::Loading;
            state.position = Duration::ZERO;
            state.duration = track.duration;
        }
        self.emit_player();

        let result = self.resolve_and_load(&track, autoplay).await;
        if let Err(error) = &result {
            self.lock().status = PlayerStatus::Stopped;
            self.emit_player();
            self.emit(Event::Error(error.to_string()));
        }
        result
    }

    async fn resolve_and_load(&self, track: &Track, autoplay: bool) -> Result<(), CoreError> {
        let provider = self.provider(track.id.provider())?;
        match provider.playback(&track.id).await? {
            Playback::Stream(stream) => Ok(self.engine.load(&stream, autoplay)?),
            Playback::Session(_) => Err(CoreError::SessionPlaybackUnsupported(
                track.id.provider().clone(),
            )),
        }
    }

    fn provider(&self, id: &ProviderId) -> Result<&Arc<dyn Provider>, CoreError> {
        self.providers
            .get(id)
            .ok_or_else(|| CoreError::UnknownProvider(id.clone()))
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // State is plain data and every update is a single assignment, so a
        // poisoned lock is still consistent.
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn snapshot_of(state: &State) -> PlayerSnapshot {
        PlayerSnapshot {
            status: state.status,
            track: if state.status == PlayerStatus::Stopped {
                None
            } else {
                state.queue.current().cloned()
            },
            position: state.position,
            duration: state.duration,
            volume: state.volume,
            speed: state.speed,
            queue_index: state.queue.current_index(),
            queue_len: state.queue.len(),
            repeat: state.queue.repeat(),
        }
    }

    fn emit_player(&self) {
        let snapshot = self.snapshot();
        self.emit(Event::Player(Box::new(snapshot)));
    }

    fn emit(&self, event: Event) {
        // No listeners is fine.
        let _ = self.events.send(event);
    }
}

#[cfg(test)]
mod tests {
    use azmusic_audio::NullEngine;
    use azmusic_provider::testkit::FakeProvider;

    use super::*;

    struct Fixture {
        app: App,
        engine: Arc<NullEngine>,
        tracks: Vec<Track>,
        audio: broadcast::Receiver<AudioEvent>,
    }

    impl Fixture {
        fn new() -> Self {
            let provider = FakeProvider::new();
            let tracks = provider.tracks().to_vec();
            let engine = Arc::new(NullEngine::new());
            let audio = engine.subscribe();
            let app = App::new([Arc::new(provider) as Arc<dyn Provider>], engine.clone());
            Self {
                app,
                engine,
                tracks,
                audio,
            }
        }

        /// Delivers pending engine events to the core, as the listener task
        /// would, until none are left.
        async fn pump(&mut self) {
            while let Ok(event) = self.audio.try_recv() {
                self.app.on_audio_event(event).await;
            }
        }

        async fn send(&mut self, command: Command) {
            self.app.dispatch(command).await.expect("command succeeds");
            self.pump().await;
        }
    }

    #[tokio::test]
    async fn search_then_play_reaches_the_engine() {
        let mut fx = Fixture::new();
        let provider = fx.tracks[0].id.provider().clone();
        let results = fx
            .app
            .search(&provider, &SearchQuery::new("lantern"))
            .await
            .expect("search works");
        let found: Vec<Track> = results.tracks().cloned().collect();
        assert_eq!(found.len(), 2);

        fx.send(Command::PlayTracks {
            tracks: found.clone(),
            start: 0,
        })
        .await;

        let snapshot = fx.app.snapshot();
        assert_eq!(snapshot.status, PlayerStatus::Playing);
        assert_eq!(snapshot.track.as_ref().map(|t| &t.id), Some(&found[0].id));
        assert_eq!(
            fx.engine.loaded_url(),
            Some(format!("fake://{}", found[0].id.raw()))
        );
    }

    #[tokio::test]
    async fn advances_when_a_track_finishes_and_stops_at_the_end() {
        let mut fx = Fixture::new();
        let tracks = fx.tracks[..2].to_vec();
        fx.send(Command::PlayTracks {
            tracks: tracks.clone(),
            start: 0,
        })
        .await;

        fx.engine.finish();
        fx.pump().await;
        assert_eq!(
            fx.app.snapshot().track.map(|t| t.id),
            Some(tracks[1].id.clone())
        );
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);

        fx.engine.finish();
        fx.pump().await;
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Stopped);
        assert_eq!(fx.app.snapshot().track, None);
    }

    #[tokio::test]
    async fn toggle_pauses_and_resumes() {
        let mut fx = Fixture::new();
        let tracks = fx.tracks.clone();
        fx.send(Command::PlayTracks { tracks, start: 0 }).await;
        fx.send(Command::TogglePlayPause).await;
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Paused);
        fx.send(Command::TogglePlayPause).await;
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);
    }

    #[tokio::test]
    async fn previous_restarts_the_track_when_past_three_seconds() {
        let mut fx = Fixture::new();
        let tracks = fx.tracks.clone();
        fx.send(Command::PlayTracks { tracks, start: 1 }).await;

        fx.send(Command::Seek(Duration::from_secs(30))).await;
        fx.send(Command::Previous).await;
        assert_eq!(
            fx.app.snapshot().queue_index,
            Some(1),
            "restarted, did not go back"
        );
        assert_eq!(fx.app.snapshot().position, Duration::ZERO);

        fx.send(Command::Previous).await;
        assert_eq!(fx.app.snapshot().queue_index, Some(0));
    }

    #[tokio::test]
    async fn volume_and_speed_reach_the_engine_and_the_snapshot() {
        let mut fx = Fixture::new();
        fx.send(Command::SetVolume(0.37)).await;
        fx.send(Command::SetSpeed(1.25)).await;
        assert_eq!(fx.engine.volume(), 0.37);
        assert_eq!(fx.app.snapshot().speed, 1.25);
        assert!(fx.app.dispatch(Command::SetSpeed(9.0)).await.is_err());
        assert_eq!(
            fx.app.snapshot().speed,
            1.25,
            "a rejected speed changes nothing"
        );
    }

    #[tokio::test]
    async fn an_unplayable_track_reports_an_error_and_stops() {
        let fx = Fixture::new();
        let mut events = fx.app.subscribe();
        let mut ghost = fx.tracks[0].clone();
        ghost.id = "fake:does-not-exist".parse().expect("valid id");
        let result = fx
            .app
            .dispatch(Command::PlayTracks {
                tracks: vec![ghost],
                start: 0,
            })
            .await;
        assert!(matches!(
            result,
            Err(CoreError::Provider(ProviderError::NotFound(_)))
        ));
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Stopped);

        // Every client hears about it, not only the one that asked.
        let mut errors = 0;
        while let Ok(event) = events.try_recv() {
            if matches!(event, Event::Error(_)) {
                errors += 1;
            }
        }
        assert_eq!(errors, 1);
    }

    #[tokio::test]
    async fn window_requests_are_passed_on_to_listeners() {
        let mut fx = Fixture::new();
        let mut events = fx.app.subscribe();
        fx.send(Command::ShowWindow).await;
        fx.send(Command::Quit).await;
        assert_eq!(events.try_recv(), Ok(Event::ShowWindowRequested));
        assert_eq!(events.try_recv(), Ok(Event::QuitRequested));
    }

    #[tokio::test]
    async fn events_are_broadcast_to_subscribers() {
        let mut fx = Fixture::new();
        let mut events = fx.app.subscribe();
        let tracks = fx.tracks.clone();
        fx.send(Command::PlayTracks { tracks, start: 0 }).await;

        let mut saw_queue = false;
        let mut saw_playing = false;
        while let Ok(event) = events.try_recv() {
            match event {
                Event::QueueChanged => saw_queue = true,
                Event::Player(s) if s.status == PlayerStatus::Playing => saw_playing = true,
                _ => {}
            }
        }
        assert!(saw_queue && saw_playing);
    }
}
