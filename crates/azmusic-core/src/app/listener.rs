// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Listening to the core without losing what is said only once.
//!
//! Events go through a channel that holds so many of them, and a listener
//! that falls further behind misses the oldest. Most events only say that
//! something is to be read from the [`App`] again, and missing one is made
//! good by reading everything again. The others are said once and are
//! nowhere to be read: that the user wants azmusic closed, a failure, a
//! rating. The last few of those are kept, and a [`Listener`] that fell
//! behind is given the ones it missed.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

use tokio::sync::broadcast::{self, error::RecvError, error::TryRecvError};

use super::{App, Event};

/// How many of the events that are said only once are kept.
const KEPT: usize = 64;

/// Whether missing an event loses something: it asks for something, or
/// tells of a change, that the [`App`] cannot be asked about afterwards.
///
/// Every event is named here, so that a new one has to be thought about.
/// One that is said often, or once for every item of a list, must not be
/// among the ones that are kept: it would push the others out.
fn said_once(event: &Event) -> bool {
    match event {
        Event::Error(_)
        | Event::ShowWindowRequested(_)
        | Event::OpenPageRequested(_)
        | Event::ToggleWindowRequested
        | Event::ShowSettingsRequested
        | Event::QuitRequested
        | Event::RestartRequested
        | Event::SourceChanged
        | Event::SourceRefreshed(_)
        | Event::AccountChanged(_)
        | Event::Rated { .. }
        | Event::PlaylistChanged(_)
        | Event::PlaylistCreated(_)
        | Event::PlaylistEdited { .. }
        | Event::PlaylistDeleted(_)
        | Event::PluginAction { .. }
        | Event::UpdateCheckRequested
        | Event::UpdateInstallRequested
        | Event::SubscriptionChanged { .. }
        | Event::SubscriptionsImported { .. } => true,
        Event::Player(_)
        | Event::Position(_)
        | Event::QueueChanged
        | Event::SettingsChanged
        | Event::SourceNoteChanged
        | Event::TrayChanged(_)
        | Event::PluginsChanged
        | Event::PluginWidgetsChanged(_)
        | Event::UpdateChanged
        | Event::RequirementsChanged
        | Event::DiscordChanged
        | Event::SaveChanged { .. }
        | Event::SavesChanged
        | Event::SaveNoticeChanged => false,
    }
}

/// What was sent so far, as far as it is kept.
#[derive(Debug, Default)]
struct Sent {
    /// How many events were sent, which is the number of the next one.
    count: u64,
    /// The last few of the events that are said only once, each with its
    /// number, oldest first.
    kept: VecDeque<(u64, Event)>,
}

fn lock(sent: &Mutex<Sent>) -> MutexGuard<'_, Sent> {
    sent.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The sending side of the core's events.
#[derive(Debug, Clone)]
pub(super) struct Events {
    channel: broadcast::Sender<Event>,
    sent: Arc<Mutex<Sent>>,
}

impl Events {
    /// Events for listeners that may be `capacity` of them behind.
    pub(super) fn new(capacity: usize) -> Self {
        Self {
            channel: broadcast::channel(capacity).0,
            sent: Arc::default(),
        }
    }

    /// Sends an event to whoever listens. That nobody does is fine.
    pub(super) fn send(&self, event: Event) {
        // Held while the event is sent, so that its number is its place
        // in the channel.
        let mut sent = lock(&self.sent);
        if said_once(&event) {
            let number = sent.count;
            sent.kept.push_back((number, event.clone()));
            if sent.kept.len() > KEPT {
                sent.kept.pop_front();
            }
        }
        sent.count += 1;
        let _ = self.channel.send(event);
    }

    pub(super) fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.channel.subscribe()
    }

    pub(super) fn listen(&self) -> Listener {
        let sent = lock(&self.sent);
        Listener {
            receiver: self.channel.subscribe(),
            next: sent.count,
            owed: VecDeque::new(),
            sent: self.sent.clone(),
        }
    }
}

/// What a [`Listener`] hears.
#[derive(Debug, Clone, PartialEq)]
pub enum Heard {
    /// An event.
    Event(Event),
    /// The listener fell behind, and events that only say what is to be
    /// read from the [`App`] again were missed: read everything it shows
    /// again. The events it missed that are said only once follow, in
    /// the order they were sent.
    Missed,
}

/// Hears the core's events, and when it has fallen behind is still given
/// the ones that are said only once: see [`App::listen`].
#[derive(Debug)]
pub struct Listener {
    receiver: broadcast::Receiver<Event>,
    /// The number of the next event to come out of the channel.
    next: u64,
    /// Events that were missed and are still to be given.
    owed: VecDeque<Event>,
    sent: Arc<Mutex<Sent>>,
}

impl Listener {
    /// Waits for what is to be heard next. `None` once the core has gone.
    pub async fn recv(&mut self) -> Option<Heard> {
        if let Some(event) = self.owed.pop_front() {
            return Some(Heard::Event(event));
        }
        match self.receiver.recv().await {
            Ok(event) => Some(self.heard(event)),
            Err(RecvError::Lagged(missed)) => Some(self.fell_behind(missed)),
            Err(RecvError::Closed) => None,
        }
    }

    /// What is to be heard next, if it is there already.
    pub fn try_recv(&mut self) -> Option<Heard> {
        if let Some(event) = self.owed.pop_front() {
            return Some(Heard::Event(event));
        }
        match self.receiver.try_recv() {
            Ok(event) => Some(self.heard(event)),
            Err(TryRecvError::Lagged(missed)) => Some(self.fell_behind(missed)),
            Err(TryRecvError::Empty | TryRecvError::Closed) => None,
        }
    }

    fn heard(&mut self, event: Event) -> Heard {
        self.next += 1;
        Heard::Event(event)
    }

    /// The next `missed` events are no longer in the channel.
    fn fell_behind(&mut self, missed: u64) -> Heard {
        let gone = self.next..self.next + missed;
        self.next = gone.end;
        self.owed = lock(&self.sent)
            .kept
            .iter()
            .filter(|(number, _)| gone.contains(number))
            .map(|(_, event)| event.clone())
            .collect();
        tracing::debug!(
            missed,
            made_good = self.owed.len(),
            "a listener fell behind the core's events"
        );
        Heard::Missed
    }
}

impl App {
    /// Listens to the core as [`App::subscribe`] does, for a client that
    /// must not lose what is said only once: a request to close, a
    /// failure, a rating. One that falls behind hears [`Heard::Missed`]
    /// and then those of the events it missed.
    pub fn listen(&self) -> Listener {
        self.events.listen()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(listener: &mut Listener) -> Vec<Heard> {
        std::iter::from_fn(|| listener.try_recv()).collect()
    }

    fn error(words: &str) -> Event {
        Event::Error(words.into())
    }

    #[test]
    fn a_listener_that_keeps_up_hears_everything_once() {
        let events = Events::new(4);
        // Nobody listens yet, and what is sent now is not for later.
        events.send(error("early"));
        let mut listener = events.listen();
        assert_eq!(listener.try_recv(), None);
        events.send(Event::QueueChanged);
        events.send(error("late"));
        assert_eq!(
            all(&mut listener),
            [
                Heard::Event(Event::QueueChanged),
                Heard::Event(error("late"))
            ]
        );
    }

    #[test]
    fn one_that_fell_behind_is_given_what_is_said_once_and_nothing_twice() {
        let events = Events::new(4);
        events.send(error("before it listened"));
        let mut listener = events.listen();
        events.send(error("heard"));
        assert_eq!(all(&mut listener).len(), 1);

        events.send(Event::QuitRequested);
        for _ in 0..10 {
            events.send(Event::QueueChanged);
        }
        events.send(error("missed"));
        for _ in 0..3 {
            events.send(Event::SavesChanged);
        }
        events.send(error("still in the channel"));
        assert_eq!(
            all(&mut listener),
            [
                Heard::Missed,
                Heard::Event(Event::QuitRequested),
                Heard::Event(error("missed")),
                Heard::Event(Event::SavesChanged),
                Heard::Event(Event::SavesChanged),
                Heard::Event(Event::SavesChanged),
                Heard::Event(error("still in the channel")),
            ]
        );

        // And again, from where it now is.
        events.send(error("missed too"));
        for _ in 0..4 {
            events.send(Event::QueueChanged);
        }
        let heard = all(&mut listener);
        assert_eq!(heard[0], Heard::Missed);
        assert_eq!(heard[1], Heard::Event(error("missed too")));
        assert_eq!(heard.len(), 6);
    }

    #[tokio::test]
    async fn it_ends_with_the_core() {
        let events = Events::new(4);
        let mut listener = events.listen();
        events.send(Event::QuitRequested);
        drop(events);
        assert_eq!(
            listener.recv().await,
            Some(Heard::Event(Event::QuitRequested))
        );
        assert_eq!(listener.recv().await, None);
    }
}
