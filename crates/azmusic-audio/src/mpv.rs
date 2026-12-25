// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The engine that makes sound: libmpv.
//!
//! mpv does the streaming, decoding and output. This module translates the
//! [`AudioEngine`] commands into mpv commands and properties, and mpv's
//! events into [`AudioEvent`]s. See `docs/src/adr/0004-audio-engine.md` for
//! why mpv.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use azmusic_provider::StreamDescriptor;
use libmpv2::events::{Event, PropertyData};
use libmpv2::{Format, Mpv, mpv_end_file_reason, mpv_error};
use tokio::sync::broadcast;

use crate::{AudioEngine, AudioError, AudioEvent, EngineState};

/// How long the event thread waits for mpv before checking whether it
/// should stop.
const EVENT_WAIT_SECONDS: f64 = 0.25;

/// The switches of the scripts mpv carries itself, all of them for a
/// window azmusic never opens.
const OWN_SCRIPTS: [&str; 8] = [
    "osc",
    "load-stats-overlay",
    "load-console",
    "load-auto-profiles",
    "load-select",
    "load-positioning",
    "load-commands",
    "load-context-menu",
];

/// How to set mpv up.
#[derive(Debug, Clone, Default)]
pub struct MpvOptions {
    /// mpv's `--ao` value. `None` lets mpv pick the system's output;
    /// `Some("null")` plays in real time without making a sound, which is
    /// what tests use.
    pub audio_output: Option<String>,
}

/// A stream in mpv's playlist behind the one that is playing.
#[derive(Debug)]
struct Queued {
    url: String,
    /// The number mpv gave the playlist entry, which no other entry has.
    id: i64,
}

/// An [`AudioEngine`] backed by libmpv.
pub struct MpvEngine {
    mpv: Arc<Mpv>,
    events: broadcast::Sender<AudioEvent>,
    /// Whether a stream has been handed to mpv and not stopped since.
    loaded: Arc<AtomicBool>,
    stopping: Arc<AtomicBool>,
    /// The stream appended to mpv's playlist to follow the loaded one, if
    /// there is one. The event thread takes it when it says mpv moved on.
    queued: Arc<Mutex<Option<Queued>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
    /// The output mpv was told to use, if it was told.
    asked_output: Option<String>,
}

impl std::fmt::Debug for MpvEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MpvEngine")
            .field("loaded", &self.loaded.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

impl MpvEngine {
    /// Starts mpv, audio only, with nothing loaded.
    ///
    /// Create the engine before the interface starts: mpv refuses to
    /// initialise unless the C numeric locale is `C`, and Qt changes it.
    pub fn new(options: &MpvOptions) -> Result<Self, AudioError> {
        let mpv = Mpv::with_initializer(|init| {
            // Audio only: never open a window or decode video.
            init.set_option("vid", "no".to_owned())?;
            init.set_option("vo", "null".to_owned())?;
            init.set_option("audio-display", "no".to_owned())?;
            // Embedded use: no user configuration, scripts, key bindings or
            // terminal output, and stay alive between tracks.
            init.set_option("config", false)?;
            init.set_option("load-scripts", false)?;
            // `load-scripts` is only about the user's script folder. The
            // scripts mpv carries itself (its console, its statistics
            // page, its menus) each have a switch of their own, and each
            // one left on is a Lua interpreter and a thread for a window
            // that is never shown. An mpv from before one of them does
            // not know its switch, which is no fault.
            for script in OWN_SCRIPTS {
                let _ = init.set_option(script, "no".to_owned());
            }
            init.set_option("input-default-bindings", false)?;
            init.set_option("terminal", false)?;
            init.set_option("idle", "yes".to_owned())?;
            // Streams are resolved by the provider, not by mpv's own hook.
            init.set_option("ytdl", false)?;
            init.set_option("audio-client-name", "azmusic".to_owned())?;
            // mpv names its stream to the sound server, where every
            // program can read it, after the file's title, and a file
            // without one after the end of its address: the query too,
            // which for some services holds the sign-in.
            init.set_option("title", "azmusic".to_owned())?;
            init.set_option("force-media-title", "azmusic".to_owned())?;
            init.set_option("volume-max", 100.0)?;
            // A speed other than normal keeps the pitch. That is mpv's
            // default; said here so nothing changes it by accident.
            init.set_option("audio-pitch-correction", true)?;
            // Going from one track to the one queued behind it: open the
            // next one while this one plays, and keep the output open
            // across the change when the two have the same format.
            init.set_option("prefetch-playlist", true)?;
            init.set_option("gapless-audio", "weak".to_owned())?;
            if let Some(output) = &options.audio_output {
                init.set_option("ao", output.clone())?;
            }
            Ok(())
        })
        .map_err(|error| AudioError::Device(describe(&error)))?;

        let observe = |name: &str, format: Format, id: u64| {
            mpv.observe_property(name, format, id)
                .map_err(|error| AudioError::Device(describe(&error)))
        };
        observe("time-pos", Format::Double, 1)?;
        observe("duration", Format::Double, 2)?;
        observe("pause", Format::Flag, 3)?;
        observe("paused-for-cache", Format::Flag, 4)?;
        observe("idle-active", Format::Flag, 5)?;

        let mpv = Arc::new(mpv);
        let (events, _) = broadcast::channel(256);
        let loaded = Arc::new(AtomicBool::new(false));
        let stopping = Arc::new(AtomicBool::new(false));
        let queued = Arc::new(Mutex::new(None));

        let thread = std::thread::Builder::new()
            .name("azmusic-mpv".into())
            .spawn({
                let (mpv, events) = (Arc::clone(&mpv), events.clone());
                let (loaded, stopping) = (Arc::clone(&loaded), Arc::clone(&stopping));
                let queued = Arc::clone(&queued);
                move || event_loop(&mpv, &events, &loaded, &stopping, &queued)
            })
            .map_err(|error| AudioError::Device(error.to_string()))?;

        Ok(Self {
            mpv,
            events,
            loaded,
            stopping,
            queued,
            thread: Mutex::new(Some(thread)),
            asked_output: options.audio_output.clone(),
        })
    }

    fn require_loaded(&self) -> Result<(), AudioError> {
        if self.loaded.load(Ordering::Acquire) {
            Ok(())
        } else {
            Err(AudioError::NothingLoaded)
        }
    }

    fn queued(&self) -> MutexGuard<'_, Option<Queued>> {
        lock(&self.queued)
    }

    /// Makes the next file mpv opens send this stream's headers, and no
    /// other stream's.
    ///
    /// These are mpv's global options, read when a file is opened. mpv
    /// has options for one playlist entry too, but opening an entry ahead
    /// of time does not use them.
    fn set_headers(&self, stream: &StreamDescriptor) -> Result<(), libmpv2::Error> {
        self.mpv
            .command("change-list", &["http-header-fields", "clr", ""])?;
        self.mpv.set_property("user-agent", String::new())?;
        self.mpv.set_property("referrer", String::new())?;
        for (name, value) in &stream.headers {
            // mpv has dedicated options for these two and ignores them in
            // the generic list.
            if name.eq_ignore_ascii_case("user-agent") {
                self.mpv.set_property("user-agent", value.clone())?;
            } else if name.eq_ignore_ascii_case("referer") {
                self.mpv.set_property("referrer", value.clone())?;
            } else {
                // `append` takes one item verbatim, so values containing
                // commas are safe.
                let field = format!("{name}: {value}");
                self.mpv
                    .command("change-list", &["http-header-fields", "append", &field])?;
            }
        }
        Ok(())
    }
}

/// The guarded value is plain data, so a poisoned lock is still usable.
fn lock(queued: &Mutex<Option<Queued>>) -> MutexGuard<'_, Option<Queued>> {
    queued
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Drop for MpvEngine {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Release);
        let thread = self
            .thread
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(thread) = thread {
            // A panic in the event thread has already been reported; there
            // is nothing more to do with it here.
            let _ = thread.join();
        }
    }
}

impl AudioEngine for MpvEngine {
    fn load(&self, stream: &StreamDescriptor, autoplay: bool) -> Result<(), AudioError> {
        let stream_error = |error: libmpv2::Error| AudioError::Stream(describe(&error));

        // Headers apply to the next file opened, so set them first.
        self.set_headers(stream).map_err(stream_error)?;

        // Replacing the file empties mpv's playlist, the queued stream
        // with it.
        *self.queued() = None;
        self.mpv
            .set_property("pause", !autoplay)
            .map_err(stream_error)?;
        self.mpv
            .command("loadfile", &[&stream.url, "replace"])
            .map_err(stream_error)?;
        self.loaded.store(true, Ordering::Release);
        Ok(())
    }

    fn play(&self) -> Result<(), AudioError> {
        self.require_loaded()?;
        self.mpv
            .set_property("pause", false)
            .map_err(|error| AudioError::Stream(describe(&error)))
    }

    fn pause(&self) -> Result<(), AudioError> {
        self.require_loaded()?;
        self.mpv
            .set_property("pause", true)
            .map_err(|error| AudioError::Stream(describe(&error)))
    }

    fn stop(&self) -> Result<(), AudioError> {
        self.loaded.store(false, Ordering::Release);
        // Stopping empties mpv's playlist.
        *self.queued() = None;
        self.mpv
            .command("stop", &[])
            .map_err(|error| AudioError::Stream(describe(&error)))
    }

    fn seek(&self, position: Duration) -> Result<(), AudioError> {
        self.require_loaded()?;
        let seconds = format!("{:.3}", position.as_secs_f64());
        self.mpv
            .command("seek", &[&seconds, "absolute"])
            .map_err(|error| AudioError::Stream(describe(&error)))
    }

    fn set_volume(&self, volume: f32) -> Result<(), AudioError> {
        if volume.is_nan() {
            return Err(AudioError::InvalidValue("volume is not a number".into()));
        }
        let percent = f64::from(volume.clamp(0.0, 1.0)) * 100.0;
        self.mpv
            .set_property("volume", percent)
            .map_err(|error| AudioError::InvalidValue(describe(&error)))
    }

    fn set_speed(&self, speed: f32) -> Result<(), AudioError> {
        if !(0.25..=4.0).contains(&speed) {
            return Err(AudioError::InvalidValue(format!(
                "speed {speed} is outside 0.25 to 4"
            )));
        }
        self.mpv
            .set_property("speed", f64::from(speed))
            .map_err(|error| AudioError::InvalidValue(describe(&error)))
    }

    fn queue_next(&self, stream: Option<&StreamDescriptor>) -> Result<(), AudioError> {
        let stream_error = |error: libmpv2::Error| AudioError::Stream(describe(&error));
        let entry_id = |index: usize| {
            self.mpv
                .get_property::<i64>(&format!("playlist/{index}/id"))
                .ok()
        };
        // Held throughout, so the event thread, which says when mpv moved
        // on, sees the playlist and the note of it change together.
        let mut queued = self.queued();
        let had = queued.take();
        // Takes out everything but the file mpv is on: the stream queued
        // before, and the files already played.
        self.mpv
            .command("playlist-clear", &[])
            .map_err(stream_error)?;
        if let Some(had) = had
            && entry_id(0) == Some(had.id)
        {
            // Too late: the loaded stream ended a moment ago and mpv is
            // on the queued one, which the event thread has yet to say.
            // It still must, so the note stays, and nothing can be put
            // behind a stream the caller does not know is playing.
            *queued = Some(had);
            return Err(AudioError::Stream(
                "the stream before had already ended".into(),
            ));
        }
        let Some(stream) = stream else {
            return Ok(());
        };
        self.require_loaded()?;
        // The loaded stream is open and keeps the headers it was opened
        // with; these are for the one mpv opens next.
        self.set_headers(stream).map_err(stream_error)?;
        self.mpv
            .command("loadfile", &[&stream.url, "append"])
            .map_err(stream_error)?;
        // With nothing current, the loaded stream ended before the new
        // one was behind it, and mpv will not go on to it.
        let playing = self
            .mpv
            .get_property::<i64>("playlist-pos")
            .is_ok_and(|at| at >= 0);
        match entry_id(1) {
            Some(id) if playing => {
                *queued = Some(Queued {
                    url: stream.url.clone(),
                    id,
                });
                Ok(())
            }
            _ => {
                let _ = self.mpv.command("playlist-clear", &[]);
                Err(AudioError::NothingLoaded)
            }
        }
    }

    fn describe(&self) -> String {
        let version = self
            .mpv
            .get_property::<String>("mpv-version")
            .unwrap_or_else(|_| "mpv".into());
        // mpv opens an output when it has something to play, and only
        // then knows which one it got.
        let output = match self.mpv.get_property::<String>("current-ao") {
            Ok(output) if !output.is_empty() => output,
            _ => match &self.asked_output {
                Some(asked) => format!("{asked}, as asked for; not open at the moment"),
                None => "chosen by mpv when a song plays".into(),
            },
        };
        format!("{version}, output: {output}")
    }

    fn subscribe(&self) -> broadcast::Receiver<AudioEvent> {
        self.events.subscribe()
    }
}

/// What the event thread knows about mpv, from which the engine state is
/// worked out.
#[derive(Debug, Default)]
struct Tracker {
    /// mpv has nothing loaded.
    idle: bool,
    /// The loaded file has started producing audio. Until then the state
    /// is `Buffering`, whatever order mpv's other notifications arrive in.
    started: bool,
    paused: bool,
    /// Playback is waiting for the network.
    starved: bool,
    reported: Option<EngineState>,
    /// The last position sent, in half seconds, to keep position events to
    /// about two a second.
    position_bucket: Option<u64>,
    /// mpv went from one stream straight on to the next, whose length has
    /// yet to be said. mpv only reports a length that differs from the
    /// last, and two tracks can be as long as each other.
    length_owed: bool,
}

impl Tracker {
    fn state(&self) -> EngineState {
        if self.idle {
            EngineState::Idle
        } else if !self.started || self.starved {
            EngineState::Buffering
        } else if self.paused {
            EngineState::Paused
        } else {
            EngineState::Playing
        }
    }

    /// Sends the state if it differs from the last one sent.
    fn report(&mut self, events: &broadcast::Sender<AudioEvent>) {
        let state = self.state();
        if self.reported != Some(state) {
            self.reported = Some(state);
            emit(events, AudioEvent::State(state));
        }
    }
}

/// Having no listener is normal, for example in tests.
fn emit(events: &broadcast::Sender<AudioEvent>, event: AudioEvent) {
    let _ = events.send(event);
}

/// Turns mpv's events into engine events until told to stop.
fn event_loop(
    mpv: &Mpv,
    events: &broadcast::Sender<AudioEvent>,
    loaded: &AtomicBool,
    stopping: &AtomicBool,
    queued: &Mutex<Option<Queued>>,
) {
    let mut tracker = Tracker {
        idle: true,
        reported: Some(EngineState::Idle),
        ..Tracker::default()
    };

    while !stopping.load(Ordering::Acquire) {
        let Some(event) = mpv.wait_event(EVENT_WAIT_SECONDS) else {
            continue;
        };
        match event {
            Ok(Event::StartFile) => {
                tracker.idle = false;
                tracker.started = false;
                tracker.position_bucket = None;
            }
            // Sent when audio starts after loading, and again after a seek.
            Ok(Event::PlaybackRestart) => {
                tracker.started = true;
                if std::mem::take(&mut tracker.length_owed)
                    && let Ok(seconds) = mpv.get_property::<f64>("duration")
                    && seconds > 0.0
                {
                    emit(
                        events,
                        AudioEvent::Duration(Duration::from_secs_f64(seconds)),
                    );
                }
            }
            Ok(Event::EndFile(reason)) => {
                tracker.started = false;
                // Stopping, or replacing one stream with another, is not
                // the stream finishing.
                let next = if reason == mpv_end_file_reason::Eof {
                    lock(queued).take()
                } else {
                    None
                };
                if let Some(next) = next {
                    // mpv is already on its way into the stream queued
                    // behind this one: something is loaded throughout.
                    emit(events, AudioEvent::Advanced(next.url));
                    tracker.length_owed = true;
                } else {
                    // Nothing is loaded from here until the next
                    // `StartFile`. mpv only says it is idle a moment later,
                    // and reporting "buffering" in between would look like
                    // a track loading.
                    tracker.idle = true;
                    if reason == mpv_end_file_reason::Eof {
                        loaded.store(false, Ordering::Release);
                        emit(events, AudioEvent::Finished);
                    }
                }
            }
            Ok(Event::PropertyChange { name, change, .. }) => match (name, change) {
                ("time-pos", PropertyData::Double(seconds)) if seconds >= 0.0 => {
                    // Truncation is the point: this is a half-second bucket.
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    let bucket = (seconds * 2.0) as u64;
                    if tracker.position_bucket != Some(bucket) {
                        tracker.position_bucket = Some(bucket);
                        emit(
                            events,
                            AudioEvent::Position(Duration::from_secs_f64(seconds)),
                        );
                    }
                }
                ("duration", PropertyData::Double(seconds)) if seconds > 0.0 => {
                    emit(
                        events,
                        AudioEvent::Duration(Duration::from_secs_f64(seconds)),
                    );
                }
                ("pause", PropertyData::Flag(paused)) => tracker.paused = paused,
                ("paused-for-cache", PropertyData::Flag(starved)) => tracker.starved = starved,
                ("idle-active", PropertyData::Flag(idle)) => tracker.idle = idle,
                _ => {}
            },
            Ok(Event::Shutdown) => break,
            Ok(_) => {}
            // The only errors that arrive as events here are a stream that
            // failed to open or broke while playing.
            Err(error) => {
                tracker.started = false;
                loaded.store(false, Ordering::Release);
                // After a file that failed mpv goes on to the next in its
                // playlist. A stream that broke must stop playback, not
                // skip to the one queued behind it.
                if lock(queued).take().is_some() {
                    let _ = mpv.command("stop", &[]);
                }
                emit(events, AudioEvent::Failed(failure(&error)));
            }
        }
        tracker.report(events);
    }
}

/// An mpv error as text a person can act on.
fn describe(error: &libmpv2::Error) -> String {
    match error {
        libmpv2::Error::Raw(code) => match *code {
            mpv_error::LoadingFailed => "the stream could not be opened".into(),
            mpv_error::NothingToPlay => "the stream has no audio".into(),
            mpv_error::UnknownFormat => "the stream is in a format mpv does not know".into(),
            mpv_error::AoInitFailed => "the audio output could not be opened".into(),
            other => format!("mpv error {other}"),
        },
        libmpv2::Error::VersionMismatch { linked, loaded } => {
            format!("built for mpv client API {linked}, but found {loaded}")
        }
        other => format!("mpv error: {other:?}"),
    }
}

/// The [`AudioError`] for a stream that failed.
fn failure(error: &libmpv2::Error) -> AudioError {
    match error {
        libmpv2::Error::Raw(code) if *code == mpv_error::AoInitFailed => {
            AudioError::Device(describe(error))
        }
        _ => AudioError::Stream(describe(error)),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::time::Instant;

    use super::*;

    /// A second of quiet 440 Hz tone as a WAV file, deleted on drop.
    struct Tone(PathBuf);

    impl Tone {
        fn new(name: &str) -> Self {
            const RATE: u32 = 8000;
            let samples: Vec<u8> = (0..RATE)
                .flat_map(|n| {
                    let phase = f64::from(n) * 440.0 * std::f64::consts::TAU / f64::from(RATE);
                    #[allow(clippy::cast_possible_truncation)]
                    let sample = (phase.sin() * 3000.0) as i16;
                    sample.to_le_bytes()
                })
                .collect();
            let data_len = u32::try_from(samples.len()).unwrap();

            let path = std::env::temp_dir()
                .join(format!("azmusic-test-{}-{name}.wav", std::process::id()));
            let mut file = std::fs::File::create(&path).unwrap();
            file.write_all(b"RIFF").unwrap();
            file.write_all(&(36 + data_len).to_le_bytes()).unwrap();
            file.write_all(b"WAVEfmt ").unwrap();
            file.write_all(&16u32.to_le_bytes()).unwrap(); // fmt chunk size
            file.write_all(&1u16.to_le_bytes()).unwrap(); // PCM
            file.write_all(&1u16.to_le_bytes()).unwrap(); // mono
            file.write_all(&RATE.to_le_bytes()).unwrap();
            file.write_all(&(RATE * 2).to_le_bytes()).unwrap(); // bytes per second
            file.write_all(&2u16.to_le_bytes()).unwrap(); // bytes per frame
            file.write_all(&16u16.to_le_bytes()).unwrap(); // bits per sample
            file.write_all(b"data").unwrap();
            file.write_all(&data_len.to_le_bytes()).unwrap();
            file.write_all(&samples).unwrap();
            Self(path)
        }

        fn stream(&self) -> StreamDescriptor {
            StreamDescriptor::from_url(self.0.to_string_lossy())
        }
    }

    impl Drop for Tone {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn silent_engine() -> MpvEngine {
        MpvEngine::new(&MpvOptions {
            audio_output: Some("null".into()),
        })
        .expect("mpv should start with a null audio output")
    }

    #[test]
    fn says_what_it_is_and_where_the_sound_goes() {
        let described = silent_engine().describe();
        // `mpv 0.40.0, output: null, ...`: nothing is playing, so the
        // output is the one asked for.
        assert!(described.starts_with("mpv "), "{described}");
        assert!(described.contains("output: null"), "{described}");
    }

    /// Collects events until `done` says so, failing after five seconds.
    fn collect_until(
        events: &mut broadcast::Receiver<AudioEvent>,
        done: impl Fn(&AudioEvent) -> bool,
    ) -> Vec<AudioEvent> {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut seen = Vec::new();
        loop {
            match events.try_recv() {
                Ok(event) => {
                    let finished = done(&event);
                    seen.push(event);
                    if finished {
                        return seen;
                    }
                }
                Err(broadcast::error::TryRecvError::Empty) => {
                    assert!(Instant::now() < deadline, "timed out waiting; saw {seen:?}");
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("event channel failed: {error}; saw {seen:?}"),
            }
        }
    }

    #[test]
    fn plays_a_file_to_the_end() {
        let tone = Tone::new("plays");
        let engine = silent_engine();
        let mut events = engine.subscribe();

        engine.load(&tone.stream(), true).unwrap();
        let seen = collect_until(&mut events, |e| *e == AudioEvent::State(EngineState::Idle));

        let position = |wanted: &AudioEvent| seen.iter().position(|e| e == wanted);
        let buffering = position(&AudioEvent::State(EngineState::Buffering)).expect("buffering");
        let playing = position(&AudioEvent::State(EngineState::Playing)).expect("playing");
        let finished = position(&AudioEvent::Finished).expect("finished");
        assert!(buffering < playing && playing < finished, "order: {seen:?}");

        let duration = seen
            .iter()
            .find_map(|e| match e {
                AudioEvent::Duration(d) => Some(*d),
                _ => None,
            })
            .expect("a duration");
        assert!(
            (duration.as_secs_f64() - 1.0).abs() < 0.05,
            "duration {duration:?}"
        );
        assert!(
            seen.iter().any(|e| matches!(e, AudioEvent::Position(_))),
            "no position in {seen:?}"
        );
    }

    #[test]
    fn loads_paused_then_seeks_and_plays() {
        let tone = Tone::new("paused");
        let engine = silent_engine();
        let mut events = engine.subscribe();

        engine.load(&tone.stream(), false).unwrap();
        collect_until(&mut events, |e| {
            *e == AudioEvent::State(EngineState::Paused)
        });

        engine.seek(Duration::from_millis(600)).unwrap();
        collect_until(
            &mut events,
            |e| matches!(e, AudioEvent::Position(p) if p.as_secs_f64() >= 0.5),
        );

        engine.play().unwrap();
        let seen = collect_until(&mut events, |e| *e == AudioEvent::Finished);
        assert!(seen.contains(&AudioEvent::State(EngineState::Playing)));
    }

    #[test]
    fn reports_a_stream_that_cannot_be_opened() {
        let engine = silent_engine();
        let mut events = engine.subscribe();
        let missing = Path::new("/nonexistent/azmusic-test.wav");

        engine
            .load(&StreamDescriptor::from_url(missing.to_string_lossy()), true)
            .unwrap();
        let seen = collect_until(&mut events, |e| matches!(e, AudioEvent::Failed(_)));
        assert!(matches!(
            seen.last(),
            Some(AudioEvent::Failed(AudioError::Stream(_)))
        ));
    }

    /// Serves `body` over HTTP on a local port and records the request
    /// headers it receives, lower-cased.
    fn serve(body: Vec<u8>) -> (String, std::sync::mpsc::Receiver<String>) {
        use std::io::{BufRead, BufReader};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/tone.wav", listener.local_addr().unwrap());
        let (requests, received) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for connection in listener.incoming() {
                let Ok(mut connection) = connection else {
                    break;
                };
                let mut head = String::new();
                let mut reader = BufReader::new(connection.try_clone().unwrap());
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    head.push_str(&line.to_lowercase());
                }
                // The test may have finished and dropped the receiver.
                if requests.send(head).is_err() {
                    break;
                }
                let _ = write!(
                    connection,
                    "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = connection.write_all(&body);
            }
        });
        (url, received)
    }

    #[test]
    fn sends_the_stream_headers_over_http() {
        let tone = Tone::new("http");
        let (url, requests) = serve(std::fs::read(&tone.0).unwrap());
        let engine = silent_engine();
        let mut events = engine.subscribe();

        let mut stream = StreamDescriptor::from_url(url);
        for (name, value) in [
            // The comma is the case that a naive list would split.
            ("User-Agent", "TestAgent/1.0 (KHTML, like Gecko)"),
            ("Referer", "https://example.test/watch"),
            ("X-Test-Token", "a,b"),
        ] {
            stream.headers.insert(name.into(), value.into());
        }
        engine.load(&stream, true).unwrap();
        collect_until(&mut events, |e| *e == AudioEvent::Finished);

        let head = requests
            .recv_timeout(Duration::from_secs(5))
            .expect("the server saw a request");
        assert!(
            head.contains("user-agent: testagent/1.0 (khtml, like gecko)"),
            "{head}"
        );
        assert!(
            head.contains("referer: https://example.test/watch"),
            "{head}"
        );
        assert!(head.contains("x-test-token: a,b"), "{head}");

        // Headers must not leak into the next stream.
        engine
            .load(&StreamDescriptor::from_url(stream.url.clone()), true)
            .unwrap();
        collect_until(&mut events, |e| *e == AudioEvent::Finished);
        let head = requests
            .recv_timeout(Duration::from_secs(5))
            .expect("the server saw a second request");
        assert!(!head.contains("x-test-token"), "{head}");
        assert!(!head.contains("testagent"), "{head}");
        assert!(!head.contains("example.test"), "{head}");
    }

    #[test]
    fn what_mpv_calls_a_stream_never_holds_its_address() {
        // An address can carry a sign-in, and mpv hands this title to the
        // sound server, where every program can read it.
        let tone = Tone::new("title");
        let (url, _requests) = serve(std::fs::read(&tone.0).unwrap());
        let engine = silent_engine();
        let mut events = engine.subscribe();
        engine
            .load(
                &StreamDescriptor::from_url(format!("{url}/stream.view?t=hunter2")),
                true,
            )
            .unwrap();
        collect_until(&mut events, |e| {
            *e == AudioEvent::State(EngineState::Playing)
        });
        for name in ["media-title", "title"] {
            let shown = engine.mpv.get_property::<String>(name).unwrap();
            assert_eq!(shown, "azmusic", "{name}");
        }
    }

    #[test]
    fn rejects_commands_that_need_a_stream() {
        let engine = silent_engine();
        assert_eq!(engine.play(), Err(AudioError::NothingLoaded));
        assert_eq!(engine.pause(), Err(AudioError::NothingLoaded));
        assert_eq!(
            engine.seek(Duration::from_secs(1)),
            Err(AudioError::NothingLoaded)
        );
    }

    #[test]
    fn validates_volume_and_speed() {
        let engine = silent_engine();
        engine.set_volume(0.5).unwrap();
        engine.set_volume(7.0).unwrap(); // clamped
        assert!(matches!(
            engine.set_volume(f32::NAN),
            Err(AudioError::InvalidValue(_))
        ));
        engine.set_speed(1.5).unwrap();
        assert!(matches!(
            engine.set_speed(5.0),
            Err(AudioError::InvalidValue(_))
        ));
        assert!(matches!(
            engine.set_speed(0.0),
            Err(AudioError::InvalidValue(_))
        ));
    }

    #[test]
    fn stop_unloads() {
        let tone = Tone::new("stop");
        let engine = silent_engine();
        let mut events = engine.subscribe();

        engine.load(&tone.stream(), false).unwrap();
        collect_until(&mut events, |e| {
            *e == AudioEvent::State(EngineState::Paused)
        });
        engine.stop().unwrap();
        let seen = collect_until(&mut events, |e| *e == AudioEvent::State(EngineState::Idle));
        assert!(!seen.contains(&AudioEvent::Finished), "stop is not finish");
        assert_eq!(engine.play(), Err(AudioError::NothingLoaded));
    }

    #[test]
    fn stopping_goes_straight_to_idle() {
        let tone = Tone::new("stopped");
        let engine = silent_engine();
        let mut events = engine.subscribe();

        engine.load(&tone.stream(), true).unwrap();
        collect_until(&mut events, |e| {
            *e == AudioEvent::State(EngineState::Playing)
        });

        engine.stop().unwrap();
        let seen = collect_until(&mut events, |e| *e == AudioEvent::State(EngineState::Idle));
        // Between the end of a stream and mpv saying it is idle nothing is
        // loading, so nothing may claim to be.
        assert!(
            !seen.contains(&AudioEvent::State(EngineState::Buffering)),
            "{seen:?}"
        );
        assert!(!seen.contains(&AudioEvent::Finished), "{seen:?}");

        // And the engine still plays afterwards.
        engine.load(&tone.stream(), true).unwrap();
        collect_until(&mut events, |e| *e == AudioEvent::Finished);
    }

    #[test]
    fn goes_straight_on_to_the_queued_stream() {
        let (first, second) = (Tone::new("first"), Tone::new("second"));
        let engine = silent_engine();
        let mut events = engine.subscribe();

        engine.load(&first.stream(), true).unwrap();
        collect_until(&mut events, |e| {
            *e == AudioEvent::State(EngineState::Playing)
        });
        engine.queue_next(Some(&second.stream())).unwrap();

        let seen = collect_until(&mut events, |e| *e == AudioEvent::Finished);
        let moved = seen
            .iter()
            .position(|e| *e == AudioEvent::Advanced(second.stream().url))
            .unwrap_or_else(|| panic!("no hand-over in {seen:?}"));
        // The first stream's end is the hand-over, and nothing else: the
        // engine is never idle on the way, and only the second finishes.
        assert_eq!(
            seen.iter().filter(|e| **e == AudioEvent::Finished).count(),
            1,
            "{seen:?}"
        );
        assert!(
            !seen.contains(&AudioEvent::State(EngineState::Idle)),
            "{seen:?}"
        );
        // The second stream reports where it is from its own start.
        assert!(
            seen[moved..]
                .iter()
                .any(|e| matches!(e, AudioEvent::Position(p) if p.as_secs_f64() < 0.5)),
            "{seen:?}"
        );
        assert!(
            seen[moved..].contains(&AudioEvent::State(EngineState::Playing)),
            "{seen:?}"
        );
        // Its length is said again, though it is the same as the first's.
        assert!(
            seen[moved..].iter().any(
                |e| matches!(e, AudioEvent::Duration(d) if (d.as_secs_f64() - 1.0).abs() < 0.05)
            ),
            "{seen:?}"
        );
        collect_until(&mut events, |e| *e == AudioEvent::State(EngineState::Idle));
        assert_eq!(engine.play(), Err(AudioError::NothingLoaded));
    }

    #[test]
    fn a_queued_stream_can_be_replaced_or_taken_back() {
        let (first, second, third) = (Tone::new("one"), Tone::new("two"), Tone::new("three"));
        let engine = silent_engine();
        let mut events = engine.subscribe();
        let advanced = |e: &AudioEvent| matches!(e, AudioEvent::Advanced(_));

        engine.load(&first.stream(), true).unwrap();
        engine.queue_next(Some(&second.stream())).unwrap();
        engine.queue_next(Some(&third.stream())).unwrap();
        let seen = collect_until(&mut events, |e| *e == AudioEvent::Finished);
        let moves: Vec<&AudioEvent> = seen.iter().filter(|e| advanced(e)).collect();
        assert_eq!(moves, [&AudioEvent::Advanced(third.stream().url)]);

        engine.load(&first.stream(), true).unwrap();
        engine.queue_next(Some(&second.stream())).unwrap();
        engine.queue_next(None).unwrap();
        let seen = collect_until(&mut events, |e| *e == AudioEvent::Finished);
        assert!(!seen.iter().any(advanced), "{seen:?}");

        // Loading drops what was queued behind the stream before.
        engine.load(&first.stream(), true).unwrap();
        engine.queue_next(Some(&second.stream())).unwrap();
        engine.load(&third.stream(), true).unwrap();
        let seen = collect_until(&mut events, |e| *e == AudioEvent::Finished);
        assert!(!seen.iter().any(advanced), "{seen:?}");
    }

    #[test]
    fn a_queued_stream_that_cannot_be_opened_fails_after_the_hand_over() {
        let first = Tone::new("before-missing");
        let engine = silent_engine();
        let mut events = engine.subscribe();
        let missing = StreamDescriptor::from_url("/nonexistent/azmusic-test.wav");

        engine.load(&first.stream(), true).unwrap();
        engine.queue_next(Some(&missing)).unwrap();
        let seen = collect_until(&mut events, |e| matches!(e, AudioEvent::Failed(_)));
        assert!(
            seen.contains(&AudioEvent::Advanced(missing.url.clone())),
            "{seen:?}"
        );
        assert!(!seen.contains(&AudioEvent::Finished), "{seen:?}");
        collect_until(&mut events, |e| *e == AudioEvent::State(EngineState::Idle));
    }

    #[test]
    fn a_queued_stream_is_asked_for_with_its_own_headers() {
        let tone = Tone::new("queued-http");
        let (url, requests) = serve(std::fs::read(&tone.0).unwrap());
        let engine = silent_engine();
        let mut events = engine.subscribe();

        let mut first = StreamDescriptor::from_url(url.clone());
        first.headers.insert("X-First".into(), "one".into());
        let mut second = StreamDescriptor::from_url(format!("{url}?second"));
        second.headers.insert("X-Second".into(), "two".into());

        engine.load(&first, true).unwrap();
        // The first stream is open once it plays; only then are the
        // options the next file is opened with changed.
        collect_until(&mut events, |e| {
            *e == AudioEvent::State(EngineState::Playing)
        });
        engine.queue_next(Some(&second)).unwrap();
        let seen = collect_until(&mut events, |e| *e == AudioEvent::Finished);
        assert!(
            seen.contains(&AudioEvent::Advanced(second.url.clone())),
            "{seen:?}"
        );

        let wait = Duration::from_secs(5);
        let head = requests.recv_timeout(wait).expect("a first request");
        assert!(head.contains("x-first: one"), "{head}");
        assert!(!head.contains("x-second"), "{head}");
        let head = requests.recv_timeout(wait).expect("a second request");
        assert!(head.contains("?second"), "{head}");
        assert!(head.contains("x-second: two"), "{head}");
        assert!(!head.contains("x-first"), "{head}");
    }

    #[test]
    fn nothing_is_queued_behind_nothing() {
        let tone = Tone::new("behind-nothing");
        let engine = silent_engine();
        assert_eq!(
            engine.queue_next(Some(&tone.stream())),
            Err(AudioError::NothingLoaded)
        );
        engine.queue_next(None).unwrap();
    }
}
