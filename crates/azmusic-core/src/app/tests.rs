// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tests of [`App`](super::App): commands, playback, the queue and what
//! the core keeps for its clients.

mod listening;
mod live;
mod notice;
mod offline;
mod overlap;
mod own_player;
mod picking;
mod slow;

use azmusic_audio::NullEngine;
use azmusic_provider::RequirementState;
use azmusic_provider::testkit::FakeProvider;

use super::*;

struct Fixture {
    app: App,
    engine: Arc<NullEngine>,
    tracks: Vec<Track>,
    audio: broadcast::Receiver<AudioEvent>,
    /// The tracks whose stream the provider was asked for, in order.
    /// Only the awkward provider keeps this.
    asked: Arc<Mutex<Vec<String>>>,
}

impl Fixture {
    fn new() -> Self {
        let provider = FakeProvider::new();
        let tracks = provider.tracks().to_vec();
        let engine = Arc::new(NullEngine::new());
        let audio = engine.subscribe();
        let app = App::new([Arc::new(provider) as Arc<dyn Provider>], engine.clone());
        app.set_delays(Duration::ZERO, Duration::ZERO);
        // Most tests are about a queue that ends where it ends; the
        // ones about autoplay switch it on.
        let mut settings = Settings::default();
        settings.playback.autoplay = false;
        app.restore(settings);
        Self {
            app,
            engine,
            tracks,
            audio,
            asked: Arc::default(),
        }
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().expect("not poisoned").clone()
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

    /// Lets background work finish, such as fetching more tracks for
    /// the end of the queue, then delivers what it caused.
    async fn settle(&mut self) {
        for _ in 0..8 {
            tokio::task::yield_now().await;
        }
        self.pump().await;
    }

    fn queue_ids(&self) -> Vec<String> {
        self.app
            .queue()
            .iter()
            .map(|t| t.id.raw().to_owned())
            .collect()
    }

    fn playing(&self) -> Option<String> {
        self.app.snapshot().track.map(|t| t.id.raw().to_owned())
    }
}

/// The fake catalogue, with answers that can be held back or refused.
struct Awkward {
    inner: FakeProvider,
    /// Finding this track's stream waits for `gate`.
    slow: Option<TrackId>,
    gate: Arc<tokio::sync::Notify>,
    radio_fails: bool,
    asked: Arc<Mutex<Vec<String>>>,
}

#[async_trait::async_trait]
impl Provider for Awkward {
    fn id(&self) -> &ProviderId {
        self.inner.id()
    }

    fn display_name(&self) -> &str {
        "Awkward"
    }

    fn capabilities(&self) -> azmusic_provider::Capabilities {
        self.inner.capabilities()
    }

    async fn playback(
        &self,
        track: &TrackId,
        options: &ResolveOptions,
    ) -> azmusic_provider::Result<Playback> {
        let how = if options.as_account { "+account" } else { "" };
        // The quality nobody chose is left unsaid.
        let quality = match options.quality {
            AudioQuality::Low => "@low",
            AudioQuality::Normal => "",
            AudioQuality::High => "@high",
        };
        self.asked
            .lock()
            .expect("not poisoned")
            .push(format!("{}{how}{quality}", track.raw()));
        if self.slow.as_ref() == Some(track) {
            self.gate.notified().await;
        }
        self.inner.playback(track, options).await
    }

    async fn radio(&self, seed: &TrackId) -> azmusic_provider::Result<Vec<Track>> {
        if self.radio_fails {
            return Err(ProviderError::Network("no connection".into()));
        }
        self.inner.radio(seed).await
    }
}

impl Fixture {
    fn awkward(slow: Option<usize>, radio_fails: bool) -> (Self, Arc<tokio::sync::Notify>) {
        let inner = FakeProvider::new();
        let tracks = inner.tracks().to_vec();
        let gate = Arc::new(tokio::sync::Notify::new());
        let asked = Arc::<Mutex<Vec<String>>>::default();
        let provider = Awkward {
            asked: asked.clone(),
            inner,
            slow: slow.map(|index| tracks[index].id.clone()),
            gate: gate.clone(),
            radio_fails,
        };
        let engine = Arc::new(NullEngine::new());
        let audio = engine.subscribe();
        let app = App::new([Arc::new(provider) as Arc<dyn Provider>], engine.clone());
        app.set_delays(Duration::ZERO, Duration::ZERO);
        let mut settings = Settings::default();
        settings.playback.autoplay = false;
        app.restore(settings);
        let fixture = Self {
            app,
            engine,
            tracks,
            audio,
            asked,
        };
        (fixture, gate)
    }
}

/// A provider that notes every prefix it is asked to complete, and
/// answers each with the prefix and an "s".
struct Completing {
    id: ProviderId,
    asked: Arc<Mutex<Vec<String>>>,
}

#[async_trait::async_trait]
impl Provider for Completing {
    fn id(&self) -> &ProviderId {
        &self.id
    }

    fn display_name(&self) -> &str {
        "Completing"
    }

    fn capabilities(&self) -> azmusic_provider::Capabilities {
        azmusic_provider::Capabilities::none().with(Capability::SearchSuggestions)
    }

    async fn playback(
        &self,
        track: &TrackId,
        _: &ResolveOptions,
    ) -> azmusic_provider::Result<Playback> {
        Err(ProviderError::NotFound(track.to_string()))
    }

    async fn search_suggestions(
        &self,
        prefix: &str,
    ) -> azmusic_provider::Result<Vec<SearchSuggestion>> {
        self.asked
            .lock()
            .expect("not poisoned")
            .push(prefix.to_owned());
        Ok(vec![SearchSuggestion::marking(
            format!("{prefix}s"),
            prefix,
        )])
    }
}

#[tokio::test]
async fn suggestions_come_from_the_provider_and_nothing_typed_asks_nothing() {
    let id = ProviderId::new("completing").expect("static id is valid");
    let asked = Arc::<Mutex<Vec<String>>>::default();
    let provider = Completing {
        id: id.clone(),
        asked: asked.clone(),
    };
    let app = App::new(
        [Arc::new(provider) as Arc<dyn Provider>],
        Arc::new(NullEngine::new()),
    );

    for nothing in ["", "   ", "\t"] {
        let found = app.search_suggestions(&id, nothing).await;
        assert_eq!(found.expect("not an error"), [], "{nothing:?}");
    }
    assert!(asked.lock().expect("not poisoned").is_empty());

    // What was typed reaches the provider as it was typed: a space
    // after a word is the start of the next one.
    let found = app
        .search_suggestions(&id, "lantern ")
        .await
        .expect("suggestions");
    assert_eq!(found[0].query, "lantern s");
    assert_eq!(*asked.lock().expect("not poisoned"), ["lantern "]);

    let stranger = ProviderId::new("someone-else").expect("static id is valid");
    assert!(matches!(
        app.search_suggestions(&stranger, "lan").await,
        Err(CoreError::UnknownProvider(_))
    ));
}

#[tokio::test]
async fn a_provider_without_suggestions_says_so() {
    // The awkward provider says it can do all the fake one can, and
    // answers only some of it.
    let (fx, _gate) = Fixture::awkward(None, false);
    let provider = fx.tracks[0].id.provider().clone();
    assert!(matches!(
        fx.app.search_suggestions(&provider, "lan").await,
        Err(CoreError::Provider(ProviderError::Unsupported(
            Capability::SearchSuggestions
        )))
    ));
    // The made-up catalogue has some, which is what `--demo` shows.
    let fx = Fixture::new();
    let found = fx
        .app
        .search_suggestions(&provider, "lan")
        .await
        .expect("suggestions");
    assert_eq!(found[0].query, "Lantern Song");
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
async fn switching_a_plugin_on_keeps_what_it_asked_for() {
    let mut fx = Fixture::new();
    fx.send(Command::SetPlugins(vec![PluginInfo {
        id: "lyrics".into(),
        permissions: vec!["player".into(), "network:lrclib.net".into()],
        ..PluginInfo::default()
    }]))
    .await;
    fx.send(Command::SetPluginEnabled {
        id: "lyrics".into(),
        enabled: true,
    })
    .await;
    let plugins = fx.app.settings().plugins;
    assert_eq!(plugins.enabled, ["lyrics"]);
    assert_eq!(plugins.granted["lyrics"], ["player", "network:lrclib.net"]);
    fx.send(Command::SetPluginEnabled {
        id: "lyrics".into(),
        enabled: false,
    })
    .await;
    let plugins = fx.app.settings().plugins;
    assert!(plugins.enabled.is_empty() && plugins.granted.is_empty());
}

#[tokio::test]
async fn a_shipped_plugin_is_offered_until_it_runs_or_is_declined() {
    let mut fx = Fixture::new();
    let lyrics = PluginInfo {
        id: "lyrics-overlay".into(),
        first_party: true,
        provides: vec![crate::LYRICS_ROLE.into()],
        permissions: vec!["player".into()],
        ..PluginInfo::default()
    };
    assert_eq!(fx.app.plugin_offer(crate::LYRICS_ROLE), None);
    fx.send(Command::SetPlugins(vec![lyrics.clone()])).await;
    let offer = fx.app.plugin_offer(crate::LYRICS_ROLE);
    assert_eq!(offer.map(|plugin| plugin.id), Some("lyrics-overlay".into()));

    // Turned down for good: kept in the settings, and said once.
    let mut events = fx.app.subscribe();
    let decline = |declined| Command::SetOfferDeclined {
        role: crate::LYRICS_ROLE.into(),
        declined,
    };
    fx.send(decline(true)).await;
    fx.send(decline(true)).await;
    assert_eq!(events.try_recv(), Ok(Event::SettingsChanged));
    assert!(
        events.try_recv().is_err(),
        "declining twice changes nothing"
    );
    assert_eq!(fx.app.settings().plugins.declined_offers, ["lyrics"]);
    assert_eq!(fx.app.plugin_offer(crate::LYRICS_ROLE), None);
    // The plugin can still be switched on, where the settings list it.
    fx.send(Command::SetPluginEnabled {
        id: "lyrics-overlay".into(),
        enabled: true,
    })
    .await;
    assert_eq!(
        fx.app.settings().plugins.granted["lyrics-overlay"],
        ["player"]
    );
    assert_eq!(fx.app.settings().plugins.declined_offers, ["lyrics"]);

    // Offered again, and gone by itself once the plugin runs.
    fx.send(decline(false)).await;
    assert!(fx.app.settings().plugins.declined_offers.is_empty());
    assert!(fx.app.plugin_offer(crate::LYRICS_ROLE).is_some());
    fx.send(Command::SetPlugins(vec![PluginInfo {
        enabled: true,
        running: true,
        ..lyrics
    }]))
    .await;
    assert_eq!(fx.app.plugin_offer(crate::LYRICS_ROLE), None);
}

#[tokio::test]
async fn a_plugin_that_stops_takes_its_widgets_with_it() {
    let mut fx = Fixture::new();
    let running = PluginInfo {
        id: "timer".into(),
        running: true,
        ..PluginInfo::default()
    };
    fx.send(Command::SetPlugins(vec![running.clone()])).await;
    fx.send(Command::SetPluginWidgets {
        plugin: "timer".into(),
        slot: PluginSlot::Sidebar,
        widgets: vec![PluginWidget::Text("20 minutes".into())],
    })
    .await;
    assert_eq!(fx.app.plugin_widgets(PluginSlot::Sidebar).len(), 1);
    assert!(fx.app.plugin_widgets(PluginSlot::Overlay).is_empty());

    let mut events = fx.app.subscribe();
    fx.send(Command::SetPlugins(vec![PluginInfo {
        running: false,
        ..running
    }]))
    .await;
    assert!(fx.app.plugin_widgets(PluginSlot::Sidebar).is_empty());
    assert_eq!(events.try_recv(), Ok(Event::PluginsChanged));
    assert_eq!(
        events.try_recv(),
        Ok(Event::PluginWidgetsChanged(PluginSlot::Sidebar))
    );

    // What a stopped plugin still sends, or one nobody has heard of,
    // is not kept: nothing would take it away again.
    for plugin in ["timer", "unheard-of"] {
        fx.send(Command::SetPluginWidgets {
            plugin: plugin.into(),
            slot: PluginSlot::Overlay,
            widgets: vec![PluginWidget::Text("late".into())],
        })
        .await;
    }
    assert!(fx.app.plugin_widgets(PluginSlot::Overlay).is_empty());
    assert!(events.try_recv().is_err());
}

#[tokio::test]
async fn the_discord_settings_and_how_it_stands_are_kept() {
    let mut fx = Fixture::new();
    let mut events = fx.app.subscribe();
    assert_eq!(fx.app.discord(), DiscordState::Unavailable(String::new()));
    assert!(!fx.app.settings().discord.enabled);

    let mut discord = fx.app.settings().discord;
    discord.enabled = true;
    discord.show_buttons = false;
    fx.send(Command::SetDiscord(discord.clone())).await;
    assert_eq!(fx.app.settings().discord, discord);
    assert_eq!(events.try_recv(), Ok(Event::SettingsChanged));
    // Telling it what it already has is not a change.
    fx.send(Command::SetDiscord(discord)).await;
    assert!(events.try_recv().is_err());

    fx.send(Command::SetDiscordState(DiscordState::Searching))
        .await;
    fx.send(Command::SetDiscordState(DiscordState::Searching))
        .await;
    assert_eq!(events.try_recv(), Ok(Event::DiscordChanged));
    assert!(events.try_recv().is_err(), "the same again is not news");
    assert_eq!(fx.app.discord(), DiscordState::Searching);

    // An import brings the old application's choice with it.
    let mut imported = Settings::default();
    imported.discord.enabled = false;
    imported.discord.hide_listening = true;
    fx.send(Command::SetAudioQuality(AudioQuality::High)).await;
    fx.send(Command::ImportSettings(Box::new(imported))).await;
    let kept = fx.app.settings().discord;
    assert!(!kept.enabled && kept.hide_listening);
    // The old application had no audio quality of its own to bring,
    // so the one chosen here stays, with the rest of the playback
    // settings.
    assert_eq!(fx.app.settings().playback.audio_quality, AudioQuality::High);
}

#[tokio::test]
async fn a_tracks_web_address_comes_from_its_provider() {
    let fx = Fixture::new();
    let known: TrackId = "fake:t1".parse().expect("valid id");
    assert_eq!(
        fx.app.track_url(&known).as_deref(),
        Some("https://fake.example/track/t1")
    );
    let elsewhere: TrackId = "nowhere:t1".parse().expect("valid id");
    assert_eq!(fx.app.track_url(&elsewhere), None);
}

#[tokio::test]
async fn update_requests_and_progress_are_passed_on() {
    let mut fx = Fixture::new();
    let mut events = fx.app.subscribe();
    assert_eq!(fx.app.update(), UpdateState::Unsupported);
    fx.send(Command::CheckForUpdate).await;
    fx.send(Command::SetUpdateState(UpdateState::Checking))
        .await;
    fx.send(Command::SetUpdateState(UpdateState::Checking))
        .await;
    fx.send(Command::InstallUpdate).await;
    fx.send(Command::Restart).await;
    assert_eq!(events.try_recv(), Ok(Event::UpdateCheckRequested));
    assert_eq!(events.try_recv(), Ok(Event::UpdateChanged));
    assert_eq!(events.try_recv(), Ok(Event::UpdateInstallRequested));
    assert_eq!(events.try_recv(), Ok(Event::RestartRequested));
    assert_eq!(fx.app.update(), UpdateState::Checking);
}

/// A resolver whose one requirement is whatever the test last put in.
struct Needs(Mutex<Requirement>);

#[async_trait::async_trait]
impl azmusic_provider::StreamResolver for Needs {
    fn name(&self) -> &str {
        "needs"
    }

    async fn requirements(&self) -> Vec<Requirement> {
        vec![self.0.lock().expect("not poisoned").clone()]
    }

    async fn resolve(
        &self,
        track: &TrackId,
        _: &ResolveOptions,
    ) -> Result<StreamDescriptor, ProviderError> {
        Err(ProviderError::NotFound(track.to_string()))
    }
}

/// A program that is not there.
fn missing_program() -> Requirement {
    Requirement {
        name: "some-program".into(),
        purpose: "finds the audio".into(),
        state: RequirementState::Missing,
        version: None,
        location: None,
        note: None,
        advice: "Install some-program.".into(),
    }
}

#[tokio::test]
async fn what_a_provider_needs_is_kept_and_a_change_is_told() {
    let missing = missing_program();
    let needs = Arc::new(Needs(Mutex::new(missing.clone())));
    let provider = FakeProvider::new().with_requirements_of(needs.clone());
    let app = App::new(
        [Arc::new(provider) as Arc<dyn Provider>],
        Arc::new(NullEngine::new()),
    );
    let mut events = app.subscribe();
    // Nothing is known until somebody has looked.
    assert_eq!(app.requirements(), None);

    app.check_requirements().await;
    assert_eq!(app.requirements(), Some(vec![missing.clone()]));
    assert_eq!(events.try_recv(), Ok(Event::RequirementsChanged));

    // Looking again and finding the same says nothing.
    app.dispatch(Command::CheckRequirements).await.unwrap();
    assert!(events.try_recv().is_err());

    // The user installed it and asked for another look.
    let found = Requirement {
        state: RequirementState::Ok,
        version: Some("1.0".into()),
        advice: String::new(),
        ..missing
    };
    *needs.0.lock().unwrap() = found.clone();
    app.dispatch(Command::CheckRequirements).await.unwrap();
    assert_eq!(app.requirements(), Some(vec![found]));
    assert_eq!(events.try_recv(), Ok(Event::RequirementsChanged));
}

#[tokio::test]
async fn a_provider_that_needs_nothing_is_known_to_need_nothing() {
    let fx = Fixture::new();
    let mut events = fx.app.subscribe();
    fx.app.check_requirements().await;
    // Looked at, and nothing is needed: not the same as not looked at.
    assert_eq!(fx.app.requirements(), Some(Vec::new()));
    assert_eq!(events.try_recv(), Ok(Event::RequirementsChanged));
    assert_eq!(fx.app.audio_engine(), "none: no sound is made");
}

#[tokio::test]
async fn window_requests_are_passed_on_to_listeners() {
    let mut fx = Fixture::new();
    let mut events = fx.app.subscribe();
    fx.send(Command::ShowWindow(None)).await;
    fx.send(Command::ToggleWindow).await;
    fx.send(Command::Quit).await;
    assert_eq!(events.try_recv(), Ok(Event::ShowWindowRequested(None)));
    assert_eq!(events.try_recv(), Ok(Event::ToggleWindowRequested));
    assert_eq!(events.try_recv(), Ok(Event::QuitRequested));
}

#[tokio::test]
async fn a_request_for_the_window_carries_its_activation_token() {
    let mut fx = Fixture::new();
    let mut events = fx.app.subscribe();
    let token = ActivationToken::new("token-from-the-launcher");
    assert!(token.is_some());
    fx.send(Command::ShowWindow(token.clone())).await;
    assert_eq!(events.try_recv(), Ok(Event::ShowWindowRequested(token)));
}

#[tokio::test]
async fn a_client_can_report_a_failure_in_words() {
    let mut fx = Fixture::new();
    let mut events = fx.app.subscribe();
    fx.send(Command::ReportError(
        "the autostart file is read-only".into(),
    ))
    .await;
    assert_eq!(
        events.try_recv(),
        Ok(Event::Error("the autostart file is read-only".into()))
    );
}

#[tokio::test]
async fn a_play_that_starts_as_the_queue_moves_on_is_the_loaded_tracks() {
    // Next moves the queue on and begins the load a moment later. A
    // track whose first "playing" arrives in between has started, and
    // it is not the one the queue now points at.
    let mut fx = Fixture::new();
    let tracks = fx.tracks.clone();
    fx.send(Command::PlayTracks {
        tracks: tracks.clone(),
        start: 0,
    })
    .await;
    let mut state = fx.app.lock();
    state.status = PlayerStatus::Playing;
    state.play_noted = None;
    state.queue.advance();
    assert_ne!(
        state.queue.current().map(|track| &track.id),
        Some(&tracks[0].id)
    );
    assert_eq!(state.play_started(), Some(tracks[0].id.clone()));
    assert_eq!(state.play_started(), None, "and once only");
}

#[tokio::test]
async fn a_failure_from_before_the_window_is_kept_for_it_once() {
    let mut fx = Fixture::new();
    // Another client was listening all along; the window was not.
    let mut other = fx.app.subscribe();
    fx.send(Command::ReportError("the login entry is read-only".into()))
        .await;
    assert!(matches!(other.try_recv(), Ok(Event::Error(_))));

    let (mut window, early) = fx.app.subscribe_from_the_start();
    assert_eq!(early, ["the login entry is read-only"]);
    assert_eq!(window.try_recv(), None, "and it is not heard twice");

    // From then on a failure is an event and nothing is kept.
    fx.send(Command::ReportError("a later one".into())).await;
    assert_eq!(
        window.try_recv(),
        Some(Heard::Event(Event::Error("a later one".into())))
    );
    let (_, early) = fx.app.subscribe_from_the_start();
    assert!(early.is_empty());
}

#[tokio::test]
async fn a_window_that_falls_behind_still_hears_of_a_failure_and_a_quit() {
    let mut fx = Fixture::new();
    let (mut window, _) = fx.app.subscribe_from_the_start();
    fx.send(Command::ReportError("something failed".into()))
        .await;
    fx.send(Command::Quit).await;
    for _ in 0..1_000 {
        fx.send(Command::SetVolume(0.5)).await;
    }
    assert_eq!(window.try_recv(), Some(Heard::Missed));
    assert_eq!(
        window.try_recv(),
        Some(Heard::Event(Event::Error("something failed".into())))
    );
    assert_eq!(window.try_recv(), Some(Heard::Event(Event::QuitRequested)));
    // What follows is what the channel still held.
    assert!(matches!(window.try_recv(), Some(Heard::Event(_))));
}

#[tokio::test]
async fn only_the_first_few_early_failures_are_kept() {
    let mut fx = Fixture::new();
    for number in 0..EARLY_ERRORS + 5 {
        fx.send(Command::ReportError(format!("failure {number}")))
            .await;
    }
    let (_, early) = fx.app.subscribe_from_the_start();
    assert_eq!(early.len(), EARLY_ERRORS);
    assert_eq!(early[0], "failure 0");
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

#[tokio::test]
async fn a_slow_answer_does_not_replace_what_was_asked_for_since() {
    let (mut fx, gate) = Fixture::awkward(Some(0), false);
    let tracks = fx.tracks.clone();
    let app = fx.app.clone();
    let first =
        tokio::spawn(async move { app.dispatch(Command::PlayTracks { tracks, start: 0 }).await });
    // Let the first request get as far as waiting for its stream.
    tokio::task::yield_now().await;
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Loading);

    fx.send(Command::JumpTo(1)).await;
    assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t2"));

    gate.notify_one();
    first.await.expect("task ran").expect("command succeeds");
    fx.pump().await;
    assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t2"));
    assert_eq!(fx.playing().as_deref(), Some("t2"));
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);
}

#[tokio::test]
async fn stopping_drops_a_track_that_is_still_being_found() {
    let (mut fx, gate) = Fixture::awkward(Some(0), false);
    let tracks = fx.tracks.clone();
    let app = fx.app.clone();
    let first =
        tokio::spawn(async move { app.dispatch(Command::PlayTracks { tracks, start: 0 }).await });
    tokio::task::yield_now().await;

    fx.send(Command::Stop).await;
    gate.notify_one();
    first.await.expect("task ran").expect("command succeeds");
    fx.pump().await;
    assert_eq!(fx.engine.loaded_url(), None);
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Stopped);
}

#[tokio::test]
async fn removing_the_last_track_of_a_repeating_queue_goes_on_to_the_first() {
    let mut fx = Fixture::new();
    let tracks = fx.tracks[..3].to_vec();
    fx.send(Command::SetRepeat(RepeatMode::All)).await;
    fx.send(Command::PlayTracks { tracks, start: 2 }).await;
    fx.send(Command::RemoveFromQueue(2)).await;
    assert_eq!(fx.playing().as_deref(), Some("t1"));
    assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t1"));

    // Of the only one there is nothing to go on to.
    fx.send(Command::RemoveFromQueue(1)).await;
    fx.send(Command::RemoveFromQueue(0)).await;
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Stopped);
    assert_eq!(fx.engine.loaded_url(), None);
}

#[tokio::test]
async fn removing_the_current_track_moves_on_or_stops_at_the_end() {
    let mut fx = Fixture::new();
    let tracks = fx.tracks[..3].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 1 }).await;

    fx.send(Command::RemoveFromQueue(1)).await;
    assert_eq!(fx.queue_ids(), ["t1", "t3"]);
    assert_eq!(fx.playing().as_deref(), Some("t3"));
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);

    // Now the current track is the last one.
    fx.send(Command::RemoveFromQueue(1)).await;
    assert_eq!(fx.queue_ids(), ["t1"]);
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Stopped);
    assert_eq!(fx.engine.state(), EngineState::Idle);

    fx.send(Command::RemoveFromQueue(7)).await;
    assert_eq!(fx.queue_ids(), ["t1"]);
    fx.send(Command::RemoveFromQueue(0)).await;
    assert!(fx.app.queue().is_empty());
    assert_eq!(fx.app.snapshot().queue_index, None);
}

#[tokio::test]
async fn removing_another_track_leaves_playback_alone() {
    let mut fx = Fixture::new();
    let tracks = fx.tracks[..3].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 2 }).await;
    fx.send(Command::Seek(Duration::from_secs(20))).await;

    fx.send(Command::RemoveFromQueue(0)).await;
    assert_eq!(fx.queue_ids(), ["t2", "t3"]);
    assert_eq!(fx.app.snapshot().queue_index, Some(1));
    assert_eq!(fx.playing().as_deref(), Some("t3"));
    assert_eq!(
        fx.app.snapshot().position,
        Duration::from_secs(20),
        "the track was not restarted"
    );
}

#[tokio::test]
async fn removing_the_current_track_while_paused_stays_paused() {
    let mut fx = Fixture::new();
    let tracks = fx.tracks[..3].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    fx.send(Command::Pause).await;

    fx.send(Command::RemoveFromQueue(0)).await;
    assert_eq!(fx.playing().as_deref(), Some("t2"));
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Paused);
}

#[tokio::test]
async fn clearing_the_queue_stops_playback() {
    let mut fx = Fixture::new();
    let tracks = fx.tracks.clone();
    fx.send(Command::PlayTracks { tracks, start: 2 }).await;

    fx.send(Command::ClearQueue).await;
    assert!(fx.app.queue().is_empty());
    let snapshot = fx.app.snapshot();
    assert_eq!(snapshot.status, PlayerStatus::Stopped);
    assert_eq!((snapshot.queue_len, snapshot.queue_index), (0, None));
    assert_eq!(
        (snapshot.position, snapshot.duration),
        (Duration::ZERO, None)
    );
    assert_eq!(fx.engine.state(), EngineState::Idle);
}

#[tokio::test]
async fn autoplay_adds_similar_tracks_when_the_last_one_starts() {
    let mut fx = Fixture::new();
    fx.send(Command::SetAutoplay(true)).await;
    let tracks = fx.tracks[..2].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    fx.settle().await;
    assert_eq!(fx.queue_ids(), ["t1", "t2"], "not at the last track yet");

    fx.send(Command::Next).await;
    fx.settle().await;
    // What follows the last track, without the ones already queued.
    assert_eq!(fx.queue_ids(), ["t1", "t2", "t3", "t4", "t5"]);
    assert_eq!(fx.playing().as_deref(), Some("t2"), "playback carried on");
    assert_eq!(fx.app.snapshot().queue_len, 5);

    fx.engine.finish();
    fx.pump().await;
    assert_eq!(fx.playing().as_deref(), Some("t3"));
}

#[tokio::test]
async fn a_track_that_ends_before_more_arrive_waits_for_them() {
    let mut fx = Fixture::new();
    fx.send(Command::SetAutoplay(true)).await;
    let tracks = fx.tracks[..1].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;

    // The fetch has started but has had no chance to finish.
    fx.engine.finish();
    fx.pump().await;
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Loading);

    fx.settle().await;
    assert_eq!(fx.playing().as_deref(), Some("t2"));
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);
    assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t2"));
}

#[tokio::test]
async fn next_at_the_end_moves_on_once_more_tracks_arrive() {
    let mut fx = Fixture::new();
    fx.send(Command::SetAutoplay(true)).await;
    let tracks = fx.tracks[..1].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;

    fx.send(Command::Next).await;
    assert_eq!(fx.playing().as_deref(), Some("t1"), "still playing");
    fx.settle().await;
    assert_eq!(fx.playing().as_deref(), Some("t2"));
}

#[tokio::test]
async fn a_queue_changed_while_more_is_found_still_moves_on() {
    let mut fx = Fixture::new();
    fx.send(Command::SetAutoplay(true)).await;
    let tracks = fx.tracks[..2].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 1 }).await;
    fx.engine.finish();
    fx.pump().await;
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Loading);

    // The track that ended is another row now, and still the last.
    fx.send(Command::RemoveFromQueue(0)).await;
    fx.settle().await;
    assert_eq!(fx.playing().as_deref(), Some("t1"));
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);
}

#[tokio::test]
async fn a_song_added_while_nothing_more_is_found_is_played() {
    let (mut fx, _gate) = Fixture::awkward(None, true);
    fx.send(Command::SetAutoplay(true)).await;
    let tracks = fx.tracks[..1].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    fx.engine.finish();
    fx.pump().await;
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Loading);

    let added = fx.tracks[2].clone();
    fx.send(Command::Enqueue(vec![added])).await;
    fx.settle().await;
    assert_eq!(fx.playing().as_deref(), Some("t3"));
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);
}

#[tokio::test]
async fn a_queue_emptied_while_more_is_found_stays_empty() {
    let mut fx = Fixture::new();
    fx.send(Command::SetAutoplay(true)).await;
    let tracks = fx.tracks[..1].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    fx.send(Command::RemoveFromQueue(0)).await;
    fx.settle().await;
    assert_eq!(fx.queue_ids(), Vec::<String>::new());
}

#[tokio::test]
async fn songs_added_to_an_empty_queue_can_be_played() {
    for start in [Command::TogglePlayPause, Command::Next] {
        let mut fx = Fixture::new();
        let tracks = fx.tracks[..2].to_vec();
        fx.send(Command::Enqueue(tracks)).await;
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Stopped);

        fx.send(start.clone()).await;
        assert_eq!(fx.playing().as_deref(), Some("t1"), "{start:?}");
        assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t1"));
        fx.engine.finish();
        fx.pump().await;
        assert_eq!(fx.playing().as_deref(), Some("t2"), "{start:?}");
    }
}

#[tokio::test]
async fn the_queue_ends_where_it_ends_without_autoplay_or_when_repeating() {
    let mut fx = Fixture::new();
    let tracks = fx.tracks[..2].to_vec();
    fx.send(Command::PlayTracks {
        tracks: tracks.clone(),
        start: 1,
    })
    .await;
    fx.settle().await;
    assert_eq!(fx.queue_ids(), ["t1", "t2"], "autoplay is off");

    fx.send(Command::SetRepeat(RepeatMode::All)).await;
    fx.send(Command::SetAutoplay(true)).await;
    fx.settle().await;
    assert_eq!(
        fx.queue_ids(),
        ["t1", "t2"],
        "a repeating queue is not added to"
    );

    // Playing the queue once again: autoplay applies straight away.
    fx.send(Command::SetRepeat(RepeatMode::Off)).await;
    fx.settle().await;
    assert_eq!(fx.app.queue().len(), 5);
}

#[tokio::test]
async fn tracks_fetched_for_a_queue_that_was_replaced_are_dropped() {
    let mut fx = Fixture::new();
    fx.send(Command::SetAutoplay(true)).await;
    let first = fx.tracks[..2].to_vec();
    let second = fx.tracks[3..].to_vec();
    // At the last track, so a fetch starts; it cannot finish yet.
    fx.send(Command::PlayTracks {
        tracks: first,
        start: 1,
    })
    .await;
    fx.send(Command::PlayTracks {
        tracks: second,
        start: 0,
    })
    .await;
    fx.settle().await;
    assert_eq!(fx.queue_ids(), ["t4", "t5"]);

    // The new queue still gets its own when it reaches its end.
    fx.send(Command::Next).await;
    fx.settle().await;
    assert_eq!(fx.queue_ids(), ["t4", "t5", "t1", "t2", "t3"]);
}

#[tokio::test]
async fn when_nothing_more_can_be_found_playback_stops_and_says_why() {
    let (mut fx, _gate) = Fixture::awkward(None, true);
    fx.send(Command::SetAutoplay(true)).await;
    let mut events = fx.app.subscribe();
    let tracks = fx.tracks[..1].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    fx.engine.finish();
    fx.pump().await;
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Loading);

    fx.settle().await;
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Stopped);
    let mut messages = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let Event::Error(message) = event {
            messages.push(message);
        }
    }
    assert_eq!(messages.len(), 1);
    assert!(
        messages[0].starts_with("could not find more to play"),
        "{messages:?}"
    );
}

#[tokio::test]
async fn a_failed_fetch_for_a_track_still_playing_is_not_an_error() {
    let (mut fx, _gate) = Fixture::awkward(None, true);
    fx.send(Command::SetAutoplay(true)).await;
    let mut events = fx.app.subscribe();
    let tracks = fx.tracks[..1].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    fx.settle().await;
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);
    while let Ok(event) = events.try_recv() {
        assert!(!matches!(event, Event::Error(_)), "{event:?}");
    }
}

#[tokio::test]
async fn a_radio_plays_the_track_and_fills_the_queue_behind_it() {
    let mut fx = Fixture::new();
    // Asked for outright, so it works with autoplay off.
    let seed = fx.tracks[2].clone();
    fx.send(Command::StartRadio(seed)).await;
    assert_eq!(fx.playing().as_deref(), Some("t3"));
    fx.settle().await;
    assert_eq!(fx.queue_ids(), ["t3", "t1", "t2", "t4", "t5"]);
    assert_eq!(fx.app.snapshot().queue_index, Some(0));
}

#[tokio::test]
async fn a_link_to_a_track_starts_a_radio_from_it() {
    let mut fx = Fixture::new();
    fx.send(Command::OpenLink("https://fake.example/track/t4".into()))
        .await;
    fx.settle().await;
    assert_eq!(fx.playing().as_deref(), Some("t4"));
    assert_eq!(fx.app.queue().len(), 5);
}

#[tokio::test]
async fn a_link_nobody_recognises_is_reported() {
    let fx = Fixture::new();
    let mut events = fx.app.subscribe();
    for link in [
        "https://elsewhere.example/track/t4",
        "https://fake.example/track/no-such-track",
    ] {
        assert!(
            fx.app
                .dispatch(Command::OpenLink(link.into()))
                .await
                .is_err(),
            "{link}"
        );
        assert!(
            matches!(events.try_recv(), Ok(Event::Error(_))),
            "{link} was not reported"
        );
    }
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Stopped);
}

#[tokio::test]
async fn settings_follow_what_the_player_is_told() {
    let mut fx = Fixture::new();
    let mut events = fx.app.subscribe();
    fx.send(Command::SetVolume(0.25)).await;
    fx.send(Command::SetSpeed(1.5)).await;
    fx.send(Command::SetAutoplay(true)).await;

    let settings = fx.app.settings();
    assert_eq!(settings.playback.volume, 0.25);
    assert_eq!(settings.playback.speed, 1.5);
    assert!(settings.playback.autoplay);
    let mut changes = 0;
    while let Ok(event) = events.try_recv() {
        if event == Event::SettingsChanged {
            changes += 1;
        }
    }
    assert_eq!(changes, 3);
}

#[tokio::test]
async fn settings_that_are_only_kept_are_changed_by_command() {
    use crate::settings::{AccentSource, FontSize};

    let fx = Fixture::new();
    let mut events = fx.app.subscribe();
    fx.app.dispatch(Command::SetVolume(0.4)).await.expect("set");

    let mut appearance = fx.app.settings().appearance;
    appearance.theme = "  nord ".to_owned();
    appearance.accent_source = AccentSource::Custom;
    appearance.accent_color = "not a colour".to_owned();
    appearance.font_size = FontSize::Large;
    fx.app
        .dispatch(Command::SetAppearance(appearance.clone()))
        .await
        .expect("set");
    let kept = fx.app.settings().appearance;
    assert_eq!(kept.theme, "nord");
    assert_eq!(kept.accent_color, "#b0b0b0");
    assert_eq!(kept.font_size, FontSize::Large);

    let mut general = fx.app.settings().general;
    general.minimize_to_tray = false;
    fx.app
        .dispatch(Command::SetGeneral(general))
        .await
        .expect("set");
    assert!(!fx.app.settings().general.minimize_to_tray);

    // Telling it what it already has is not a change.
    let changes = |events: &mut broadcast::Receiver<Event>| {
        let mut count = 0;
        while let Ok(event) = events.try_recv() {
            if event == Event::SettingsChanged {
                count += 1;
            }
        }
        count
    };
    assert_eq!(changes(&mut events), 3);
    fx.app
        .dispatch(Command::SetAppearance(kept))
        .await
        .expect("set");
    assert_eq!(changes(&mut events), 0);

    // An import leaves the playback settings alone, and what the old
    // app knew nothing of: the update setting, and the plugins that
    // are on with what was agreed for each.
    let mut general = fx.app.settings().general;
    general.check_for_updates = false;
    fx.app
        .dispatch(Command::SetGeneral(general))
        .await
        .expect("set");
    fx.app
        .dispatch(Command::SetPluginEnabled {
            id: "scrobbler".into(),
            enabled: true,
        })
        .await
        .expect("enabled");
    let mut imported = Settings::default();
    imported.general.start_minimized = true;
    imported.playback.volume = 1.0;
    imported.plugins.enabled = vec!["sleep-timer".into(), "scrobbler".into()];
    fx.app
        .dispatch(Command::ImportSettings(Box::new(imported)))
        .await
        .expect("imported");
    let settings = fx.app.settings();
    assert!(settings.general.start_minimized);
    assert!(!settings.general.check_for_updates);
    assert_eq!(settings.playback.volume, 0.4);
    assert_eq!(settings.appearance.theme, "system");
    assert_eq!(settings.plugins.enabled, ["scrobbler", "sleep-timer"]);
    // The imported one has not been agreed to, so it does not run yet.
    assert!(settings.plugins.granted.contains_key("scrobbler"));
    assert!(!settings.plugins.granted.contains_key("sleep-timer"));
    while events.try_recv().is_ok() {}

    fx.app.dispatch(Command::ShowSettings).await.expect("asked");
    let mut asked = false;
    while let Ok(event) = events.try_recv() {
        asked |= event == Event::ShowSettingsRequested;
    }
    assert!(asked);
}

#[tokio::test]
async fn restoring_settings_sets_the_volume_and_speed() {
    let fx = Fixture::new();
    let mut settings = Settings::default();
    settings.playback.volume = 0.6;
    settings.playback.speed = 1.25;
    // A value the engine could not use, as a hand-edited file may hold.
    settings.playback.speed = 99.0;
    fx.app.restore(settings.clone());
    assert_eq!(fx.engine.volume(), 0.6);
    assert_eq!(fx.app.snapshot().volume, 0.6);
    assert_eq!(fx.app.snapshot().speed, 1.0);
    assert_eq!(fx.engine.speed(), 1.0);

    settings.playback.speed = 1.25;
    fx.app.restore(settings);
    assert_eq!(fx.engine.speed(), 1.25);
    assert_eq!(fx.app.settings().playback.speed, 1.25);
}

#[tokio::test]
async fn the_tray_says_when_it_is_on_show() {
    let mut fx = Fixture::new();
    let mut events = fx.app.subscribe();
    assert!(!fx.app.tray_present());
    fx.send(Command::SetTrayPresent(true)).await;
    assert!(fx.app.tray_present());
    assert_eq!(events.try_recv(), Ok(Event::TrayChanged(true)));
}

#[tokio::test]
async fn the_track_before_is_silenced_while_the_next_one_is_found() {
    let (mut fx, gate) = Fixture::awkward(Some(1), false);
    let tracks = fx.tracks.clone();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    fx.send(Command::Seek(Duration::from_secs(30))).await;
    assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t1"));

    let app = fx.app.clone();
    let jump = tokio::spawn(async move { app.dispatch(Command::Next).await });
    tokio::task::yield_now().await;
    fx.pump().await;
    let snapshot = fx.app.snapshot();
    assert_eq!(snapshot.status, PlayerStatus::Loading);
    assert_eq!(
        snapshot.track.map(|t| t.id.raw().to_owned()).as_deref(),
        Some("t2")
    );
    assert_eq!(snapshot.position, Duration::ZERO);
    assert_eq!(fx.engine.loaded_url(), None, "the old track was stopped");

    // A position the old track reported just before it stopped.
    fx.app
        .on_audio_event(AudioEvent::Position(Duration::from_secs(31)))
        .await;
    assert_eq!(fx.app.snapshot().position, Duration::ZERO);

    gate.notify_one();
    jump.await.expect("task ran").expect("command succeeds");
    fx.pump().await;
    assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t2"));
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);
}

#[tokio::test]
async fn a_late_length_of_the_track_before_is_not_the_next_ones() {
    let (mut fx, gate) = Fixture::awkward(Some(1), false);
    let tracks = fx.tracks.clone();
    let own = tracks[1].duration;
    let late = AudioEvent::Duration(Duration::from_secs(4321));
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;

    // While the next track's stream is being found.
    let app = fx.app.clone();
    let jump = tokio::spawn(async move { app.dispatch(Command::Next).await });
    tokio::task::yield_now().await;
    fx.pump().await;
    fx.app.on_audio_event(late.clone()).await;
    assert_eq!(fx.app.snapshot().duration, own, "still being found");

    // Once the engine was handed it, and has yet to say a word of it.
    gate.notify_one();
    jump.await.expect("task ran").expect("command succeeds");
    fx.app.on_audio_event(late).await;
    assert_eq!(fx.app.snapshot().duration, own, "only just handed over");

    // What the engine says of the track itself counts, before it plays
    // as well: an engine may say it only once.
    let buffering = AudioEvent::State(EngineState::Buffering);
    fx.app.on_audio_event(buffering).await;
    let length = Duration::from_secs(207);
    fx.app.on_audio_event(AudioEvent::Duration(length)).await;
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Loading);
    assert_eq!(fx.app.snapshot().duration, Some(length));
}

#[tokio::test]
async fn a_repeated_track_is_not_looked_for_again() {
    let (mut fx, _gate) = Fixture::awkward(None, false);
    let tracks = vec![fx.tracks[0].clone()];
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    fx.send(Command::SetRepeat(RepeatMode::One)).await;

    for _ in 0..3 {
        fx.engine.finish();
        fx.pump().await;
        fx.settle().await;
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);
        assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t1"));
    }
    assert_eq!(fx.asked(), ["t1"]);
}

#[tokio::test]
async fn the_next_stream_is_found_while_the_current_track_plays() {
    let (mut fx, _gate) = Fixture::awkward(None, false);
    let tracks = fx.tracks[..3].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    fx.settle().await;
    assert_eq!(fx.asked(), ["t1", "t2"]);
    assert_eq!(fx.playing().as_deref(), Some("t1"), "nothing moved");

    // Moving on uses what was found, and looks one further ahead.
    fx.send(Command::Next).await;
    fx.settle().await;
    assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t2"));
    assert_eq!(fx.asked(), ["t1", "t2", "t3"]);

    // Going back uses what is still kept.
    fx.send(Command::Previous).await;
    fx.settle().await;
    assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t1"));
    assert_eq!(fx.asked(), ["t1", "t2", "t3"]);
}

#[tokio::test]
async fn a_track_added_behind_the_last_one_is_found_ahead_too() {
    let (mut fx, _gate) = Fixture::awkward(None, false);
    let tracks = vec![fx.tracks[0].clone()];
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    fx.settle().await;
    assert_eq!(fx.asked(), ["t1"]);

    fx.send(Command::Enqueue(vec![fx.tracks[2].clone()])).await;
    fx.settle().await;
    assert_eq!(fx.asked(), ["t1", "t3"]);

    // Something put in front of it becomes the next one instead.
    fx.send(Command::PlayNext(fx.tracks[1].clone())).await;
    fx.settle().await;
    assert_eq!(fx.asked(), ["t1", "t3", "t2"]);
}

#[tokio::test]
async fn moving_on_waits_for_a_search_already_under_way() {
    let (mut fx, gate) = Fixture::awkward(Some(1), false);
    let tracks = fx.tracks[..2].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    fx.settle().await;
    assert_eq!(fx.asked(), ["t1", "t2"], "the slow one is being found");

    let app = fx.app.clone();
    let jump = tokio::spawn(async move { app.dispatch(Command::Next).await });
    fx.settle().await;
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Loading);

    gate.notify_one();
    jump.await.expect("task ran").expect("command succeeds");
    fx.pump().await;
    assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t2"));
    assert_eq!(fx.asked(), ["t1", "t2"], "asked once, not twice");
}

#[tokio::test]
async fn streams_are_asked_for_as_the_account_only_when_the_user_chose_it() {
    let (mut fx, _gate) = Fixture::awkward(None, false);
    let tracks = fx.tracks[..2].to_vec();
    let start = |tracks: &[Track]| Command::PlayTracks {
        tracks: tracks.to_vec(),
        start: 0,
    };
    assert!(!fx.app.settings().playback.signed_in_streams);
    fx.send(start(&tracks)).await;
    fx.settle().await;
    assert_eq!(fx.asked(), ["t1", "t2"], "the next one is found ahead");

    // Switching it on drops what was found as nobody, and the track
    // that follows is found again at once.
    let mut events = fx.app.subscribe();
    fx.send(Command::SetSignedInStreams(true)).await;
    fx.settle().await;
    assert!(fx.app.settings().playback.signed_in_streams);
    let heard: Vec<Event> = std::iter::from_fn(|| events.try_recv().ok()).collect();
    assert!(heard.contains(&Event::SettingsChanged));
    assert_eq!(fx.asked(), ["t1", "t2", "t2+account"]);
    fx.send(start(&tracks)).await;
    fx.settle().await;
    assert_eq!(fx.asked(), ["t1", "t2", "t2+account", "t1+account"]);

    // Choosing what is already chosen changes nothing.
    let mut events = fx.app.subscribe();
    fx.send(Command::SetSignedInStreams(true)).await;
    fx.settle().await;
    assert!(events.try_recv().is_err());
    assert_eq!(fx.asked().len(), 4);
}

#[tokio::test]
async fn a_change_of_quality_holds_from_the_next_track_loaded() {
    let mut fx = playing_ahead(3).await;
    assert_eq!(
        fx.app.settings().playback.audio_quality,
        AudioQuality::Normal
    );
    assert_eq!(fx.asked(), ["t1", "t2"]);
    assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t2"));

    // The stream the engine was to play next was found at the old
    // quality: it is taken back at once. The track that is playing
    // plays on.
    let mut events = fx.app.subscribe();
    fx.app
        .dispatch(Command::SetAudioQuality(AudioQuality::High))
        .await
        .expect("command succeeds");
    assert_eq!(fx.engine.queued_url(), None);
    assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t1"));
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);
    assert_eq!(fx.app.settings().playback.audio_quality, AudioQuality::High);
    let heard: Vec<Event> = std::iter::from_fn(|| events.try_recv().ok()).collect();
    assert!(heard.contains(&Event::SettingsChanged), "{heard:?}");

    // The track that follows is found again, at the new quality, and
    // handed over. The playing one is never asked about again.
    fx.settle().await;
    assert_eq!(fx.asked(), ["t1", "t2", "t2@high"]);
    assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t2"));
    assert_eq!(fx.playing().as_deref(), Some("t1"));

    // Moving on plays that stream, and looks one further ahead.
    fx.engine.finish();
    fx.pump().await;
    fx.settle().await;
    assert_eq!(fx.playing().as_deref(), Some("t2"));
    assert_eq!(fx.asked(), ["t1", "t2", "t2@high", "t3@high"]);

    // The first track's stream was found at the old quality and is
    // not kept: going back to it asks afresh.
    fx.send(Command::Previous).await;
    fx.settle().await;
    assert_eq!(fx.playing().as_deref(), Some("t1"));
    assert_eq!(fx.asked()[4..], ["t1@high"], "{:?}", fx.asked());

    // Choosing what is already chosen changes nothing and asks nothing.
    let asked = fx.asked().len();
    let mut events = fx.app.subscribe();
    fx.send(Command::SetAudioQuality(AudioQuality::High)).await;
    fx.settle().await;
    assert!(events.try_recv().is_err());
    assert_eq!(fx.asked().len(), asked);
    assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t2"));
}

#[tokio::test(start_paused = true)]
async fn trying_each_quality_in_turn_asks_once_and_only_about_the_next_track() {
    let (mut fx, _gate) = Fixture::awkward(None, false);
    fx.app.set_delays(LOAD_DELAY, AHEAD_DELAY);
    let tracks = fx.tracks[..5].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    tokio::time::sleep(AHEAD_DELAY + LOAD_DELAY).await;
    fx.settle().await;
    assert_eq!(fx.asked(), ["t1", "t2"]);

    // Someone clicking through the choices, quicker than the wait.
    for quality in [AudioQuality::Low, AudioQuality::High, AudioQuality::Low] {
        fx.send(Command::SetAudioQuality(quality)).await;
        tokio::time::sleep(AHEAD_DELAY / 10).await;
        fx.settle().await;
    }
    assert_eq!(fx.asked(), ["t1", "t2"], "not while it is still changing");
    assert_eq!(fx.engine.queued_url(), None, "nor is the old one played");

    tokio::time::sleep(AHEAD_DELAY).await;
    fx.settle().await;
    assert_eq!(fx.asked(), ["t1", "t2", "t2@low"]);
    assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t2"));
    // And however long it is left, nothing more of the queue.
    tokio::time::sleep(Duration::from_secs(600)).await;
    fx.settle().await;
    assert_eq!(fx.asked(), ["t1", "t2", "t2@low"]);
}

#[tokio::test]
async fn a_track_being_found_when_the_quality_changes_is_not_asked_about_twice() {
    // The first track's stream is slow to find.
    let (mut fx, gate) = Fixture::awkward(Some(0), false);
    let tracks = fx.tracks[..2].to_vec();
    let app = fx.app.clone();
    let play =
        tokio::spawn(async move { app.dispatch(Command::PlayTracks { tracks, start: 0 }).await });
    fx.settle().await;
    assert_eq!(fx.asked(), ["t1"]);
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Loading);

    // The load under way is left to finish as it began. Only the
    // track after it is asked about at the new quality.
    fx.send(Command::SetAudioQuality(AudioQuality::Low)).await;
    fx.settle().await;
    assert_eq!(fx.asked(), ["t1", "t2@low"]);
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Loading);

    gate.notify_one();
    play.await
        .expect("not cancelled")
        .expect("command succeeds");
    fx.pump().await;
    fx.settle().await;
    assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t1"));
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);
    assert_eq!(fx.asked(), ["t1", "t2@low"]);
    assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t2"));
}

#[tokio::test]
async fn the_browsers_to_sign_in_from_are_the_providers_to_say() {
    let mut fx = Fixture::new();
    let provider = fx.tracks[0].id.provider().clone();
    let browsers = fx.app.sign_in_browsers(&provider).await;
    let ids: Vec<&str> = browsers.iter().map(|browser| browser.id.as_str()).collect();
    assert_eq!(
        ids,
        [FakeProvider::BROWSER, FakeProvider::BROWSER_SIGNED_OUT]
    );
    let nowhere = ProviderId::new("nowhere").expect("valid id");
    assert_eq!(fx.app.sign_in_browsers(&nowhere).await, Vec::new());

    // One that is not signed in: the failure goes to whoever asked,
    // and nobody is signed in.
    let signed_out = Command::SignIn {
        provider: provider.clone(),
        credentials: Credentials::Browser(FakeProvider::BROWSER_SIGNED_OUT.to_owned()),
    };
    let error = fx.app.dispatch(signed_out).await.expect_err("refused");
    assert!(error.to_string().contains("not signed in"), "{error}");
    assert_eq!(fx.app.account(&provider), AuthState::SignedOut);

    // One that is: signed in, and everyone hears of it.
    let mut events = fx.app.subscribe();
    fx.send(Command::SignIn {
        provider: provider.clone(),
        credentials: Credentials::Browser(FakeProvider::BROWSER.to_owned()),
    })
    .await;
    assert!(matches!(fx.app.account(&provider), AuthState::SignedIn(_)));
    assert_eq!(
        events.try_recv(),
        Ok(Event::AccountChanged(provider.clone()))
    );
}

#[tokio::test(start_paused = true)]
async fn skipping_through_a_queue_asks_only_about_the_track_stopped_at() {
    let (mut fx, _gate) = Fixture::awkward(None, false);
    fx.app.set_delays(LOAD_DELAY, AHEAD_DELAY);
    let tracks = fx.tracks[..5].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    assert_eq!(fx.asked(), ["t1"]);

    // Three skips, each sooner after the last than the wait.
    let mut skips = Vec::new();
    for _ in 0..3 {
        let app = fx.app.clone();
        skips.push(tokio::spawn(
            async move { app.dispatch(Command::Next).await },
        ));
        tokio::time::sleep(LOAD_DELAY / 5).await;
    }
    for skip in skips {
        skip.await
            .expect("not cancelled")
            .expect("command succeeds");
    }
    fx.pump().await;
    assert_eq!(fx.playing().as_deref(), Some("t4"));
    assert_eq!(fx.asked(), ["t1", "t4"], "nobody stopped at t2 or t3");

    // Left alone, the track that follows is asked about, and no more
    // than that however long the queue is left.
    tokio::time::sleep(AHEAD_DELAY + LOAD_DELAY).await;
    fx.settle().await;
    assert_eq!(fx.asked(), ["t1", "t4", "t5"]);
    tokio::time::sleep(Duration::from_secs(600)).await;
    fx.settle().await;
    assert_eq!(fx.asked(), ["t1", "t4", "t5"]);
}

#[tokio::test(start_paused = true)]
async fn a_burst_of_queue_changes_asks_about_the_next_track_once() {
    let (mut fx, _gate) = Fixture::awkward(None, false);
    fx.app.set_delays(LOAD_DELAY, AHEAD_DELAY);
    let tracks = fx.tracks[..5].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    fx.settle().await;
    assert_eq!(fx.asked(), ["t1"], "the queue has only just been made");
    tokio::time::sleep(AHEAD_DELAY + LOAD_DELAY).await;
    fx.settle().await;
    assert_eq!(fx.asked(), ["t1", "t2"], "one track ahead, not four");

    // The track that follows is taken out, then the one that took its
    // place: what follows changed twice in a moment.
    for _ in 0..2 {
        fx.send(Command::RemoveFromQueue(1)).await;
        tokio::time::sleep(AHEAD_DELAY / 10).await;
        fx.settle().await;
    }
    assert_eq!(fx.queue_ids(), ["t1", "t4", "t5"]);
    assert_eq!(fx.asked(), ["t1", "t2"], "not while it is still changing");
    tokio::time::sleep(AHEAD_DELAY).await;
    fx.settle().await;
    assert_eq!(fx.asked(), ["t1", "t2", "t4"], "t3 was never going to play");
}

#[tokio::test(start_paused = true)]
async fn a_track_stopped_before_its_stream_was_asked_for_is_never_asked_about() {
    let (mut fx, _gate) = Fixture::awkward(None, false);
    fx.app.set_delays(LOAD_DELAY, AHEAD_DELAY);
    let tracks = fx.tracks[..2].to_vec();
    let app = fx.app.clone();
    let play =
        tokio::spawn(async move { app.dispatch(Command::PlayTracks { tracks, start: 0 }).await });
    tokio::time::sleep(LOAD_DELAY / 5).await;
    fx.send(Command::Stop).await;
    play.await
        .expect("not cancelled")
        .expect("command succeeds");
    tokio::time::sleep(Duration::from_secs(60)).await;
    fx.settle().await;
    assert!(fx.asked().is_empty(), "{:?}", fx.asked());
}

#[tokio::test]
async fn a_kept_stream_that_stopped_working_is_looked_for_again_once() {
    let (mut fx, _gate) = Fixture::awkward(None, false);
    let tracks = vec![fx.tracks[0].clone()];
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    fx.send(Command::SetRepeat(RepeatMode::One)).await;
    fx.engine.finish();
    fx.pump().await;
    assert_eq!(fx.asked(), ["t1"], "the second time used the kept stream");

    let mut events = fx.app.subscribe();
    let refused = || AudioEvent::Failed(AudioError::Stream("refused".into()));
    fx.app.on_audio_event(refused()).await;
    fx.pump().await;
    assert_eq!(fx.asked(), ["t1", "t1"]);
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);
    while let Ok(event) = events.try_recv() {
        assert!(!matches!(event, Event::Error(_)), "{event:?}");
    }

    // A stream found just now that fails is a real failure.
    fx.app.on_audio_event(refused()).await;
    fx.pump().await;
    assert_eq!(fx.asked(), ["t1", "t1"]);
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Stopped);
    let mut reported = false;
    while let Ok(event) = events.try_recv() {
        reported |= matches!(event, Event::Error(_));
    }
    assert!(reported);
}

/// Plays the first `count` tracks from the first, and waits until the
/// stream that follows has been found and handed to the engine.
async fn playing_ahead(count: usize) -> Fixture {
    let (mut fx, _gate) = Fixture::awkward(None, false);
    let tracks = fx.tracks[..count].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    fx.settle().await;
    fx
}

#[tokio::test]
async fn the_engine_goes_on_to_the_next_track_by_itself() {
    let mut fx = playing_ahead(3).await;
    assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t2"));
    assert_eq!(fx.asked(), ["t1", "t2"]);

    let mut events = fx.app.subscribe();
    fx.engine.finish();
    fx.pump().await;
    // The cursor moved once, and the engine was not handed the stream
    // again: it was already playing it.
    let snapshot = fx.app.snapshot();
    assert_eq!(snapshot.queue_index, Some(1));
    assert_eq!(snapshot.status, PlayerStatus::Playing);
    assert_eq!(snapshot.position, Duration::ZERO);
    assert_eq!(fx.playing().as_deref(), Some("t2"));
    assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t2"));
    // Listeners hear of it as of any other change of track, and never
    // that playback stopped or a track was loading in between.
    let heard: Vec<Event> = std::iter::from_fn(|| events.try_recv().ok()).collect();
    assert_eq!(heard.first(), Some(&Event::QueueChanged), "{heard:?}");
    assert_eq!(
        heard
            .iter()
            .filter(|event| **event == Event::QueueChanged)
            .count(),
        1
    );
    let players: Vec<&PlayerSnapshot> = heard
        .iter()
        .filter_map(|event| match event {
            Event::Player(snapshot) => Some(&**snapshot),
            _ => None,
        })
        .collect();
    assert!(!players.is_empty(), "{heard:?}");
    for snapshot in players {
        assert_eq!(snapshot.status, PlayerStatus::Playing);
        assert_eq!(
            snapshot.track.as_ref().map(|track| track.id.raw()),
            Some("t2")
        );
    }

    // One stream further ahead is found and queued, and no more.
    fx.settle().await;
    assert_eq!(fx.asked(), ["t1", "t2", "t3"]);
    assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t3"));
    fx.engine.finish();
    fx.pump().await;
    fx.settle().await;
    assert_eq!(fx.playing().as_deref(), Some("t3"));
    assert_eq!(fx.asked(), ["t1", "t2", "t3"]);
}

#[tokio::test]
async fn the_last_track_has_nothing_queued_behind_it_and_ends() {
    let mut fx = playing_ahead(2).await;
    fx.engine.finish();
    fx.pump().await;
    fx.settle().await;
    assert_eq!(fx.playing().as_deref(), Some("t2"));
    assert_eq!(fx.engine.queued_url(), None);

    fx.engine.finish();
    fx.pump().await;
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Stopped);
    assert_eq!(fx.app.snapshot().queue_index, Some(1));
    assert_eq!(fx.engine.loaded_url(), None);
}

#[tokio::test]
async fn a_change_to_the_queue_replaces_what_the_engine_had_queued() {
    let mut fx = playing_ahead(3).await;
    assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t2"));

    // Taken back at once, before the new track's stream is found.
    fx.send(Command::PlayNext(fx.tracks[3].clone())).await;
    assert_eq!(fx.engine.queued_url(), None);
    fx.settle().await;
    assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t4"));

    fx.send(Command::RemoveFromQueue(1)).await;
    assert_eq!(fx.engine.queued_url(), None);
    fx.settle().await;
    assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t2"));

    fx.send(Command::MoveInQueue { from: 2, to: 1 }).await;
    fx.settle().await;
    assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t3"));

    // Shuffling mixes what follows; whatever comes first is queued.
    fx.send(Command::SetShuffle(true)).await;
    assert_eq!(fx.engine.queued_url(), None);
    fx.settle().await;
    let next = fx.queue_ids()[1].clone();
    assert_eq!(fx.engine.queued_url(), Some(format!("fake://{next}")));

    // And the engine goes on to that one.
    fx.engine.finish();
    fx.pump().await;
    assert_eq!(fx.playing(), Some(next.clone()));
    assert_eq!(fx.engine.loaded_url(), Some(format!("fake://{next}")));

    fx.send(Command::ClearQueue).await;
    fx.settle().await;
    assert_eq!(fx.engine.queued_url(), None);
    assert_eq!(fx.asked().len(), 4, "{:?}", fx.asked());
}

#[tokio::test]
async fn tracks_fetched_for_the_end_of_the_queue_are_queued_in_the_engine() {
    let mut fx = Fixture::new();
    fx.send(Command::SetAutoplay(true)).await;
    let tracks = vec![fx.tracks[0].clone()];
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    fx.settle().await;
    fx.settle().await;
    let ids = fx.queue_ids();
    assert!(ids.len() > 1, "{ids:?}");
    assert_eq!(fx.engine.queued_url(), Some(format!("fake://{}", ids[1])));
}

#[tokio::test]
async fn repeating_one_track_queues_it_behind_itself() {
    let mut fx = playing_ahead(2).await;
    fx.send(Command::SetRepeat(RepeatMode::One)).await;
    assert_eq!(fx.engine.queued_url(), None, "t2 no longer follows");
    fx.settle().await;
    assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t1"));

    for _ in 0..3 {
        fx.engine.finish();
        fx.pump().await;
        assert_eq!(fx.app.snapshot().queue_index, Some(0));
        assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);
        assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t1"));
        fx.settle().await;
        assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t1"));
    }
    assert_eq!(fx.asked(), ["t1", "t2"]);

    // Repeating the whole queue makes the first track follow the last.
    fx.send(Command::SetRepeat(RepeatMode::All)).await;
    fx.settle().await;
    assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t2"));
    fx.engine.finish();
    fx.pump().await;
    fx.settle().await;
    assert_eq!(fx.playing().as_deref(), Some("t2"));
    assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t1"));
}

#[tokio::test]
async fn a_hand_over_heard_of_after_a_jump_changes_nothing() {
    let mut fx = playing_ahead(4).await;
    assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t2"));

    // The engine went on to t2 just as the user chose t4: its word of
    // it arrives after t4 was loaded over it.
    fx.app
        .dispatch(Command::JumpTo(3))
        .await
        .expect("command succeeds");
    fx.app
        .on_audio_event(AudioEvent::Advanced("fake://t2".into()))
        .await;
    fx.pump().await;
    assert_eq!(fx.playing().as_deref(), Some("t4"));
    assert_eq!(fx.app.snapshot().queue_index, Some(3));
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);
    assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t4"));
    assert_eq!(fx.engine.queued_url(), None, "t4 is the last track");

    // The same after a stop.
    fx.send(Command::JumpTo(0)).await;
    fx.settle().await;
    assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t2"));
    fx.send(Command::Stop).await;
    fx.app
        .on_audio_event(AudioEvent::Advanced("fake://t2".into()))
        .await;
    fx.pump().await;
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Stopped);
    assert_eq!(fx.app.snapshot().queue_index, Some(0));
    assert_eq!(fx.engine.loaded_url(), None);
}

#[tokio::test]
async fn an_engine_that_went_on_to_a_stream_taken_back_is_put_right() {
    let mut fx = playing_ahead(3).await;
    // t2 is taken out as t1 ends: the engine was already on its way
    // into it.
    fx.send(Command::RemoveFromQueue(1)).await;
    assert_eq!(fx.queue_ids(), ["t1", "t3"]);
    fx.app
        .on_audio_event(AudioEvent::Advanced("fake://t2".into()))
        .await;
    fx.pump().await;
    assert_eq!(fx.playing().as_deref(), Some("t3"));
    assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t3"));
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);

    // With nothing left to follow, playback ends.
    let mut fx = playing_ahead(2).await;
    fx.send(Command::RemoveFromQueue(1)).await;
    fx.app
        .on_audio_event(AudioEvent::Advanced("fake://t2".into()))
        .await;
    // What the engine said of the unwanted stream before it was
    // stopped must not show as a track loading.
    fx.app
        .on_audio_event(AudioEvent::State(EngineState::Buffering))
        .await;
    fx.pump().await;
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Stopped);
    assert_eq!(fx.engine.loaded_url(), None);
}

#[tokio::test]
async fn a_queued_stream_that_fails_is_looked_for_again_and_never_skipped() {
    let mut fx = playing_ahead(3).await;
    fx.engine.finish();
    fx.pump().await;
    assert_eq!(fx.playing().as_deref(), Some("t2"));
    assert_eq!(fx.asked(), ["t1", "t2"]);

    // The stream found ahead of time no longer opens: asked for once
    // more, for the same track.
    let mut events = fx.app.subscribe();
    let refused = || AudioEvent::Failed(AudioError::Stream("refused".into()));
    fx.app.on_audio_event(refused()).await;
    fx.pump().await;
    assert_eq!(fx.asked(), ["t1", "t2", "t2"]);
    assert_eq!(fx.playing().as_deref(), Some("t2"));
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);
    while let Ok(event) = events.try_recv() {
        assert!(!matches!(event, Event::Error(_)), "{event:?}");
    }

    // Failing again stops playback on that track.
    fx.app.on_audio_event(refused()).await;
    fx.pump().await;
    fx.settle().await;
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Stopped);
    assert_eq!(fx.app.snapshot().queue_index, Some(1));
    assert_eq!(fx.engine.loaded_url(), None);
    assert_eq!(fx.engine.queued_url(), None);
}

#[tokio::test(start_paused = true)]
async fn nothing_is_queued_in_the_engine_until_the_queue_is_left_alone() {
    let (mut fx, _gate) = Fixture::awkward(None, false);
    fx.app.set_delays(LOAD_DELAY, AHEAD_DELAY);
    let tracks = fx.tracks[..4].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    fx.settle().await;
    assert_eq!(fx.engine.queued_url(), None);
    tokio::time::sleep(AHEAD_DELAY + LOAD_DELAY).await;
    fx.settle().await;
    assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t2"));

    // Each change takes the queued stream back at once and puts off
    // handing over the next.
    fx.send(Command::RemoveFromQueue(1)).await;
    assert_eq!(fx.engine.queued_url(), None);
    tokio::time::sleep(AHEAD_DELAY / 2).await;
    fx.send(Command::Pause).await;
    fx.send(Command::Play).await;
    fx.settle().await;
    assert_eq!(fx.engine.queued_url(), None, "the queue has not settled");
    tokio::time::sleep(AHEAD_DELAY).await;
    fx.settle().await;
    assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t3"));
    assert_eq!(fx.asked(), ["t1", "t2", "t3"]);
}

#[tokio::test]
async fn shuffling_and_moving_leave_the_playing_track_alone() {
    let (mut fx, _gate) = Fixture::awkward(None, false);
    let tracks = fx.tracks.clone();
    let all = tracks.len();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    fx.settle().await;
    let mut events = fx.app.subscribe();

    fx.send(Command::SetShuffle(true)).await;
    fx.settle().await;
    let snapshot = fx.app.snapshot();
    assert!(snapshot.shuffle);
    assert_eq!(snapshot.status, PlayerStatus::Playing);
    assert_eq!(fx.playing().as_deref(), Some("t1"));
    assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t1"));
    assert!(matches!(events.try_recv(), Ok(Event::QueueChanged)));

    // Whatever follows now has its stream found ahead of time.
    let next = fx.queue_ids()[1].clone();
    assert!(fx.asked().contains(&next), "{:?} lacks {next}", fx.asked());

    fx.send(Command::MoveInQueue {
        from: 0,
        to: all - 1,
    })
    .await;
    assert_eq!(fx.app.snapshot().queue_index, Some(all - 1));
    assert_eq!(fx.playing().as_deref(), Some("t1"));
    assert_eq!(fx.engine.loaded_url().as_deref(), Some("fake://t1"));

    fx.send(Command::SetShuffle(false)).await;
    let ids = fx.queue_ids();
    let mut sorted = ids.clone();
    sorted.sort();
    assert_eq!(ids.len(), all);
    assert_eq!(fx.playing().as_deref(), Some("t1"));
    assert!(!fx.app.snapshot().shuffle);
    assert_eq!(sorted.len(), all);
}

#[tokio::test]
async fn a_link_to_a_page_asks_the_interface_to_show_it() {
    let mut fx = Fixture::new();
    let mut events = fx.app.subscribe();
    fx.send(Command::OpenLink("https://fake.example/album/al2".into()))
        .await;
    let Ok(Event::OpenPageRequested(PageRef::Album(id))) = events.try_recv() else {
        panic!("the album was asked for");
    };
    assert_eq!(
        fx.app.snapshot().status,
        PlayerStatus::Stopped,
        "nothing plays"
    );

    // And the page can then be read through the App.
    let (album, tracks) = fx.app.album(&id).await.expect("the album opens");
    assert_eq!(album.title, "Lanterns");
    assert_eq!(tracks.len(), 2);

    fx.send(Command::OpenLink("https://fake.example/artist/ar1".into()))
        .await;
    assert!(matches!(
        events.try_recv(),
        Ok(Event::OpenPageRequested(PageRef::Artist(_)))
    ));
    fx.send(Command::OpenLink(
        "https://fake.example/playlist/pl1".into(),
    ))
    .await;
    let Ok(Event::OpenPageRequested(PageRef::Playlist(id))) = events.try_recv() else {
        panic!("the playlist was asked for");
    };
    assert_eq!(fx.app.playlist(&id).await.expect("opens").1.len(), 5);
}

#[tokio::test]
async fn a_link_from_before_the_window_opens_its_page_once_there_is_one() {
    let mut fx = Fixture::new();
    // Another client was listening all along; the window was not. Of two
    // links the last is the one that would be on show.
    let mut other = fx.app.subscribe();
    for link in ["artist/ar1", "album/al2"] {
        fx.send(Command::OpenLink(format!("https://fake.example/{link}")))
            .await;
        assert!(matches!(other.try_recv(), Ok(Event::OpenPageRequested(_))));
    }

    let (mut window, early) = fx.app.listen_for_pages();
    assert!(
        matches!(&early, Some(PageRef::Album(id)) if id.to_string() == "fake:al2"),
        "{early:?}"
    );
    assert_eq!(window.try_recv(), None, "and it is not heard twice");

    // From then on a link is an event and nothing is kept.
    fx.send(Command::OpenLink("https://fake.example/artist/ar1".into()))
        .await;
    assert!(matches!(
        window.try_recv(),
        Some(Heard::Event(Event::OpenPageRequested(PageRef::Artist(_))))
    ));
    assert_eq!(fx.app.listen_for_pages().1, None);
}

#[tokio::test]
async fn a_podcast_is_a_page_and_its_episodes_play_as_tracks_do() {
    let mut fx = Fixture::new();
    let mut events = fx.app.subscribe();
    fx.send(Command::OpenLink("https://fake.example/podcast/pc1".into()))
        .await;
    let Ok(Event::OpenPageRequested(PageRef::Podcast(id))) = events.try_recv() else {
        panic!("the podcast was asked for");
    };
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Stopped);

    let (podcast, episodes) = fx.app.podcast(&id).await.expect("the podcast opens");
    assert_eq!(podcast.title, "Signal and Noise");
    assert!(episodes.len() > 1);
    // An episode is a track to the queue: a long one, with whoever
    // makes the show where a song has its artist.
    let tracks: Vec<Track> = episodes.iter().map(|e| e.track.clone()).collect();
    let first = tracks[0].clone();
    assert!(
        first
            .duration
            .is_some_and(|length| length.as_secs() > 30 * 60)
    );
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    fx.settle().await;
    let snapshot = fx.app.snapshot();
    assert_eq!(snapshot.track.as_ref().map(|t| &t.id), Some(&first.id));
    assert_eq!(snapshot.queue_len, episodes.len());

    let other = PodcastId::new(ProviderId::new("nobody").unwrap(), "pc1").unwrap();
    assert!(matches!(
        fx.app.podcast(&other).await,
        Err(CoreError::UnknownProvider(_))
    ));
}

#[tokio::test]
async fn comments_are_read_through_the_app_a_part_at_a_time() {
    let fx = Fixture::new();
    let fake = ProviderId::new("fake").unwrap();
    assert!(fx.app.can(&fake, Capability::Comments));
    let track = TrackId::new(fake.clone(), "t1").unwrap();

    let first = fx.app.comments(&track, None).await.expect("comments");
    assert_eq!(first.total.as_deref(), Some("47"));
    assert_eq!(first.comments.len(), 20);
    let more = first.more.as_deref().expect("there are more");
    let next = fx.app.comments(&track, Some(more)).await.expect("more");
    assert_eq!(next.comments.len(), 20);
    assert_ne!(next.comments[0].id, first.comments[0].id);

    // A track nobody wrote under has none, which is not a failure.
    let quiet = TrackId::new(fake, "t3").unwrap();
    let none = fx.app.comments(&quiet, None).await.expect("no comments");
    assert!(none.comments.is_empty());
    assert_eq!(none.more, None);

    let other = TrackId::new(ProviderId::new("nobody").unwrap(), "t1").unwrap();
    assert!(matches!(
        fx.app.comments(&other, None).await,
        Err(CoreError::UnknownProvider(_))
    ));
}
#[tokio::test]
async fn signing_in_and_out_is_heard_by_everyone() {
    let mut fx = Fixture::new();
    let fake = ProviderId::new("fake").unwrap();
    let mut events = fx.app.subscribe();
    assert!(fx.app.can(&fake, Capability::Auth));
    assert_eq!(fx.app.account(&fake), AuthState::SignedOut);
    assert!(matches!(
        fx.app.library(&fake, LibrarySection::Playlists).await,
        Err(CoreError::Provider(ProviderError::AuthRequired))
    ));

    // A wrong word is an error for whoever asked, and nothing changes.
    let wrong = Command::SignIn {
        provider: fake.clone(),
        credentials: Credentials::CookieHeader("guess".into()),
    };
    assert!(fx.app.dispatch(wrong).await.is_err());
    assert!(events.try_recv().is_err());

    fx.send(Command::SignIn {
        provider: fake.clone(),
        credentials: FakeProvider::credentials(),
    })
    .await;
    assert_eq!(
        events.try_recv().ok(),
        Some(Event::AccountChanged(fake.clone()))
    );
    let AuthState::SignedIn(account) = fx.app.account(&fake) else {
        panic!("signed in");
    };
    assert_eq!(account.name, FakeProvider::LISTENER);
    let playlists = fx.app.library(&fake, LibrarySection::Playlists).await;
    assert_eq!(playlists.expect("the library opens").len(), 2);

    fx.send(Command::SignOut(fake.clone())).await;
    assert_eq!(
        events.try_recv().ok(),
        Some(Event::AccountChanged(fake.clone()))
    );
    assert_eq!(fx.app.account(&fake), AuthState::SignedOut);
}

#[tokio::test]
async fn a_sign_in_from_an_earlier_run_is_taken_up_at_start() {
    let fake = ProviderId::new("fake").unwrap();
    // The provider is already signed in, as it is once it has found
    // its saved sign-in; the core has not heard yet.
    let provider = FakeProvider::new();
    provider.sign_in(FakeProvider::credentials()).await.unwrap();
    let app = App::new(
        [Arc::new(provider) as Arc<dyn Provider>],
        Arc::new(NullEngine::new()),
    );
    assert_eq!(app.account(&fake), AuthState::SignedOut);
    let mut events = app.subscribe();
    app.refresh_accounts().await;
    assert_eq!(
        events.try_recv().ok(),
        Some(Event::AccountChanged(fake.clone()))
    );
    assert!(matches!(app.account(&fake), AuthState::SignedIn(_)));
    // Asking again changes nothing and says nothing.
    app.refresh_accounts().await;
    assert!(events.try_recv().is_err());
}

#[tokio::test]
async fn a_rating_reaches_the_service_the_queue_and_the_player() {
    let mut fx = Fixture::new();
    let fake = ProviderId::new("fake").unwrap();
    fx.send(Command::SignIn {
        provider: fake.clone(),
        credentials: FakeProvider::credentials(),
    })
    .await;
    let tracks = fx.tracks[..2].to_vec();
    let (first, second) = (tracks[0].id.clone(), tracks[1].id.clone());
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    fx.settle().await;
    let mut events = fx.app.subscribe();

    fx.send(Command::Rate {
        track: first.clone(),
        status: LikeStatus::Liked,
    })
    .await;
    assert_eq!(
        fx.app.snapshot().track.map(|track| track.like),
        Some(LikeStatus::Liked)
    );
    let heard: Vec<Event> = std::iter::from_fn(|| events.try_recv().ok()).collect();
    assert!(heard.iter().any(|event| matches!(event, Event::Player(_))));
    assert!(heard.contains(&Event::Rated {
        track: first.clone(),
        status: LikeStatus::Liked
    }));
    let liked = fx.app.library(&fake, LibrarySection::Liked).await.unwrap();
    assert_eq!(liked.len(), 1);

    // Rating a track that is queued but not playing leaves the player
    // alone.
    fx.send(Command::Rate {
        track: second.clone(),
        status: LikeStatus::Liked,
    })
    .await;
    let heard: Vec<Event> = std::iter::from_fn(|| events.try_recv().ok()).collect();
    assert!(!heard.iter().any(|event| matches!(event, Event::Player(_))));
    assert_eq!(fx.app.queue()[1].like, LikeStatus::Liked);

    // Signed out, a rating is refused, and the window is told why.
    fx.send(Command::SignOut(fake)).await;
    let mut events = fx.app.subscribe();
    let refused = fx
        .app
        .dispatch(Command::Rate {
            track: first,
            status: LikeStatus::Indifferent,
        })
        .await;
    assert!(matches!(
        refused,
        Err(CoreError::Provider(ProviderError::AuthRequired))
    ));
    assert_eq!(
        events.try_recv().ok(),
        Some(Event::Error("sign in to use this".into()))
    );
    assert!(events.try_recv().is_err());
}

#[tokio::test]
async fn playlist_edits_reach_the_service_and_are_announced() {
    let mut fx = Fixture::new();
    let fake = ProviderId::new("fake").unwrap();
    fx.send(Command::SignIn {
        provider: fake,
        credentials: FakeProvider::credentials(),
    })
    .await;
    let mix: PlaylistId = "fake:pl2".parse().unwrap();
    let track = fx.tracks[0].id.clone();
    let mut events = fx.app.subscribe();

    fx.send(Command::AddToPlaylist {
        playlist: mix.clone(),
        tracks: vec![track.clone()],
    })
    .await;
    assert_eq!(
        events.try_recv().ok(),
        Some(Event::PlaylistChanged(mix.clone()))
    );
    assert_eq!(fx.app.playlist(&mix).await.unwrap().1.len(), 3);

    fx.send(Command::RemoveFromPlaylist {
        playlist: mix.clone(),
        tracks: vec![track],
    })
    .await;
    assert_eq!(
        events.try_recv().ok(),
        Some(Event::PlaylistChanged(mix.clone()))
    );
    assert_eq!(fx.app.playlist(&mix).await.unwrap().1.len(), 2);
}

#[tokio::test]
async fn moods_and_genres_are_read_through_the_app() {
    let fx = Fixture::new();
    let fake = ProviderId::new("fake").unwrap();
    assert!(fx.app.can(&fake, Capability::Moods));
    let list = fx.app.moods(&fake).await.expect("the list opens");
    assert_eq!(list.shelves.len(), 2);
    let Some(Item::Category(first)) = list.shelves[0].items.first() else {
        panic!("a mood");
    };
    let page = fx.app.category(&first.id).await.expect("a mood opens");
    assert_eq!(page.title, first.title);
    let Some(Item::Playlist(playlist)) = page.shelves[0].items.first() else {
        panic!("a playlist");
    };
    let (opened, tracks) = fx.app.playlist(&playlist.id).await.expect("it opens");
    assert_eq!(&opened, playlist);
    assert!(!tracks.is_empty());

    let elsewhere: CategoryId = "nowhere:chill".parse().unwrap();
    assert!(matches!(
        fx.app.category(&elsewhere).await,
        Err(CoreError::UnknownProvider(_))
    ));
}

#[tokio::test]
async fn the_services_lyrics_are_read_through_the_app() {
    let fx = Fixture::new();
    let lyrics = fx.app.lyrics(&fx.tracks[0].id).await.expect("it answers");
    assert_eq!(
        lyrics.map(|lyrics| lyrics.source).as_deref(),
        Some("Source: Fake Music")
    );
    assert_eq!(fx.app.lyrics(&fx.tracks[2].id).await.unwrap(), None);

    let foreign: TrackId = "someone-else:t1".parse().unwrap();
    assert!(matches!(
        fx.app.lyrics(&foreign).await,
        Err(CoreError::UnknownProvider(_))
    ));
}

/// A provider with no moods and genres, which fails the test if it is
/// asked for them all the same.
struct Moodless(ProviderId);

#[async_trait::async_trait]
impl Provider for Moodless {
    fn id(&self) -> &ProviderId {
        &self.0
    }

    fn display_name(&self) -> &str {
        "Moodless"
    }

    fn capabilities(&self) -> azmusic_provider::Capabilities {
        azmusic_provider::Capabilities::none().with(Capability::Explore)
    }

    async fn playback(
        &self,
        track: &TrackId,
        _: &ResolveOptions,
    ) -> azmusic_provider::Result<Playback> {
        Err(ProviderError::NotFound(track.to_string()))
    }

    async fn moods(&self) -> azmusic_provider::Result<Page> {
        panic!("asked for moods it does not advertise");
    }

    async fn category(&self, _: &CategoryId) -> azmusic_provider::Result<Page> {
        panic!("asked for a mood it does not advertise");
    }
}

#[tokio::test]
async fn a_provider_without_moods_is_not_asked_for_them() {
    let id = ProviderId::new("moodless").unwrap();
    let provider = Arc::new(Moodless(id.clone())) as Arc<dyn Provider>;
    let app = App::new([provider], Arc::new(NullEngine::new()));
    assert!(!app.can(&id, Capability::Moods));
    let unsupported = |result: Result<Page, CoreError>| {
        matches!(
            result,
            Err(CoreError::Provider(ProviderError::Unsupported(
                Capability::Moods
            )))
        )
    };
    assert!(unsupported(app.moods(&id).await));
    let category = CategoryId::new(id, "chill").unwrap();
    assert!(unsupported(app.category(&category).await));
}

#[tokio::test]
async fn home_and_explore_are_read_through_the_app() {
    let fx = Fixture::new();
    let fake = ProviderId::new("fake").unwrap();
    let home = fx.app.home(&fake).await.expect("home opens");
    assert_eq!(home.shelves[0].title, "Quick picks");
    let explore = fx.app.explore(&fake).await.expect("explore opens");
    assert_eq!(explore.shelves.len(), 2);
}

impl Fixture {
    /// A fixture with somebody signed in, and the fake service behind
    /// it, to see what the service was told.
    async fn signed_in() -> (Self, FakeProvider) {
        let provider = FakeProvider::new();
        let service = provider.clone();
        let tracks = provider.tracks().to_vec();
        let engine = Arc::new(NullEngine::new());
        let audio = engine.subscribe();
        let app = App::new([Arc::new(provider) as Arc<dyn Provider>], engine.clone());
        app.set_delays(Duration::ZERO, Duration::ZERO);
        let mut settings = Settings::default();
        settings.playback.autoplay = false;
        app.restore(settings);
        let mut fixture = Self {
            app,
            engine,
            tracks,
            audio,
            asked: Arc::default(),
        };
        fixture
            .send(Command::SignIn {
                provider: service.id().clone(),
                credentials: FakeProvider::credentials(),
            })
            .await;
        (fixture, service)
    }
}

/// What the fake service was told was played, by the tracks' names.
fn told(service: &FakeProvider) -> Vec<String> {
    service
        .played()
        .iter()
        .map(|track| track.raw().to_owned())
        .collect()
}

#[tokio::test]
async fn the_service_is_told_once_for_each_track_that_starts() {
    let (mut fx, service) = Fixture::signed_in().await;
    assert!(fx.app.settings().playback.report_plays, "on unless chosen");
    let tracks = fx.tracks[..3].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    fx.settle().await;
    assert_eq!(told(&service), ["t1"]);

    // Pausing and resuming, and seeking, are the same play.
    fx.send(Command::Pause).await;
    fx.send(Command::Play).await;
    fx.send(Command::TogglePlayPause).await;
    fx.send(Command::TogglePlayPause).await;
    fx.send(Command::Seek(Duration::from_secs(30))).await;
    // So is going back to the start of the track.
    fx.send(Command::Previous).await;
    // And so is the engine saying again that it plays, as it does
    // when it has waited for more of the stream.
    fx.app
        .on_audio_event(AudioEvent::State(EngineState::Buffering))
        .await;
    fx.app
        .on_audio_event(AudioEvent::State(EngineState::Playing))
        .await;
    fx.settle().await;
    assert_eq!(told(&service), ["t1"]);

    // The engine goes on to the next track by itself, without a load.
    assert_eq!(fx.engine.queued_url().as_deref(), Some("fake://t2"));
    fx.engine.finish();
    fx.pump().await;
    fx.settle().await;
    assert_eq!(fx.playing().as_deref(), Some("t2"));
    assert_eq!(told(&service), ["t1", "t2"]);

    // A skip loads the one after.
    fx.send(Command::Next).await;
    fx.settle().await;
    assert_eq!(told(&service), ["t1", "t2", "t3"]);

    // Going back to one already played is another play of it.
    fx.send(Command::JumpTo(0)).await;
    fx.settle().await;
    assert_eq!(told(&service), ["t1", "t2", "t3", "t1"]);
}

#[tokio::test]
async fn a_track_on_repeat_is_told_each_time_it_starts_over() {
    let (mut fx, service) = Fixture::signed_in().await;
    let tracks = vec![fx.tracks[0].clone()];
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    fx.send(Command::SetRepeat(RepeatMode::One)).await;
    fx.settle().await;
    assert_eq!(told(&service), ["t1"]);
    // Handed to the engine behind itself, it starts over without a
    // load; the second time the queue is disturbed first, so it is
    // loaded afresh. Either way it is a play.
    fx.engine.finish();
    fx.pump().await;
    fx.settle().await;
    assert_eq!(told(&service), ["t1", "t1"]);
    fx.send(Command::SetRepeat(RepeatMode::One)).await;
    assert_eq!(fx.engine.queued_url(), None);
    fx.engine.finish();
    fx.pump().await;
    fx.settle().await;
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);
    assert_eq!(told(&service), ["t1", "t1", "t1"]);
}

#[tokio::test(start_paused = true)]
async fn a_track_skipped_past_before_it_played_is_never_told() {
    let (mut fx, service) = Fixture::signed_in().await;
    fx.app.set_delays(LOAD_DELAY, AHEAD_DELAY);
    let tracks = fx.tracks[..5].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    fx.settle().await;
    assert_eq!(told(&service), ["t1"]);

    // Three skips, each sooner after the last than the wait before a
    // stream is asked for: t2 and t3 are never loaded.
    let mut skips = Vec::new();
    for _ in 0..3 {
        let app = fx.app.clone();
        skips.push(tokio::spawn(
            async move { app.dispatch(Command::Next).await },
        ));
        tokio::time::sleep(LOAD_DELAY / 5).await;
    }
    for skip in skips {
        skip.await
            .expect("not cancelled")
            .expect("command succeeds");
    }
    fx.pump().await;
    fx.settle().await;
    assert_eq!(fx.playing().as_deref(), Some("t4"));
    assert_eq!(told(&service), ["t1", "t4"]);

    // A track that is loaded but stopped before the engine plays it
    // was not played either.
    fx.app.set_delays(Duration::ZERO, Duration::ZERO);
    fx.app
        .dispatch(Command::Next)
        .await
        .expect("command succeeds");
    fx.app
        .dispatch(Command::Stop)
        .await
        .expect("command succeeds");
    fx.pump().await;
    fx.settle().await;
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Stopped);
    assert_eq!(told(&service), ["t1", "t4"]);
    // However long it is left.
    tokio::time::sleep(Duration::from_secs(600)).await;
    fx.settle().await;
    assert_eq!(told(&service), ["t1", "t4"]);
}

#[tokio::test]
async fn a_track_loaded_paused_is_told_when_it_plays() {
    let (mut fx, service) = Fixture::signed_in().await;
    let tracks = fx.tracks[..2].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    fx.send(Command::Pause).await;
    // Taking the paused track out loads the next, still paused.
    fx.send(Command::RemoveFromQueue(0)).await;
    fx.settle().await;
    assert_eq!(fx.playing().as_deref(), Some("t2"));
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Paused);
    assert_eq!(told(&service), ["t1"]);
    fx.send(Command::Play).await;
    fx.settle().await;
    assert_eq!(told(&service), ["t1", "t2"]);
}

#[tokio::test]
async fn nothing_is_told_with_the_setting_off_or_nobody_signed_in() {
    let (mut fx, service) = Fixture::signed_in().await;
    let fake = service.id().clone();
    let mut events = fx.app.subscribe();
    fx.send(Command::SetReportPlays(false)).await;
    assert_eq!(events.try_recv().ok(), Some(Event::SettingsChanged));
    assert!(!fx.app.settings().playback.report_plays);
    // Saying the same again changes nothing and says nothing.
    fx.send(Command::SetReportPlays(false)).await;
    assert!(events.try_recv().is_err());

    let tracks = fx.tracks[..4].to_vec();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    fx.settle().await;
    fx.send(Command::Next).await;
    fx.settle().await;
    assert!(told(&service).is_empty());

    // Switched on while a track plays, it holds from the next track:
    // this one started while the user wanted nothing told.
    fx.send(Command::SetReportPlays(true)).await;
    fx.send(Command::Pause).await;
    fx.send(Command::Play).await;
    fx.settle().await;
    assert!(told(&service).is_empty());
    fx.send(Command::Next).await;
    fx.settle().await;
    assert_eq!(told(&service), ["t3"]);

    // Signed out, there is nobody whose history it would be.
    fx.send(Command::SignOut(fake)).await;
    fx.send(Command::Next).await;
    fx.settle().await;
    assert_eq!(fx.playing().as_deref(), Some("t4"));
    assert_eq!(told(&service), ["t3"]);
}

/// The fake catalogue behind a service that takes no word of what was
/// played, or fails when given one.
struct Deaf {
    inner: FakeProvider,
    /// Whether it says it takes word of what was played.
    advertises: bool,
    /// How often it was told all the same.
    told: Arc<Mutex<u32>>,
}

#[async_trait::async_trait]
impl Provider for Deaf {
    fn id(&self) -> &ProviderId {
        self.inner.id()
    }

    fn display_name(&self) -> &str {
        "Deaf"
    }

    fn capabilities(&self) -> azmusic_provider::Capabilities {
        self.inner
            .capabilities()
            .iter()
            .filter(|capability| self.advertises || *capability != Capability::PlayReporting)
            .collect()
    }

    async fn auth_state(&self) -> AuthState {
        self.inner.auth_state().await
    }

    async fn playback(
        &self,
        track: &TrackId,
        options: &ResolveOptions,
    ) -> azmusic_provider::Result<Playback> {
        self.inner.playback(track, options).await
    }

    async fn report_played(&self, _: &TrackId) -> azmusic_provider::Result<()> {
        *self.told.lock().expect("not poisoned") += 1;
        Err(ProviderError::Network("no connection".into()))
    }
}

#[tokio::test]
async fn a_service_that_cannot_be_told_changes_nothing_about_playback() {
    for advertises in [true, false] {
        let inner = FakeProvider::new();
        inner
            .sign_in(FakeProvider::credentials())
            .await
            .expect("signs in");
        let tracks = inner.tracks()[..2].to_vec();
        let told = Arc::<Mutex<u32>>::default();
        let provider = Deaf {
            inner,
            advertises,
            told: told.clone(),
        };
        let engine = Arc::new(NullEngine::new());
        let mut audio = engine.subscribe();
        let app = App::new([Arc::new(provider) as Arc<dyn Provider>], engine.clone());
        app.set_delays(Duration::ZERO, Duration::ZERO);
        app.refresh_accounts().await;
        let mut events = app.subscribe();
        app.dispatch(Command::PlayTracks { tracks, start: 0 })
            .await
            .expect("command succeeds");
        while let Ok(event) = audio.try_recv() {
            app.on_audio_event(event).await;
        }
        for _ in 0..8 {
            tokio::task::yield_now().await;
        }
        // Asked only if it says it can be, and its failure is nobody's
        // business but the log's.
        assert_eq!(*told.lock().expect("not poisoned"), u32::from(advertises));
        assert_eq!(app.snapshot().status, PlayerStatus::Playing);
        while let Ok(event) = events.try_recv() {
            assert!(!matches!(event, Event::Error(_)), "{event:?}");
        }
    }
}

#[tokio::test]
async fn a_stream_looked_for_again_is_the_same_play() {
    let (mut fx, service) = Fixture::signed_in().await;
    let tracks = vec![fx.tracks[0].clone()];
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    fx.send(Command::SetRepeat(RepeatMode::One)).await;
    fx.settle().await;
    // The second time round uses the stream found the first time.
    fx.engine.finish();
    fx.pump().await;
    fx.settle().await;
    assert_eq!(told(&service), ["t1", "t1"]);
    // It stops working just after the engine said it was playing, and
    // is looked for afresh: still the second play, not a third.
    let refused = AudioEvent::Failed(AudioError::Stream("refused".into()));
    fx.app.on_audio_event(refused).await;
    fx.pump().await;
    fx.settle().await;
    assert_eq!(fx.app.snapshot().status, PlayerStatus::Playing);
    assert_eq!(told(&service), ["t1", "t1"]);
}

#[tokio::test]
async fn a_dislike_takes_the_place_of_a_like_and_can_be_taken_back() {
    let (mut fx, service) = Fixture::signed_in().await;
    let fake = service.id().clone();
    let tracks = fx.tracks[..2].to_vec();
    let first = tracks[0].id.clone();
    fx.send(Command::PlayTracks { tracks, start: 0 }).await;
    fx.send(Command::Rate {
        track: first.clone(),
        status: LikeStatus::Liked,
    })
    .await;
    let mut events = fx.app.subscribe();

    fx.send(Command::Rate {
        track: first.clone(),
        status: LikeStatus::Disliked,
    })
    .await;
    assert_eq!(
        fx.app.snapshot().track.map(|track| track.like),
        Some(LikeStatus::Disliked)
    );
    let heard: Vec<Event> = std::iter::from_fn(|| events.try_recv().ok()).collect();
    assert!(heard.iter().any(|event| matches!(event, Event::Player(_))));
    assert!(heard.contains(&Event::Rated {
        track: first.clone(),
        status: LikeStatus::Disliked
    }));
    // No longer liked, at the service too.
    let liked = fx.app.library(&fake, LibrarySection::Liked).await.unwrap();
    assert!(liked.is_empty());

    fx.send(Command::Rate {
        track: first.clone(),
        status: LikeStatus::Indifferent,
    })
    .await;
    assert_eq!(fx.app.queue()[0].like, LikeStatus::Indifferent);

    // A dislike the service refuses is told, and nothing changes.
    fx.send(Command::SignOut(fake)).await;
    let mut events = fx.app.subscribe();
    let refused = fx
        .app
        .dispatch(Command::Rate {
            track: first,
            status: LikeStatus::Disliked,
        })
        .await;
    assert!(refused.is_err());
    assert_eq!(
        events.try_recv().ok(),
        Some(Event::Error("sign in to use this".into()))
    );
    assert!(events.try_recv().is_err());
    assert_eq!(fx.app.queue()[0].like, LikeStatus::Indifferent);
}

#[tokio::test]
async fn playlists_are_made_renamed_and_deleted_and_each_is_announced() {
    let (mut fx, service) = Fixture::signed_in().await;
    let fake = service.id().clone();
    let track = fx.tracks[0].id.clone();
    let mut events = fx.app.subscribe();

    fx.send(Command::CreatePlaylist {
        provider: fake.clone(),
        title: "  Evening ".into(),
        description: " Slow ones.  ".into(),
        privacy: PlaylistPrivacy::Private,
        tracks: vec![track],
    })
    .await;
    let Some(Event::PlaylistCreated(made)) = events.try_recv().ok() else {
        panic!("the new playlist is announced");
    };
    assert_eq!(made.title, "Evening");
    assert!(made.editable);
    assert_eq!(made.track_count, Some(1));
    assert_eq!(
        service.playlist_details(&made.id),
        Some(("Slow ones.".to_owned(), PlaylistPrivacy::Private))
    );
    assert_eq!(fx.app.playlist(&made.id).await.unwrap().1.len(), 1);

    fx.send(Command::EditPlaylist {
        playlist: made.id.clone(),
        title: Some(" Late evening ".into()),
        description: None,
    })
    .await;
    assert_eq!(
        events.try_recv().ok(),
        Some(Event::PlaylistEdited {
            playlist: made.id.clone(),
            title: Some("Late evening".into()),
            description: None,
        })
    );
    assert_eq!(
        fx.app.playlist(&made.id).await.unwrap().0.title,
        "Late evening"
    );
    // Only the description: the title stays.
    fx.send(Command::EditPlaylist {
        playlist: made.id.clone(),
        title: None,
        description: Some(String::new()),
    })
    .await;
    assert_eq!(
        events.try_recv().ok(),
        Some(Event::PlaylistEdited {
            playlist: made.id.clone(),
            title: None,
            description: Some(String::new()),
        })
    );
    assert_eq!(
        service.playlist_details(&made.id),
        Some((String::new(), PlaylistPrivacy::Private))
    );
    // Nothing to change asks nothing and says nothing.
    fx.send(Command::EditPlaylist {
        playlist: made.id.clone(),
        title: None,
        description: None,
    })
    .await;
    assert!(events.try_recv().is_err());

    fx.send(Command::DeletePlaylist(made.id.clone())).await;
    assert_eq!(
        events.try_recv().ok(),
        Some(Event::PlaylistDeleted(made.id.clone()))
    );
    assert!(fx.app.playlist(&made.id).await.is_err());

    // What the service refuses is told in the window, and nothing is
    // announced: a title of spaces, and a playlist that is not the
    // user's own.
    let nameless = Command::CreatePlaylist {
        provider: fake.clone(),
        title: "   ".into(),
        description: String::new(),
        privacy: PlaylistPrivacy::Private,
        tracks: Vec::new(),
    };
    let theirs: PlaylistId = "fake:pl1".parse().unwrap();
    let unnamed = Command::EditPlaylist {
        playlist: theirs.clone(),
        title: Some("Mine now".into()),
        description: None,
    };
    for refused in [nameless, unnamed, Command::DeletePlaylist(theirs)] {
        assert!(fx.app.dispatch(refused).await.is_err());
        assert!(matches!(events.try_recv().ok(), Some(Event::Error(_))));
        assert!(events.try_recv().is_err());
    }
    assert!(matches!(
        fx.app
            .dispatch(Command::CreatePlaylist {
                provider: ProviderId::new("nobody").unwrap(),
                title: "Evening".into(),
                description: String::new(),
                privacy: PlaylistPrivacy::Private,
                tracks: Vec::new(),
            })
            .await,
        Err(CoreError::UnknownProvider(_))
    ));
}

/// A second source beside the made-up service: it has a name, needs a
/// program nobody has, wants an application registered, and does nothing
/// else.
struct Second;

#[async_trait::async_trait]
impl Provider for Second {
    fn id(&self) -> &ProviderId {
        static ID: std::sync::OnceLock<ProviderId> = std::sync::OnceLock::new();
        ID.get_or_init(|| ProviderId::new("second").expect("a valid id"))
    }

    fn display_name(&self) -> &str {
        "Second Music"
    }

    fn plays_folders(&self) -> bool {
        true
    }

    fn application(&self) -> Option<azmusic_provider::Application> {
        Some(azmusic_provider::Application {
            built_in: false,
            page: "https://second.invalid/register".into(),
            advice: "Register one there.".into(),
        })
    }

    fn capabilities(&self) -> azmusic_provider::Capabilities {
        azmusic_provider::Capabilities::none()
    }

    async fn requirements(&self) -> Vec<Requirement> {
        vec![Requirement {
            name: "second-program".into(),
            purpose: "plays Second Music".into(),
            state: RequirementState::Missing,
            version: None,
            location: None,
            note: None,
            advice: "Install second-program.".into(),
        }]
    }

    async fn playback(
        &self,
        _track: &TrackId,
        _options: &ResolveOptions,
    ) -> Result<Playback, ProviderError> {
        Err(ProviderError::Unplayable("nothing plays here".into()))
    }
}

fn two_sources() -> App {
    App::new(
        [
            Arc::new(FakeProvider::new()) as Arc<dyn Provider>,
            Arc::new(Second) as Arc<dyn Provider>,
        ],
        Arc::new(NullEngine::new()),
    )
}

fn id(name: &str) -> ProviderId {
    ProviderId::new(name).expect("a valid id")
}

/// What the window would list: each source's id, whether it is on, and
/// whether it is the one shown.
fn listed(app: &App) -> Vec<(String, bool, bool)> {
    app.sources()
        .into_iter()
        .map(|source| (source.id.as_str().to_owned(), source.on, source.current))
        .collect()
}

#[tokio::test]
async fn with_no_source_named_the_first_one_is_on() {
    // The settings name YouTube Music, which is not here: as under
    // `--demo`, the first source handed over stands in.
    let app = two_sources();
    assert_eq!(
        listed(&app),
        [("fake".into(), true, true), ("second".into(), false, false)]
    );
    assert_eq!(app.source(), Some(id("fake")));
    // The made-up service is signed in to in two ways, the other in none.
    let sources = app.sources();
    assert_eq!(sources[0].name, "Fake Music");
    assert_eq!(sources[0].sign_in.len(), 2);
    assert!(sources[1].sign_in.is_empty());
}

#[tokio::test]
async fn a_source_is_switched_on_shown_and_switched_off() {
    let app = two_sources();
    let mut events = app.subscribe();
    let heard = |events: &mut broadcast::Receiver<Event>| {
        let mut heard = Vec::new();
        while let Ok(event) = events.try_recv() {
            heard.push(event);
        }
        heard
    };

    // Switching the second on names both in the settings, in the order
    // they are listed, and looks at what it needs.
    app.dispatch(Command::SetSourceEnabled {
        provider: id("second"),
        on: true,
    })
    .await
    .unwrap();
    assert_eq!(app.settings().sources.enabled, ["fake", "second"]);
    assert_eq!(app.source(), Some(id("fake")));
    let after = heard(&mut events);
    assert!(after.contains(&Event::SettingsChanged));
    assert!(!after.contains(&Event::SourceChanged));
    // The answer comes a moment after the switch, with its own event.
    let told = async { while events.recv().await != Ok(Event::RequirementsChanged) {} };
    tokio::time::timeout(Duration::from_secs(5), told)
        .await
        .expect("looked at");
    let needs = app.requirements().expect("looked at");
    assert!(needs.iter().any(|need| need.name == "second-program"));

    // Showing it.
    app.dispatch(Command::SetCurrentSource(id("second")))
        .await
        .unwrap();
    assert_eq!(app.source(), Some(id("second")));
    assert!(heard(&mut events).contains(&Event::SourceChanged));

    // Switching off the one on show goes back to the other, and what
    // the one switched off needs is asked about no more.
    app.dispatch(Command::SetSourceEnabled {
        provider: id("second"),
        on: false,
    })
    .await
    .unwrap();
    assert_eq!(app.settings().sources.enabled, ["fake"]);
    assert_eq!(app.source(), Some(id("fake")));
    assert!(heard(&mut events).contains(&Event::SourceChanged));
    let needs = app.requirements().expect("looked at");
    assert!(needs.iter().all(|need| need.name != "second-program"));
}

#[tokio::test]
async fn a_source_that_is_off_cannot_be_shown_and_the_last_one_stays_on() {
    let app = two_sources();
    app.dispatch(Command::SetCurrentSource(id("second")))
        .await
        .unwrap();
    assert_eq!(app.source(), Some(id("fake")));

    let mut events = app.subscribe();
    app.dispatch(Command::SetSourceEnabled {
        provider: id("fake"),
        on: false,
    })
    .await
    .unwrap();
    assert_eq!(app.source(), Some(id("fake")));
    assert!(listed(&app)[0].1, "the only source that was on is still on");
    assert!(matches!(events.try_recv(), Ok(Event::Error(_))));

    // A provider nobody registered is refused outright.
    let unknown = app
        .dispatch(Command::SetSourceEnabled {
            provider: id("nobody"),
            on: true,
        })
        .await;
    assert!(matches!(unknown, Err(CoreError::UnknownProvider(_))));
}

#[tokio::test]
async fn the_folders_of_a_source_that_plays_from_folders_are_kept() {
    let app = two_sources();
    let mut events = app.subscribe();
    let name = |provider: &str| Command::SetSourceFolders {
        provider: id(provider),
        folders: vec!["/music".into(), " /music ".into(), "/more".into()],
    };
    app.dispatch(name("second")).await.unwrap();
    assert_eq!(
        app.settings().sources.folders["second"],
        ["/music", "/more"]
    );
    assert_eq!(events.try_recv(), Ok(Event::SettingsChanged));
    let sources = app.sources();
    assert_eq!(
        sources[1].folders,
        Some(vec!["/music".to_owned(), "/more".to_owned()])
    );
    // The made-up service plays from no folders, and is given none.
    assert_eq!(sources[0].folders, None);
    app.dispatch(name("fake")).await.unwrap();
    assert!(!app.settings().sources.folders.contains_key("fake"));
    assert!(events.try_recv().is_err());
}

#[tokio::test]
async fn the_application_of_a_source_that_wants_one_is_kept() {
    let app = two_sources();
    let mut events = app.subscribe();
    let name = |provider: &str, application: &str| Command::SetSourceApplication {
        provider: id(provider),
        id: application.into(),
    };
    let sources = app.sources();
    // The made-up service answers any program.
    assert_eq!(sources[0].application, None);
    let wanted = sources[1].application.as_ref().expect("wants one");
    assert_eq!(wanted.id, "");
    assert_eq!(wanted.about.page, "https://second.invalid/register");

    app.dispatch(name("second", " abc123 ")).await.unwrap();
    assert_eq!(app.settings().sources.applications["second"], "abc123");
    assert_eq!(events.try_recv(), Ok(Event::SettingsChanged));
    let sources = app.sources();
    assert_eq!(sources[1].application.as_ref().unwrap().id, "abc123");

    // What cannot be one is refused in words, and the one there stays.
    app.dispatch(name("second", "two words")).await.unwrap();
    assert!(matches!(events.try_recv(), Ok(Event::Error(_))));
    assert_eq!(app.settings().sources.applications["second"], "abc123");

    // One for a source that wants none is not kept.
    app.dispatch(name("fake", "abc123")).await.unwrap();
    assert!(events.try_recv().is_err());

    // Nothing named takes it away.
    app.dispatch(name("second", "  ")).await.unwrap();
    assert_eq!(events.try_recv(), Ok(Event::SettingsChanged));
    assert!(app.settings().sources.applications.is_empty());
}

#[tokio::test]
async fn a_source_of_another_kind_of_run_stays_named() {
    // The settings of an ordinary run, read by one with other sources.
    let app = two_sources();
    app.restore(Settings {
        sources: crate::settings::Sources {
            enabled: vec!["elsewhere".into(), "fake".into()],
            ..Default::default()
        },
        ..Settings::default()
    });
    app.dispatch(Command::SetSourceEnabled {
        provider: id("second"),
        on: true,
    })
    .await
    .unwrap();
    assert_eq!(
        app.settings().sources.enabled,
        ["elsewhere", "fake", "second"]
    );
}

#[tokio::test]
async fn a_source_that_is_off_is_not_asked_who_is_signed_in() {
    let app = two_sources();
    app.restore(Settings {
        sources: crate::settings::Sources {
            enabled: vec!["second".into()],
            ..Default::default()
        },
        ..Settings::default()
    });
    // The made-up service has accounts and is off: nobody asks it.
    let mut events = app.subscribe();
    app.refresh_accounts().await;
    assert!(events.try_recv().is_err());
    assert_eq!(app.source(), Some(id("second")));
}

#[tokio::test]
async fn what_is_said_about_a_source_is_kept_and_told() {
    let app = two_sources();
    let mut events = app.subscribe();
    let say = |note: &str| Command::SetSourceNote {
        provider: id("second"),
        note: note.into(),
    };
    app.dispatch(say(" 12 songs ")).await.unwrap();
    assert_eq!(events.try_recv(), Ok(Event::SourceNoteChanged));
    assert_eq!(app.sources()[1].note, "12 songs");
    assert_eq!(app.sources()[0].note, "");
    // The same again says nothing.
    app.dispatch(say("12 songs")).await.unwrap();
    assert!(events.try_recv().is_err());
    app.dispatch(say("")).await.unwrap();
    assert_eq!(events.try_recv(), Ok(Event::SourceNoteChanged));
    assert_eq!(app.sources()[1].note, "");

    app.dispatch(Command::NoteSourceRefreshed(id("second")))
        .await
        .unwrap();
    assert_eq!(events.try_recv(), Ok(Event::SourceRefreshed(id("second"))));
}
