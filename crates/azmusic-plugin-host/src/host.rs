// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The plugin host: which plugins there are, which of them run, and what
//! each running one is told.
//!
//! One task owns all of it. It listens to the core like any other client,
//! starts and stops plugins to match the settings, hands the player's
//! events to the plugins allowed to see them, and tells the core how each
//! plugin is doing.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use azmusic_core::{App, Command, Event, PlayerSnapshot, PlayerStatus, PluginInfo};
use tokio::runtime::Handle;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{broadcast, mpsc, oneshot};

use crate::discover::{Found, PluginDirs, scan};
use crate::runtime::{Busy, Call, Inbox, Launch, Report, spawn};
use crate::storage::Shared;

/// How many calls may wait for a plugin that is busy. Player states and
/// positions take one place each however many there were; the rest are
/// the user's own actions.
const WAITING_CALLS: usize = 64;
/// How often, at most, a plugin hears the position while it moves
/// steadily. The core says it twice a second, and a plugin that shows
/// lines of lyrics in time needs every one of those.
const POSITION_EVERY: Duration = Duration::from_millis(400);
/// How long a plugin may stay in one call. A request it makes can take ten
/// seconds and it may make a few; nothing honest takes a minute. The
/// ration of work ends a plugin that loops, and this one a plugin that
/// waits.
const CALL_LIMIT: Duration = Duration::from_secs(60);
/// How often the plugins are looked at for one that is over that limit.
const WATCH_EVERY: Duration = Duration::from_secs(5);
/// A position this far from where steady playing would have put it is a
/// seek, which plugins hear about at once.
const SEEK_JUMP: Duration = Duration::from_secs(3);
/// How long quitting waits for plugins to finish their `stop`.
const STOP_WAIT: Duration = Duration::from_secs(2);

/// Runs plugins.
///
/// A plugin is a folder holding a `plugin.toml` and a WebAssembly
/// component. The host finds them, tells the core about each one
/// ([`Command::SetPlugins`]), and runs those the user switched on and whose
/// permissions the user agreed to, each in a sandbox on a thread of its
/// own. It follows [`Event::SettingsChanged`] from then on.
///
/// Dropping the host stops every plugin without waiting for any;
/// [`PluginHost::shutdown`] gives them a moment to finish.
#[derive(Debug)]
pub struct PluginHost {
    control: mpsc::UnboundedSender<Control>,
}

#[derive(Debug)]
enum Control {
    Rescan,
    Shutdown(oneshot::Sender<()>),
}

impl PluginHost {
    /// Finds the plugins, tells the core about them and runs the enabled
    /// ones. Call from inside the Tokio runtime; it returns at once and
    /// the work goes on in the background.
    pub fn start(app: azmusic_core::App, dirs: PluginDirs) -> Self {
        Self::start_with(app, dirs, CALL_LIMIT)
    }

    /// As [`PluginHost::start`], with another limit on how long a plugin
    /// may stay in one call.
    pub(crate) fn start_with(
        app: azmusic_core::App,
        dirs: PluginDirs,
        call_limit: Duration,
    ) -> Self {
        let (control, controls) = mpsc::unbounded_channel();
        let (reports_in, reports) = mpsc::unbounded_channel();
        // Listening starts here, before anything can change.
        let events = app.subscribe();
        let manager = Manager {
            app,
            dirs,
            call_limit,
            handle: Handle::current(),
            found: Vec::new(),
            running: BTreeMap::new(),
            stopping: BTreeSet::new(),
            storages: BTreeMap::new(),
            failed: BTreeMap::new(),
            published: None,
            reports_in,
            next_instance: 0,
            last_player: None,
            last_position: None,
        };
        tokio::spawn(manager.run(events, controls, reports));
        Self { control }
    }

    /// Looks through the directories again (a plugin was installed or
    /// removed). A plugin that had stopped with an error is tried again.
    pub fn rescan(&self) {
        let _ = self.control.send(Control::Rescan);
    }

    /// Calls `stop` on every running plugin and waits a short, bounded
    /// time for them.
    pub async fn shutdown(self) {
        let (done, finished) = oneshot::channel();
        if self.control.send(Control::Shutdown(done)).is_ok() {
            // The manager has its own limit; this one is for a manager
            // that is itself held up.
            let _ = tokio::time::timeout(STOP_WAIT * 2, finished).await;
        }
    }
}

/// A plugin that has a thread.
struct Running {
    /// What it was started as. A change on disk starts it afresh.
    found: Found,
    instance: u64,
    calls: SyncSender<Call>,
    inbox: Arc<Inbox>,
    busy: Arc<Busy>,
    alive: Arc<AtomicBool>,
    /// Whether it got as far as being started. Until then it is told
    /// nothing.
    loaded: bool,
    /// When it was last told the position.
    position_told: Option<Instant>,
}

/// The parts of the player's state a plugin is told about when they change.
/// The position has its own call.
#[derive(Debug, PartialEq)]
struct PlayerKey {
    status: PlayerStatus,
    track: Option<azmusic_model::Track>,
    duration: Option<Duration>,
    volume: f32,
    speed: f32,
}

impl PlayerKey {
    fn of(snapshot: &PlayerSnapshot) -> Self {
        Self {
            status: snapshot.status,
            track: snapshot.track.clone(),
            duration: snapshot.duration,
            volume: snapshot.volume,
            speed: snapshot.speed,
        }
    }
}

struct Manager {
    app: App,
    dirs: PluginDirs,
    /// How long a plugin may stay in one call.
    call_limit: Duration,
    handle: Handle,
    /// Every plugin folder, in the order the core is told of them.
    found: Vec<Found>,
    running: BTreeMap<String, Running>,
    /// Runs that were told to stop and have not reported back.
    stopping: BTreeSet<u64>,
    /// Each plugin's storage, for as long as a run of it has it.
    storages: BTreeMap<String, Weak<Shared>>,
    /// Plugins that stopped by themselves, and why. One is tried again
    /// when the user switches it off and on, or after a rescan.
    failed: BTreeMap<String, String>,
    /// What the core was last told.
    published: Option<Vec<PluginInfo>>,
    reports_in: mpsc::UnboundedSender<Report>,
    next_instance: u64,
    last_player: Option<PlayerKey>,
    last_position: Option<Duration>,
}

impl Manager {
    async fn run(
        mut self,
        mut events: broadcast::Receiver<Event>,
        mut controls: mpsc::UnboundedReceiver<Control>,
        mut reports: mpsc::UnboundedReceiver<Report>,
    ) {
        self.rescan().await;
        let mut watch = tokio::time::interval(WATCH_EVERY.min(self.call_limit));
        watch.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = watch.tick() => self.set_aside_the_stuck().await,
                event = events.recv() => match event {
                    Ok(event) => self.on_event(event).await,
                    // Whatever was missed, the settings are the part that
                    // must not stay missed.
                    Err(RecvError::Lagged(missed)) => {
                        tracing::debug!(missed, "the plugin host fell behind the core's events");
                        self.reconcile().await;
                    }
                    Err(RecvError::Closed) => break,
                },
                control = controls.recv() => match control {
                    Some(Control::Rescan) => self.rescan().await,
                    Some(Control::Shutdown(done)) => {
                        self.stop_all();
                        self.wait_for_stops(&mut reports).await;
                        let _ = done.send(());
                        return;
                    }
                    // The host was dropped.
                    None => break,
                },
                Some(report) = reports.recv() => self.on_report(report).await,
            }
        }
        self.stop_all();
    }

    async fn rescan(&mut self) {
        let dirs = self.dirs.clone();
        // Reading folders is not for the runtime's own threads.
        match tokio::task::spawn_blocking(move || scan(&dirs)).await {
            Ok(found) => self.found = found,
            Err(error) => tracing::error!(%error, "looking for plugins failed"),
        }
        self.failed.clear();
        self.reconcile().await;
    }

    /// Starts and stops plugins to match the settings and what is on disk,
    /// then tells the core if anything is different.
    async fn reconcile(&mut self) {
        let settings = self.app.settings().plugins;
        let found = self.found.clone();

        let gone: Vec<String> = self
            .running
            .keys()
            .filter(|id| !found.iter().any(|plugin| plugin.id == **id))
            .cloned()
            .collect();
        for id in gone {
            self.stop(&id);
        }
        self.failed
            .retain(|id, _| found.iter().any(|plugin| plugin.id == *id));

        for plugin in &found {
            let enabled = settings.enabled.contains(&plugin.id);
            if !enabled {
                // Switching it off and on again is how to try once more.
                self.failed.remove(&plugin.id);
            }
            let wanted = enabled
                && plugin.component.is_ok()
                && !needs_approval(plugin, settings.granted.get(&plugin.id))
                && !self.failed.contains_key(&plugin.id);
            let changed = self
                .running
                .get(&plugin.id)
                .is_some_and(|running| running.found != *plugin);
            if changed || !wanted {
                self.stop(&plugin.id);
            }
            if wanted && !self.running.contains_key(&plugin.id) {
                self.launch(plugin);
            }
        }
        self.publish().await;
    }

    fn launch(&mut self, plugin: &Found) {
        let Ok(component) = plugin.component.clone() else {
            return;
        };
        self.next_instance += 1;
        let instance = self.next_instance;
        let (calls, waiting) = sync_channel(WAITING_CALLS);
        let inbox = Arc::new(Inbox::default());
        let busy = Arc::new(Busy::default());
        let alive = Arc::new(AtomicBool::new(true));
        let storage = self
            .storages
            .get(&plugin.id)
            .and_then(Weak::upgrade)
            .unwrap_or_default();
        self.storages
            .insert(plugin.id.clone(), Arc::downgrade(&storage));
        let launch = Launch {
            id: plugin.id.clone(),
            instance,
            component,
            permissions: plugin.permissions.clone(),
            state: self.dirs.state.join(&plugin.id),
            storage,
            app: self.app.clone(),
            handle: self.handle.clone(),
            alive: alive.clone(),
            inbox: inbox.clone(),
            busy: busy.clone(),
            calls: waiting,
            reports: self.reports_in.clone(),
        };
        match spawn(launch) {
            Ok(()) => {
                self.running.insert(
                    plugin.id.clone(),
                    Running {
                        found: plugin.clone(),
                        instance,
                        calls,
                        inbox,
                        busy,
                        alive,
                        loaded: false,
                        position_told: None,
                    },
                );
            }
            Err(error) => {
                tracing::error!(plugin = %plugin.id, %error, "no thread for a plugin");
                self.failed.insert(
                    plugin.id.clone(),
                    "It could not be started: the system gave it no thread.".to_owned(),
                );
            }
        }
    }

    /// Tells a plugin to stop, if it runs. Its thread ends by itself; from
    /// here on the plugin can change nothing but what it stores in its
    /// `stop`, and is told and fetched nothing.
    fn stop(&mut self, id: &str) {
        let Some(running) = self.running.remove(id) else {
            return;
        };
        running.alive.store(false, Ordering::Relaxed);
        self.stopping.insert(running.instance);
        // With no room left the thread still ends, without its `stop`
        // being called, when it finds the channel closed.
        let _ = running.calls.try_send(Call::Stop);
    }

    /// Switches off the plugins that have been in one call for longer than
    /// a plugin may be. Such a plugin's thread cannot be ended from here:
    /// it is left where it waits, able to change nothing, until it returns
    /// or azmusic quits.
    async fn set_aside_the_stuck(&mut self) {
        let now = Instant::now();
        let stuck: Vec<String> = self
            .running
            .iter()
            .filter(|(_, running)| {
                running
                    .busy
                    .since(now)
                    .is_some_and(|spent| spent >= self.call_limit)
            })
            .map(|(id, _)| id.clone())
            .collect();
        if stuck.is_empty() {
            return;
        }
        for id in stuck {
            tracing::warn!(plugin = %id, "a plugin has stopped answering; switching it off");
            self.stop(&id);
            self.failed.insert(
                id,
                "It stopped answering, so it was switched off.".to_owned(),
            );
        }
        self.publish().await;
    }

    fn stop_all(&mut self) {
        let ids: Vec<String> = self.running.keys().cloned().collect();
        for id in ids {
            self.stop(&id);
        }
    }

    /// Waits until every plugin told to stop has, or the time is up. A
    /// plugin that is still going then is left behind; its thread ends
    /// with the process.
    async fn wait_for_stops(&mut self, reports: &mut mpsc::UnboundedReceiver<Report>) {
        let deadline = tokio::time::Instant::now() + STOP_WAIT;
        while !self.stopping.is_empty() {
            match tokio::time::timeout_at(deadline, reports.recv()).await {
                Ok(Some(Report::Exited { instance, .. })) => {
                    self.stopping.remove(&instance);
                }
                // Dropping `go` tells a plugin that was still loading not
                // to start.
                Ok(Some(Report::Loaded { .. })) => {}
                Ok(None) => break,
                Err(_) => {
                    tracing::warn!(
                        left = self.stopping.len(),
                        "not every plugin stopped in time"
                    );
                    break;
                }
            }
        }
    }

    async fn on_report(&mut self, report: Report) {
        match report {
            Report::Loaded { id, instance, go } => {
                let Some(running) = self
                    .running
                    .get_mut(&id)
                    .filter(|running| running.instance == instance)
                else {
                    // Stopped while it was loading; dropping `go` says so.
                    return;
                };
                running.loaded = true;
                // The core keeps widgets only for a plugin it knows to be
                // running, so it hears first and the plugin starts second.
                self.publish().await;
                let _ = go.send(());
            }
            Report::Exited {
                id,
                instance,
                error,
            } => {
                self.stopping.remove(&instance);
                let current = self
                    .running
                    .get(&id)
                    .is_some_and(|running| running.instance == instance);
                if current {
                    self.running.remove(&id);
                    self.failed.insert(
                        id,
                        error.unwrap_or_else(|| "It stopped unexpectedly.".to_owned()),
                    );
                    self.publish().await;
                }
            }
        }
    }

    async fn on_event(&mut self, event: Event) {
        match event {
            Event::SettingsChanged => self.reconcile().await,
            Event::Player(snapshot) => {
                let key = PlayerKey::of(&snapshot);
                if self.last_player.as_ref() == Some(&key) {
                    return;
                }
                self.last_player = Some(key);
                for running in self.running.values().filter(|r| hears_player(r)) {
                    if running.inbox.put_player((*snapshot).clone())
                        && running.calls.try_send(Call::Player).is_err()
                    {
                        running.inbox.clear_player();
                    }
                }
            }
            Event::Position(position) => {
                let seek = self
                    .last_position
                    .is_none_or(|last| position < last || position > last + SEEK_JUMP);
                self.last_position = Some(position);
                let now = Instant::now();
                let position_ms = u64::try_from(position.as_millis()).unwrap_or(u64::MAX);
                for running in self.running.values_mut().filter(|r| hears_player(r)) {
                    let due = running
                        .position_told
                        .is_none_or(|told| now.duration_since(told) >= POSITION_EVERY);
                    if !(seek || due) {
                        continue;
                    }
                    running.position_told = Some(now);
                    // A plugin still busy with the last one finds this one
                    // in its place.
                    if running.inbox.put_position(position_ms)
                        && running.calls.try_send(Call::Position).is_err()
                    {
                        running.inbox.clear_position();
                    }
                }
            }
            Event::PluginAction {
                plugin,
                widget,
                value,
            } => {
                let Some(running) = self.running.get(&plugin).filter(|r| r.loaded) else {
                    return;
                };
                if running
                    .calls
                    .try_send(Call::Action { widget, value })
                    .is_err()
                {
                    tracing::warn!(%plugin, "a plugin is too busy to hear what the user did");
                }
            }
            _ => {}
        }
    }

    /// Tells the core which plugins there are and how each is doing, if
    /// that differs from what it was last told.
    async fn publish(&mut self) {
        let settings = self.app.settings().plugins;
        let plugins: Vec<PluginInfo> = self
            .found
            .iter()
            .map(|plugin| {
                let enabled = settings.enabled.contains(&plugin.id);
                PluginInfo {
                    id: plugin.id.clone(),
                    name: plugin.name.clone(),
                    version: plugin.version.clone(),
                    description: plugin.description.clone(),
                    permissions: plugin.permission_keys(),
                    first_party: plugin.first_party,
                    provides: plugin.provides.clone(),
                    enabled,
                    running: self.running.get(&plugin.id).is_some_and(|r| r.loaded),
                    needs_approval: enabled
                        && plugin.component.is_ok()
                        && needs_approval(plugin, settings.granted.get(&plugin.id)),
                    error: plugin
                        .component
                        .as_ref()
                        .err()
                        .or_else(|| self.failed.get(&plugin.id))
                        .cloned(),
                }
            })
            .collect();
        if self.published.as_ref() == Some(&plugins) {
            return;
        }
        self.published = Some(plugins.clone());
        if let Err(error) = self.app.dispatch(Command::SetPlugins(plugins)).await {
            tracing::warn!(%error, "the core did not take the list of plugins");
        }
    }
}

/// Whether a plugin is told what the player does.
fn hears_player(running: &Running) -> bool {
    running.loaded && running.found.permissions.player
}

/// Whether a plugin asks for something the user has not agreed to. The
/// user agrees by switching it on, to what it asked for at that moment.
fn needs_approval(plugin: &Found, granted: Option<&Vec<String>>) -> bool {
    plugin
        .permission_keys()
        .iter()
        .any(|key| !granted.is_some_and(|granted| granted.contains(key)))
}
