// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Running one plugin: the WebAssembly engine, the functions a plugin may
//! call, and the thread its code runs on.
//!
//! Each running plugin has an OS thread of its own. Its code is entered
//! only from there, one call at a time, with a ration of fuel for each
//! call, so a plugin that never returns is stopped instead of hanging
//! anything. Whatever goes wrong in a plugin ends that plugin and nothing
//! else.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use azmusic_core::{
    App, Capability, Command, PlayerSnapshot, PlayerStatus, PluginSlot, PluginWidget,
};
use azmusic_model::{Lyrics, LyricsBody, TrackId};
use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot};
use wasmtime::component::{Component, HasSelf, Linker, ResourceTable};
use wasmtime::{
    Config, Engine, OptLevel, ResourceLimiter, Store, StoreLimits, StoreLimitsBuilder, Trap,
};
use wasmtime_wasi::{WasiCtx, WasiCtxBuilder, WasiCtxView, WasiView};

use crate::http;
use crate::manifest::Permissions;
use crate::storage::{Shared, Storage};

/// The Rust side of the plugin API, generated from the same WIT file
/// plugins are built against.
#[allow(missing_debug_implementations, unreachable_pub)]
mod bindings {
    wasmtime::component::bindgen!({
        path: "../azmusic-plugin-api/wit",
        world: "background",
    });
}

use bindings::azmusic::plugin::lyrics as wit_lyrics;
use bindings::azmusic::plugin::{http as wit_http, log as wit_log, player, storage, types, ui};

/// What one call into a plugin may burn before it is stopped. A unit is
/// roughly one WebAssembly instruction: enough to read a few megabytes of
/// JSON, and used up by an endless loop in about a second.
const FUEL_PER_CALL: u64 = 1_000_000_000;
/// The most memory a plugin may have, over all the memories of its
/// component. What the host keeps for it, such as a reply it is about to
/// be handed, has limits of its own and is not counted.
const MAX_MEMORY_BYTES: usize = 64 * 1024 * 1024;
/// The most entries its tables may have together, for the same reason.
const MAX_TABLE_ELEMENTS: usize = 100_000;
/// The largest component file that is looked at.
const MAX_COMPONENT_BYTES: u64 = 32 * 1024 * 1024;
/// How long a loaded plugin waits to be told it may start.
const GO_TIMEOUT: Duration = Duration::from_secs(10);

/// What a plugin may put on show, so that it cannot flood the interface.
const MAX_WIDGETS: usize = 64;
const MAX_LINES: usize = 2000;
const MAX_TEXT_CHARS: usize = 2000;
const MAX_LABEL_CHARS: usize = 200;
const MAX_ID_CHARS: usize = 128;
/// The longest message a plugin may write to the log at once.
const MAX_LOG_CHARS: usize = 4000;

/// How long the music service is waited for when a plugin asks for its
/// lyrics. The plugin answers nothing else meanwhile.
const LYRICS_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a failure to get a track's lyrics stands before the service
/// is asked again, whatever the plugin does: a plugin may call twice a
/// second, and every asking is a request to the service.
const LYRICS_RETRY: Duration = Duration::from_secs(30);
/// How many tracks' lyrics a plugin's host keeps, so that asking again
/// about a track asks the service nothing.
const LYRICS_KEPT: usize = 8;

/// Something for the plugin to do. The player's state and the position are
/// not carried here but waiting in the [`Inbox`], so that only the newest
/// of each is ever handed over.
#[derive(Debug)]
pub(crate) enum Call {
    /// `on-player-changed`, with the state waiting in the inbox.
    Player,
    /// `on-position`, with the position waiting in the inbox.
    Position,
    /// `on-ui-action`.
    Action {
        widget: String,
        value: Option<String>,
    },
    /// `stop`, after which the thread ends.
    Stop,
}

/// The newest player state and position a plugin has not been told yet.
/// A plugin that is slow to return finds one of each when it does, not
/// everything it missed.
#[derive(Debug, Default)]
pub(crate) struct Inbox {
    player: Mutex<Option<PlayerSnapshot>>,
    position: Mutex<Option<u64>>,
}

impl Inbox {
    /// Leaves a player state for the plugin. Says whether none was waiting,
    /// which is when a [`Call::Player`] has to be sent for it.
    pub(crate) fn put_player(&self, snapshot: PlayerSnapshot) -> bool {
        lock(&self.player).replace(snapshot).is_none()
    }

    /// Leaves a position for the plugin; as [`Inbox::put_player`].
    pub(crate) fn put_position(&self, position_ms: u64) -> bool {
        lock(&self.position).replace(position_ms).is_none()
    }

    /// Takes back what was left when the call for it could not be sent.
    pub(crate) fn clear_player(&self) {
        lock(&self.player).take();
    }

    /// As [`Inbox::clear_player`].
    pub(crate) fn clear_position(&self) {
        lock(&self.position).take();
    }
}

/// When the call a plugin is in began, for the host to see one that never
/// comes back. The ration of work does not catch a plugin that waits:
/// sleeping costs it nothing.
#[derive(Debug, Default)]
pub(crate) struct Busy(Mutex<Option<Instant>>);

impl Busy {
    fn begin(&self) {
        *lock(&self.0) = Some(Instant::now());
    }

    fn end(&self) {
        *lock(&self.0) = None;
    }

    /// How long the plugin has been in its present call, if it is in one.
    pub(crate) fn since(&self, now: Instant) -> Option<Duration> {
        lock(&self.0).map(|began| now.saturating_duration_since(began))
    }
}

/// What a plugin's thread tells the host.
#[derive(Debug)]
pub(crate) enum Report {
    /// The plugin is loaded and about to be started. It waits for `go`, so
    /// that the core has been told it is running before it shows anything.
    Loaded {
        id: String,
        instance: u64,
        go: oneshot::Sender<()>,
    },
    /// The thread is ending. `error` says why, in words for the user, when
    /// that was not because it was asked to.
    Exited {
        id: String,
        instance: u64,
        error: Option<String>,
    },
}

/// Everything a plugin's thread is given.
#[derive(Debug)]
pub(crate) struct Launch {
    pub(crate) id: String,
    /// Tells this run of the plugin from an earlier one in reports.
    pub(crate) instance: u64,
    pub(crate) component: PathBuf,
    pub(crate) permissions: Permissions,
    /// The folder that holds this plugin's storage.
    pub(crate) state: PathBuf,
    /// That storage, opened by the first run that gets to it.
    pub(crate) storage: Arc<Shared>,
    pub(crate) app: App,
    pub(crate) handle: Handle,
    /// Cleared when the plugin is told to stop; from then on it can change
    /// nothing in the application, and reads and fetches nothing.
    pub(crate) alive: Arc<AtomicBool>,
    pub(crate) inbox: Arc<Inbox>,
    pub(crate) busy: Arc<Busy>,
    pub(crate) calls: Receiver<Call>,
    pub(crate) reports: mpsc::UnboundedSender<Report>,
}

/// Starts the thread a plugin runs on.
pub(crate) fn spawn(launch: Launch) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name(format!("plugin {}", launch.id))
        .spawn(move || {
            let (id, instance, reports) =
                (launch.id.clone(), launch.instance, launch.reports.clone());
            let error = run(launch).err();
            if let Some(error) = &error {
                tracing::warn!(plugin = %id, %error, "a plugin stopped");
            }
            let _ = reports.send(Report::Exited {
                id,
                instance,
                error,
            });
        })
        .map(drop)
}

/// Loads the plugin and serves its calls until it is stopped. An error is
/// why it ended early, in words for the user.
fn run(launch: Launch) -> Result<(), String> {
    let Launch {
        id,
        instance,
        component,
        permissions,
        state,
        storage,
        app,
        handle,
        alive,
        inbox,
        busy,
        calls,
        reports,
    } = launch;

    storage.get_or_init(|| Mutex::new(Storage::open(&state)));

    // WASI's synchronous functions and the host functions below wait on
    // the application's runtime rather than one of their own.
    let _runtime = handle.enter();

    let engine = engine()?;
    let component = compiled(engine, &component)?;
    let mut linker: Linker<PluginState> = Linker::new(engine);
    wasmtime_wasi::p2::add_to_linker_sync(&mut linker).map_err(|e| internal(&e))?;
    bindings::Background::add_to_linker::<_, HasSelf<_>>(&mut linker, |state| state)
        .map_err(|e| internal(&e))?;

    let host = HostCtx {
        allowed_hosts: permissions.network.clone(),
        permissions,
        storage,
        app,
        handle: handle.clone(),
        alive,
        stopping: false,
        warned: Warned::default(),
        lyrics: VecDeque::new(),
        id: id.clone(),
    };
    let mut store = Store::new(engine, PluginState::new(host));
    store.limiter(|state| &mut state.limits);

    refuel(&mut store)?;
    let plugin = bindings::Background::instantiate(&mut store, &component, &linker)
        .map_err(|error| failure("could not be loaded", &error))?;
    let events = plugin.azmusic_plugin_events();

    // Wait until the core knows the plugin is running: what it shows from
    // `start` on is kept only for a running plugin.
    let (go, gone) = oneshot::channel();
    let loaded = Report::Loaded {
        id: id.clone(),
        instance,
        go,
    };
    if reports.send(loaded).is_err() {
        return Ok(());
    }
    match handle.block_on(tokio::time::timeout(GO_TIMEOUT, gone)) {
        Ok(Ok(())) => {}
        // The host changed its mind while the plugin was loading.
        Ok(Err(_)) => return Ok(()),
        Err(_) => return Err("It was not started in time.".to_owned()),
    }

    refuel(&mut store)?;
    busy.begin();
    let started = events.call_start(&mut store);
    busy.end();
    started.map_err(|error| failure("stopped while starting", &error))?;
    tracing::info!(plugin = %id, "plugin started");

    // Ends when the plugin is told to stop or the host goes away.
    while let Ok(call) = calls.recv() {
        refuel(&mut store)?;
        let stopping = matches!(call, Call::Stop);
        // A plugin that has been told to stop hears nothing more but that.
        if !stopping && !store.data().host.alive.load(Ordering::Relaxed) {
            continue;
        }
        store.data_mut().host.stopping = stopping;
        busy.begin();
        let result = match call {
            Call::Player => match lock(&inbox.player).take() {
                Some(snapshot) => {
                    events.call_on_player_changed(&mut store, &player_state(&snapshot))
                }
                None => Ok(()),
            },
            Call::Position => match lock(&inbox.position).take() {
                Some(position) => events.call_on_position(&mut store, position),
                None => Ok(()),
            },
            Call::Action { widget, value } => {
                events.call_on_ui_action(&mut store, &widget, value.as_deref())
            }
            Call::Stop => events.call_stop(&mut store),
        };
        busy.end();
        match result {
            Ok(()) if stopping => break,
            Ok(()) => {}
            // It was going anyway; how `stop` went is not the user's concern.
            Err(error) if stopping => {
                tracing::warn!(plugin = %id, error = %failure("stopped", &error), "a plugin failed while stopping");
                break;
            }
            Err(error) => return Err(failure("stopped", &error)),
        }
    }
    tracing::info!(plugin = %id, "plugin stopped");
    Ok(())
}

fn refuel(store: &mut Store<PluginState>) -> Result<(), String> {
    store.set_fuel(FUEL_PER_CALL).map_err(|e| internal(&e))
}

/// The engine every plugin is compiled for. Fuel is what stops a plugin
/// that does not return.
fn engine() -> Result<&'static Engine, String> {
    static ENGINE: OnceLock<Result<Engine, String>> = OnceLock::new();
    ENGINE
        .get_or_init(|| {
            let mut config = Config::new();
            config.wasm_component_model(true);
            config.consume_fuel(true);
            // Plugins are compiled at every start, and do little once they
            // run: optimising them costs more than it gives back.
            config.cranelift_opt_level(OptLevel::None);
            Engine::new(&config).map_err(|error| internal(&error))
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// Reads and compiles a component. Compiling takes a moment, so the last
/// few are kept by their contents: switching a plugin off and on again, or
/// starting it once more after a rescan, compiles nothing.
fn compiled(engine: &Engine, path: &Path) -> Result<Component, String> {
    const KEPT: usize = 8;
    static CACHE: Mutex<VecDeque<(Arc<[u8]>, Component)>> = Mutex::new(VecDeque::new());

    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let size = std::fs::metadata(path)
        .map_err(|error| format!("Its file {name} could not be read: {error}."))?
        .len();
    if size > MAX_COMPONENT_BYTES {
        return Err(format!("Its file {name} is too large to be a plugin."));
    }
    let bytes: Arc<[u8]> = std::fs::read(path)
        .map_err(|error| format!("Its file {name} could not be read: {error}."))?
        .into();

    // Held while compiling, so that the same component asked for twice at
    // once is compiled once.
    let mut cache = lock(&CACHE);
    if let Some((_, component)) = cache.iter().find(|(kept, _)| *kept == bytes) {
        return Ok(component.clone());
    }
    let component = Component::new(engine, &bytes).map_err(|error| {
        tracing::warn!(file = %path.display(), error = %format!("{error:#}"), "a plugin's component could not be compiled");
        format!(
            "Its file {name} is not a plugin this azmusic can run. It has to be a WebAssembly component built for plugin API {}.",
            azmusic_plugin_api::API_VERSION
        )
    })?;
    if cache.len() == KEPT {
        cache.pop_front();
    }
    cache.push_back((bytes, component.clone()));
    Ok(component)
}

/// Puts why a call into a plugin failed into words for the user. `what`
/// finishes the sentence "It ...".
fn failure(what: &str, error: &wasmtime::Error) -> String {
    let text = format!("{error:#}");
    if matches!(error.downcast_ref::<Trap>(), Some(Trap::OutOfFuel)) {
        return format!("It {what}: it ran for too long without finishing.");
    }
    if text.contains("growing memory") || text.contains("memory limit") {
        return format!(
            "It {what}: it asked for more memory than a plugin may use ({} MiB).",
            MAX_MEMORY_BYTES / (1024 * 1024)
        );
    }
    if let Some(trap) = error.downcast_ref::<Trap>() {
        return format!("It {what}: it crashed ({trap}).");
    }
    // The first line says what; the rest is a backtrace of the plugin.
    let line = error.root_cause().to_string();
    let line = line.lines().next().unwrap_or_default().trim().to_owned();
    format!("It {what}: {}.", line.trim_end_matches('.'))
}

/// A failure of the host's own, which a user can do nothing about.
fn internal(error: &wasmtime::Error) -> String {
    format!("The plugin runtime could not be set up: {error:#}.")
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a plugin's store holds: a WASI context with nothing in it, the
/// limits on its memory, and what the host functions need.
struct PluginState {
    wasi: WasiCtx,
    table: ResourceTable,
    limits: Limits,
    host: HostCtx,
}

/// How large a plugin may grow. wasmtime's own limits look at each memory
/// and each table by itself, and a component may have several: this hands
/// them what all of them come to.
///
/// Nothing a plugin has is given back before it ends, and it ends at the
/// first growth that fails, so what was allowed is what it has.
struct Limits {
    of_all: StoreLimits,
    memory: usize,
    elements: usize,
}

impl Default for Limits {
    fn default() -> Self {
        let of_all = StoreLimitsBuilder::new()
            .memory_size(MAX_MEMORY_BYTES)
            .table_elements(MAX_TABLE_ELEMENTS)
            .instances(64)
            .memories(16)
            .tables(64)
            .trap_on_grow_failure(true)
            .build();
        Self {
            of_all,
            memory: 0,
            elements: 0,
        }
    }
}

impl ResourceLimiter for Limits {
    fn memory_growing(
        &mut self,
        current: usize,
        desired: usize,
        _maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        let all = self.memory.saturating_add(desired.saturating_sub(current));
        // One that grows past a maximum of its own fails after this.
        let allowed = self.of_all.memory_growing(self.memory, all, None)?;
        self.memory = all;
        Ok(allowed)
    }

    fn memory_grow_failed(&mut self, error: wasmtime::Error) -> wasmtime::Result<()> {
        self.of_all.memory_grow_failed(error)
    }

    fn table_growing(
        &mut self,
        current: usize,
        desired: usize,
        _maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        let all = self
            .elements
            .saturating_add(desired.saturating_sub(current));
        let allowed = self.of_all.table_growing(self.elements, all, None)?;
        self.elements = all;
        Ok(allowed)
    }

    fn table_grow_failed(&mut self, error: wasmtime::Error) -> wasmtime::Result<()> {
        self.of_all.table_grow_failed(error)
    }

    fn instances(&self) -> usize {
        self.of_all.instances()
    }

    fn tables(&self) -> usize {
        self.of_all.tables()
    }

    fn memories(&self) -> usize {
        self.of_all.memories()
    }
}

impl PluginState {
    fn new(host: HostCtx) -> Self {
        // Plugins are built for wasm32-wasip2 and so import WASI, but get
        // nothing through it: no folders, no environment, no arguments, no
        // sockets, no name lookups, and standard streams that lead nowhere
        // (the builder's defaults, with the network spelt out). Clocks and
        // random numbers are all that works.
        let wasi = WasiCtxBuilder::new()
            .allow_tcp(false)
            .allow_udp(false)
            .allow_ip_name_lookup(false)
            .allow_blocking_current_thread(false)
            .build();
        Self {
            wasi,
            table: ResourceTable::new(),
            limits: Limits::default(),
            host,
        }
    }
}

impl WasiView for PluginState {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}

/// What the host functions work with.
struct HostCtx {
    id: String,
    permissions: Permissions,
    allowed_hosts: Vec<String>,
    storage: Arc<Shared>,
    app: App,
    handle: Handle,
    /// Cleared when the plugin is told to stop, which may be in the middle
    /// of a call: from then on it learns nothing, reaches nobody and keeps
    /// nothing, but for what its `stop` stores.
    alive: Arc<AtomicBool>,
    /// Whether the call it is in is `stop`.
    stopping: bool,
    warned: Warned,
    /// What the service said about the lyrics of the tracks last asked
    /// about, oldest first, and when it said so.
    lyrics: VecDeque<(TrackId, Instant, LyricsAnswer)>,
}

/// What asking the service for a track's lyrics came to.
type LyricsAnswer = Result<Option<Lyrics>, String>;

/// Which refusals have been logged, so that each is logged once.
#[derive(Default)]
struct Warned {
    state: bool,
    control: bool,
    storage: bool,
    lyrics: bool,
}

/// Why a plugin that has been told to stop is refused something.
const BEING_STOPPED: &str = "the plugin is being stopped";

impl HostCtx {
    /// Whether the plugin is still switched on.
    fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }

    /// The plugin's storage, for it to change. `None` once it has been told
    /// to stop, except in its `stop`: that one is for storing what it wants
    /// to find again.
    fn storage_to_change(&self) -> Option<std::sync::MutexGuard<'_, Storage>> {
        (self.is_alive() || self.stopping)
            .then(|| self.storage.get().map(lock))
            .flatten()
    }

    /// Sends a command to the core and waits for it, unless the plugin has
    /// been told to stop.
    fn tell(&self, command: Command) {
        if !self.is_alive() {
            return;
        }
        if let Err(error) = self.handle.block_on(self.app.dispatch(command)) {
            tracing::debug!(plugin = %self.id, %error, "the core refused what a plugin asked");
        }
    }

    /// Sends a playback command if the plugin may control the player.
    fn control(&mut self, command: Command) {
        if self.permissions.player_control {
            self.tell(command);
        } else if !std::mem::replace(&mut self.warned.control, true) {
            tracing::warn!(
                plugin = %self.id,
                "the plugin tried to control playback without the player_control permission; ignoring it"
            );
        }
    }
}

impl HostCtx {
    /// The service's lyrics for `track`, from what was heard a moment ago
    /// when it was, and from the service otherwise.
    fn service_lyrics(&mut self, track: &TrackId) -> LyricsAnswer {
        let now = Instant::now();
        if let Some((_, heard, answer)) = self.lyrics.iter().find(|(kept, ..)| kept == track)
            && (answer.is_ok() || now.duration_since(*heard) < LYRICS_RETRY)
        {
            return answer.clone();
        }
        let answer = if !self.app.can(track.provider(), Capability::Lyrics) {
            // A service that keeps no lyrics has none for this track.
            Ok(None)
        } else {
            let asked = tokio::time::timeout(LYRICS_TIMEOUT, self.app.lyrics(track));
            match self.handle.block_on(asked) {
                Ok(Ok(lyrics)) => Ok(lyrics),
                Ok(Err(error)) => Err(error.to_string()),
                Err(_) => Err("the music service took too long to answer".to_owned()),
            }
        };
        self.lyrics.retain(|(kept, ..)| kept != track);
        if self.lyrics.len() >= LYRICS_KEPT {
            self.lyrics.pop_front();
        }
        self.lyrics.push_back((track.clone(), now, answer.clone()));
        answer
    }
}

/// The service's lyrics as the plugin API has them, cut down to what may
/// be shown.
fn service_lyrics(lyrics: &Lyrics) -> wit_lyrics::ServiceLyrics {
    let lines = match &lyrics.body {
        LyricsBody::Plain(text) => text
            .lines()
            .take(MAX_LINES)
            .map(|line| wit_lyrics::Line {
                at_ms: None,
                text: clip(line.trim().to_owned(), MAX_TEXT_CHARS),
            })
            .collect(),
        LyricsBody::Synced(lines) => lines
            .iter()
            .take(MAX_LINES)
            .map(|line| wit_lyrics::Line {
                at_ms: Some(u64::try_from(line.start.as_millis()).unwrap_or(u64::MAX)),
                text: clip(line.text.trim().to_owned(), MAX_TEXT_CHARS),
            })
            .collect(),
    };
    wit_lyrics::ServiceLyrics {
        lines,
        source: clip(lyrics.source.clone(), MAX_LABEL_CHARS),
    }
}

impl types::Host for PluginState {}

impl player::Host for PluginState {
    fn state(&mut self) -> types::PlayerState {
        let host = &mut self.host;
        if host.permissions.player && host.is_alive() {
            player_state(&host.app.snapshot())
        } else {
            if !host.permissions.player && !std::mem::replace(&mut host.warned.state, true) {
                tracing::warn!(
                    plugin = %host.id,
                    "the plugin asked what is playing without the player permission; telling it nothing"
                );
            }
            // The same as when nothing is loaded; the volume and speed are
            // not the plugin's to know either.
            types::PlayerState {
                status: types::PlayerStatus::Stopped,
                track: None,
                position_ms: 0,
                duration_ms: None,
                volume: 1.0,
                speed: 1.0,
            }
        }
    }

    fn play(&mut self) {
        self.host.control(Command::Play);
    }

    fn pause(&mut self) {
        self.host.control(Command::Pause);
    }

    fn next(&mut self) {
        self.host.control(Command::Next);
    }

    fn previous(&mut self) {
        self.host.control(Command::Previous);
    }

    fn seek(&mut self, position_ms: u64) {
        self.host
            .control(Command::Seek(Duration::from_millis(position_ms)));
    }

    fn set_volume(&mut self, volume: f32) {
        if volume.is_finite() {
            self.host
                .control(Command::SetVolume(volume.clamp(0.0, 1.0)));
        }
    }

    fn set_speed(&mut self, speed: f32) {
        // The core refuses a speed outside what the engine can play.
        if speed.is_finite() {
            self.host.control(Command::SetSpeed(speed));
        }
    }
}

impl wit_http::Host for PluginState {
    fn fetch(&mut self, req: wit_http::Request) -> Result<wit_http::Response, wit_http::HttpError> {
        let host = &self.host;
        if !host.is_alive() {
            return Err(wit_http::HttpError::Failed(BEING_STOPPED.to_owned()));
        }
        let request = http::Request {
            method: req.method,
            url: req.url,
            headers: req.headers,
            body: req.body,
        };
        match host
            .handle
            .block_on(http::fetch(request, &host.allowed_hosts))
        {
            Ok(response) => Ok(wit_http::Response {
                status: response.status,
                headers: response.headers,
                body: response.body,
            }),
            Err(http::Error::NotAllowed(why)) => {
                tracing::warn!(plugin = %host.id, why, "refused a plugin's request");
                Err(wit_http::HttpError::NotAllowed(why))
            }
            Err(http::Error::Timeout) => Err(wit_http::HttpError::Timeout),
            Err(http::Error::Failed(why)) => Err(wit_http::HttpError::Failed(why)),
        }
    }
}

impl wit_lyrics::Host for PluginState {
    fn service(
        &mut self,
        track: String,
    ) -> Result<Option<wit_lyrics::ServiceLyrics>, wit_lyrics::LyricsError> {
        let host = &mut self.host;
        if !host.permissions.service_lyrics {
            if !std::mem::replace(&mut host.warned.lyrics, true) {
                tracing::warn!(
                    plugin = %host.id,
                    "the plugin asked for the service's lyrics without the service_lyrics permission; refusing"
                );
            }
            return Err(wit_lyrics::LyricsError::NotAllowed);
        }
        if !host.is_alive() {
            return Err(wit_lyrics::LyricsError::Failed(BEING_STOPPED.to_owned()));
        }
        // Only for the track that is loaded: a plugin is not to go through
        // the catalogue asking the service about one song after another.
        let Some(loaded) = host
            .app
            .snapshot()
            .track
            .map(|loaded| loaded.id)
            .filter(|loaded| loaded.to_string() == track)
        else {
            return Err(wit_lyrics::LyricsError::NotCurrent);
        };
        host.service_lyrics(&loaded)
            .map(|lyrics| lyrics.map(|lyrics| service_lyrics(&lyrics)))
            .map_err(wit_lyrics::LyricsError::Failed)
    }
}

impl storage::Host for PluginState {
    fn get(&mut self, key: String) -> Option<String> {
        lock(self.host.storage.get()?).get(&key)
    }

    fn set(&mut self, key: String, value: String) {
        let host = &mut self.host;
        let Some(stored) = host.storage_to_change().map(|mut to| to.set(&key, &value)) else {
            return;
        };
        if let Err(error) = stored
            && !std::mem::replace(&mut host.warned.storage, true)
        {
            tracing::warn!(plugin = %host.id, %error, "a plugin's value was not stored");
        }
    }

    fn remove(&mut self, key: String) {
        let host = &self.host;
        let removed = host.storage_to_change().map(|mut from| from.remove(&key));
        if let Some(Err(error)) = removed {
            tracing::warn!(plugin = %host.id, %error, "a plugin's value was not removed");
        }
    }
}

impl wit_log::Host for PluginState {
    fn write(&mut self, level: wit_log::Level, message: String) {
        let plugin = self.host.id.as_str();
        let message = clip(message, MAX_LOG_CHARS);
        match level {
            wit_log::Level::Debug => tracing::debug!(plugin, "{message}"),
            wit_log::Level::Info => tracing::info!(plugin, "{message}"),
            wit_log::Level::Warn => tracing::warn!(plugin, "{message}"),
            wit_log::Level::Error => tracing::error!(plugin, "{message}"),
        }
    }
}

impl ui::Host for PluginState {
    fn render(&mut self, slot: ui::Slot, widgets: Vec<ui::Widget>) {
        let slot = match slot {
            ui::Slot::PlayerBar => PluginSlot::PlayerBar,
            ui::Slot::Sidebar => PluginSlot::Sidebar,
            ui::Slot::Overlay => PluginSlot::Overlay,
            ui::Slot::Settings => PluginSlot::Settings,
        };
        if widgets.len() > MAX_WIDGETS {
            tracing::warn!(
                plugin = %self.host.id,
                asked = widgets.len(),
                "a plugin rendered more widgets than are shown; leaving out the rest"
            );
        }
        let widgets = widgets
            .into_iter()
            .take(MAX_WIDGETS)
            .filter_map(widget)
            .collect();
        self.host.tell(Command::SetPluginWidgets {
            plugin: self.host.id.clone(),
            slot,
            widgets,
        });
    }
}

/// Turns a plugin's widget into the core's, cut down to what may be shown.
/// A slider whose numbers make no sense is left out.
fn widget(widget: ui::Widget) -> Option<PluginWidget> {
    Some(match widget {
        ui::Widget::Text(text) => PluginWidget::Text(clip(text, MAX_TEXT_CHARS)),
        ui::Widget::Button(button) => PluginWidget::Button {
            id: clip(button.id, MAX_ID_CHARS),
            label: clip(button.label, MAX_LABEL_CHARS),
            icon: button.icon.map(|icon| clip(icon, MAX_ID_CHARS)),
        },
        ui::Widget::Toggle(toggle) => PluginWidget::Toggle {
            id: clip(toggle.id, MAX_ID_CHARS),
            label: clip(toggle.label, MAX_LABEL_CHARS),
            on: toggle.on,
        },
        ui::Widget::Slider(slider) => {
            let (min, max, value) = (slider.min, slider.max, slider.value);
            if !(min.is_finite() && max.is_finite() && value.is_finite() && min < max) {
                return None;
            }
            PluginWidget::Slider {
                id: clip(slider.id, MAX_ID_CHARS),
                label: clip(slider.label, MAX_LABEL_CHARS),
                min,
                max,
                value: value.clamp(min, max),
            }
        }
        ui::Widget::Lines(lines) => {
            // Times that do not go with the lines one for one would send
            // a press somewhere else in the song: better none.
            let starts_ms = if lines.starts_ms.len() == lines.items.len() {
                lines.starts_ms.into_iter().take(MAX_LINES).collect()
            } else {
                Vec::new()
            };
            let items: Vec<String> = lines
                .items
                .into_iter()
                .take(MAX_LINES)
                .map(|line| clip(line, MAX_TEXT_CHARS))
                .collect();
            let highlighted = lines
                .highlighted
                .filter(|line| (*line as usize) < items.len());
            PluginWidget::Lines {
                items,
                highlighted,
                starts_ms,
            }
        }
    })
}

/// Cuts `text` to at most `max` characters.
fn clip(mut text: String, max: usize) -> String {
    if let Some((at, _)) = text.char_indices().nth(max) {
        text.truncate(at);
    }
    text
}

/// The player's state as the plugin API has it.
fn player_state(snapshot: &PlayerSnapshot) -> types::PlayerState {
    let millis = |time: Duration| u64::try_from(time.as_millis()).unwrap_or(u64::MAX);
    types::PlayerState {
        status: match snapshot.status {
            PlayerStatus::Stopped => types::PlayerStatus::Stopped,
            PlayerStatus::Loading => types::PlayerStatus::Loading,
            PlayerStatus::Playing => types::PlayerStatus::Playing,
            PlayerStatus::Paused => types::PlayerStatus::Paused,
        },
        track: snapshot.track.as_ref().map(|track| types::Track {
            id: track.id.to_string(),
            title: track.title.clone(),
            artists: track
                .artists
                .iter()
                .map(|artist| types::ArtistRef {
                    id: artist.id.as_ref().map(ToString::to_string),
                    name: artist.name.clone(),
                })
                .collect(),
            album: track.album.as_ref().map(|album| album.title.clone()),
            duration_ms: track.duration.map(millis),
            artwork: track
                .artwork
                .0
                .iter()
                .map(|picture| types::Thumbnail {
                    url: picture.url.clone(),
                    width: picture.width,
                    height: picture.height,
                })
                .collect(),
            explicit: track.explicit,
        }),
        position_ms: millis(snapshot.position),
        duration_ms: snapshot.duration.map(millis),
        volume: snapshot.volume,
        speed: snapshot.speed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clips_by_characters() {
        assert_eq!(clip("häagen".into(), 2), "hä");
        assert_eq!(clip("short".into(), 20), "short");
        assert_eq!(clip("日本語".into(), 0), "");
    }

    #[test]
    fn widgets_are_cut_down_to_size() {
        let text = widget(ui::Widget::Text("x".repeat(MAX_TEXT_CHARS * 2)));
        assert!(matches!(text, Some(PluginWidget::Text(t)) if t.len() == MAX_TEXT_CHARS));

        let lines = widget(ui::Widget::Lines(ui::Lines {
            items: vec!["line".into(); MAX_LINES + 5],
            highlighted: Some(u32::MAX),
            starts_ms: (0..).take(MAX_LINES + 5).collect(),
        }));
        assert!(matches!(
            lines,
            Some(PluginWidget::Lines { items, highlighted: None, starts_ms })
                if items.len() == MAX_LINES && starts_ms.len() == MAX_LINES
        ));
        // Times that are not one for each line are not times for them.
        let uneven = widget(ui::Widget::Lines(ui::Lines {
            items: vec!["one".into(), "two".into()],
            highlighted: None,
            starts_ms: vec![1000],
        }));
        assert!(matches!(
            uneven,
            Some(PluginWidget::Lines { items, starts_ms, .. })
                if items.len() == 2 && starts_ms.is_empty()
        ));

        let slider = |min, max, value| {
            widget(ui::Widget::Slider(ui::Slider {
                id: "s".into(),
                label: "S".into(),
                min,
                max,
                value,
            }))
        };
        assert!(slider(0.0, 1.0, f32::NAN).is_none());
        assert!(slider(1.0, 1.0, 1.0).is_none());
        assert!(slider(0.0, f32::INFINITY, 1.0).is_none());
        assert!(matches!(
            slider(0.0, 10.0, 99.0),
            Some(PluginWidget::Slider { value, .. }) if value == 10.0
        ));
    }

    /// A component of `count` core instances, each of them with a memory of
    /// `pages` pages (of 64 KiB, up to 2048) and a table of `elements`.
    fn component(count: u8, pages: u16, elements: u32) -> Vec<u8> {
        fn number(mut value: u32, into: &mut Vec<u8>) {
            loop {
                let low = u8::try_from(value & 0x7f).unwrap();
                value >>= 7;
                into.push(if value == 0 { low } else { low | 0x80 });
                if value == 0 {
                    return;
                }
            }
        }
        fn section(id: u8, body: &[u8], into: &mut Vec<u8>) {
            into.push(id);
            number(u32::try_from(body.len()).unwrap(), into);
            into.extend(body);
        }
        // (module (table elements funcref) (memory pages))
        let mut module = b"\0asm\x01\0\0\0".to_vec();
        let mut table = vec![1, 0x70, 0];
        number(elements, &mut table);
        section(4, &table, &mut module);
        let mut memory = vec![1, 0];
        number(pages.into(), &mut memory);
        section(5, &memory, &mut module);
        // And that module, made an instance of `count` times.
        let mut bytes = b"\0asm\x0d\0\x01\0".to_vec();
        section(1, &module, &mut bytes);
        let mut instances = vec![count];
        for _ in 0..count {
            instances.extend([0, 0, 0]);
        }
        section(2, &instances, &mut bytes);
        bytes
    }

    #[test]
    fn the_limits_are_for_all_of_a_plugins_memories_together() {
        let load = |count, pages, elements| {
            let engine = engine().expect("an engine");
            let component =
                Component::new(engine, component(count, pages, elements)).expect("it compiles");
            let mut store = Store::new(engine, Limits::default());
            store.limiter(|limits| limits);
            store.set_fuel(FUEL_PER_CALL).expect("fuel");
            Linker::new(engine)
                .instantiate(&mut store, &component)
                .map(drop)
                .map_err(|error| failure("could not be loaded", &error))
        };
        // 64 MiB at once, and in parts.
        assert_eq!(load(1, 1024, 0), Ok(()));
        assert_eq!(load(4, 256, 0), Ok(()));
        for (count, pages) in [(1, 1025), (2, 1024), (5, 256), (16, 1024)] {
            let refused = load(count, pages, 0).expect_err("too much");
            assert!(refused.contains("more memory"), "{refused}");
            assert!(refused.contains("64 MiB"), "{refused}");
        }
        assert_eq!(load(2, 1, 50_000), Ok(()));
        load(3, 1, 50_000).expect_err("too many elements");
    }
}
