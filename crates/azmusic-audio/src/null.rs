// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! An engine that plays nothing.

use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use azmusic_provider::StreamDescriptor;
use tokio::sync::broadcast;

use crate::{AudioEngine, AudioError, AudioEvent, EngineState};

#[derive(Debug, Default)]
struct Inner {
    state: EngineState,
    loaded: Option<StreamDescriptor>,
    position: Duration,
    volume: f32,
    speed: f32,
}

/// A silent engine that tracks state the way a real one would.
///
/// Time does not advance by itself. Tests move it with [`NullEngine::finish`]
/// or by seeking.
#[derive(Debug)]
pub struct NullEngine {
    inner: Mutex<Inner>,
    events: broadcast::Sender<AudioEvent>,
}

impl NullEngine {
    /// A new idle engine at full volume and normal speed.
    pub fn new() -> Self {
        let (events, _) = broadcast::channel(64);
        Self {
            inner: Mutex::new(Inner {
                volume: 1.0,
                speed: 1.0,
                ..Inner::default()
            }),
            events,
        }
    }

    /// The current state.
    pub fn state(&self) -> EngineState {
        self.lock().state
    }

    /// The URL of the loaded stream, if any.
    pub fn loaded_url(&self) -> Option<String> {
        self.lock().loaded.as_ref().map(|s| s.url.clone())
    }

    /// The current volume.
    pub fn volume(&self) -> f32 {
        self.lock().volume
    }

    /// The current speed.
    pub fn speed(&self) -> f32 {
        self.lock().speed
    }

    /// Pretends the loaded stream played to its end.
    pub fn finish(&self) {
        {
            let mut inner = self.lock();
            inner.state = EngineState::Idle;
            inner.loaded = None;
        }
        self.emit(AudioEvent::Finished);
        self.emit(AudioEvent::State(EngineState::Idle));
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        // The guarded data is plain values, so a poisoned lock is still usable.
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn emit(&self, event: AudioEvent) {
        // No subscribers is fine.
        let _ = self.events.send(event);
    }

    fn set_state(&self, state: EngineState) -> Result<(), AudioError> {
        {
            let mut inner = self.lock();
            if inner.loaded.is_none() {
                return Err(AudioError::NothingLoaded);
            }
            inner.state = state;
        }
        self.emit(AudioEvent::State(state));
        Ok(())
    }
}

impl Default for NullEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioEngine for NullEngine {
    fn load(&self, stream: &StreamDescriptor, autoplay: bool) -> Result<(), AudioError> {
        let state = if autoplay {
            EngineState::Playing
        } else {
            EngineState::Paused
        };
        {
            let mut inner = self.lock();
            inner.loaded = Some(stream.clone());
            inner.position = Duration::ZERO;
            inner.state = state;
        }
        if let Some(duration) = stream.duration {
            self.emit(AudioEvent::Duration(duration));
        }
        self.emit(AudioEvent::Position(Duration::ZERO));
        self.emit(AudioEvent::State(state));
        Ok(())
    }

    fn play(&self) -> Result<(), AudioError> {
        self.set_state(EngineState::Playing)
    }

    fn pause(&self) -> Result<(), AudioError> {
        self.set_state(EngineState::Paused)
    }

    fn stop(&self) -> Result<(), AudioError> {
        {
            let mut inner = self.lock();
            inner.loaded = None;
            inner.position = Duration::ZERO;
            inner.state = EngineState::Idle;
        }
        self.emit(AudioEvent::State(EngineState::Idle));
        Ok(())
    }

    fn seek(&self, position: Duration) -> Result<(), AudioError> {
        {
            let mut inner = self.lock();
            if inner.loaded.is_none() {
                return Err(AudioError::NothingLoaded);
            }
            inner.position = position;
        }
        self.emit(AudioEvent::Position(position));
        Ok(())
    }

    fn set_volume(&self, volume: f32) -> Result<(), AudioError> {
        if volume.is_nan() {
            return Err(AudioError::InvalidValue("volume is not a number".into()));
        }
        self.lock().volume = volume.clamp(0.0, 1.0);
        Ok(())
    }

    fn set_speed(&self, speed: f32) -> Result<(), AudioError> {
        if !(0.25..=4.0).contains(&speed) {
            return Err(AudioError::InvalidValue(format!(
                "speed {speed} is outside 0.25-4.0"
            )));
        }
        self.lock().speed = speed;
        Ok(())
    }

    fn subscribe(&self) -> broadcast::Receiver<AudioEvent> {
        self.events.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_then_transport() {
        let engine = NullEngine::new();
        let mut events = engine.subscribe();
        assert_eq!(engine.play(), Err(AudioError::NothingLoaded));

        engine
            .load(&StreamDescriptor::from_url("fake://t1"), true)
            .expect("load");
        assert_eq!(engine.state(), EngineState::Playing);
        engine.pause().expect("pause");
        assert_eq!(engine.state(), EngineState::Paused);
        engine.finish();
        assert_eq!(engine.state(), EngineState::Idle);

        let mut seen = Vec::new();
        while let Ok(event) = events.try_recv() {
            seen.push(event);
        }
        assert!(seen.contains(&AudioEvent::Finished));
        assert!(seen.contains(&AudioEvent::State(EngineState::Paused)));
    }

    #[test]
    fn clamps_volume_and_rejects_bad_speed() {
        let engine = NullEngine::new();
        engine.set_volume(3.0).expect("clamped");
        assert_eq!(engine.volume(), 1.0);
        assert!(engine.set_speed(0.0).is_err());
        engine.set_speed(1.5).expect("valid speed");
        assert_eq!(engine.speed(), 1.5);
    }
}
