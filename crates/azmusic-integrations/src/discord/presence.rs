// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The task that keeps Discord told what is playing.
//!
//! Like every integration it is a client of the App API: it hears the
//! player and the settings change, and tells the core how it stands
//! ([`Command::SetDiscordState`]) for the settings to show.
//!
//! What it promises:
//!
//! - **Nothing is sent unless the user switched it on**, and nothing at
//!   all in a build with no Discord application to appear as.
//! - **Discord is looked for only when there is something to show**: once
//!   a track is playing, paused or being loaded. From then on the
//!   connection is kept until presence is switched off or azmusic quits.
//! - **What stands is said again every [`REFRESH`]**, since arRPC and
//!   Vesktop forget it when they restart.
//! - **Changes are held back**, for a moment so that several at once are
//!   one, and to a few in any twenty seconds, which is all Discord
//!   passes on.
//! - **Quitting clears it.** Discord also clears it when the connection
//!   goes, so a crash leaves nothing behind either.
//! - **A Discord that is not running is looked for again quietly**, every
//!   [`RETRY`], and the log says so once.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use azmusic_core::{App, Command, DiscordState, Event, PlayerStatus};
use serde_json::{Value, json};
use tokio::runtime::Handle;
use tokio::sync::broadcast::{self, error::RecvError};
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;

use super::ipc::{self, Connection, Frame, IpcError};
use super::{Activity, REFRESH, TrackLink, activity};

/// How long after a change before Discord is told, so the several events
/// one click causes are one message.
const SETTLE: Duration = Duration::from_secs(1);

/// How often a Discord that was not there is looked for again.
const RETRY: Duration = Duration::from_secs(15);

/// At most [`PACE_LIMIT`] messages in any [`PACE_WINDOW`]. Discord passes
/// on about five presence updates in twenty seconds and drops the rest,
/// so one fewer are sent and the last of a burst waits its turn.
const PACE_WINDOW: Duration = Duration::from_secs(20);
const PACE_LIMIT: usize = 4;

/// How far the start or end of a track may be from what Discord was told
/// before it is told again: more than rounding, less than any seek.
const PROGRESS_SLACK: u64 = 2;

/// How long quitting waits for the goodbye to be written.
const GOODBYE: Duration = Duration::from_millis(1500);

/// Discord's number for an application id it does not know.
const INVALID_CLIENT_ID: i64 = 4000;

/// What the task takes from its surroundings.
#[derive(Debug, Clone)]
pub struct Options {
    /// The Discord application to appear as, or `None` when this build
    /// has none: see [`application_id`](super::application_id).
    pub application_id: Option<String>,
    /// The folders Discord's socket is looked for in, in order: see
    /// [`ipc::socket_dirs`].
    pub socket_dirs: Vec<PathBuf>,
    /// Set for an azmusic that is to leave Discord alone whatever the
    /// settings say, to why, in words for the user.
    pub left_alone: Option<String>,
}

impl Options {
    /// What this process's environment gives.
    pub fn from_environment() -> Self {
        Self {
            application_id: super::application_id(),
            socket_dirs: ipc::socket_dirs(),
            left_alone: None,
        }
    }
}

/// A handle on the presence task, for the binary to end it by.
#[derive(Debug)]
pub struct Presence {
    stop: Option<mpsc::Sender<oneshot::Sender<()>>>,
}

impl Presence {
    /// Takes the song off Discord and hangs up. Returns when that is
    /// done, or after a second or two if Discord does not take it, so
    /// quitting is never held up.
    pub async fn shutdown(self) {
        let Some(stop) = self.stop else {
            return;
        };
        let (done, finished) = oneshot::channel();
        if stop.send(done).await.is_ok() {
            let _ = tokio::time::timeout(GOODBYE * 2, finished).await;
        }
    }
}

/// Starts the presence task on `runtime` and returns at once.
///
/// With no application to appear as, or told to leave Discord alone,
/// nothing is started: the core is told why and no socket is ever looked
/// for.
pub fn spawn(runtime: &Handle, app: App, options: Options) -> Presence {
    let unavailable = options.left_alone.clone().or_else(|| {
        options.application_id.is_none().then(|| {
            "This build of azmusic has not been given a Discord application to appear as yet."
                .to_owned()
        })
    });
    let application_id = match (options.application_id, unavailable) {
        (Some(application_id), None) => application_id,
        (_, why) => {
            let why = why.unwrap_or_default();
            tracing::debug!(why, "the song will not be shown on Discord");
            runtime.spawn(async move {
                let state = DiscordState::Unavailable(why);
                if let Err(error) = app.dispatch(Command::SetDiscordState(state)).await {
                    tracing::debug!(%error, "could not tell the core about Discord");
                }
            });
            return Presence { stop: None };
        }
    };
    tracing::debug!(dirs = ?options.socket_dirs, "where Discord's socket is looked for");
    let setup = Setup {
        application_id,
        dial: Dial::Sockets(options.socket_dirs),
        pid: std::process::id(),
        clock: Arc::new(unix_ms),
        settle: SETTLE,
        retry: RETRY,
    };
    spawn_with(runtime, app, setup)
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

/// How a Discord is reached.
#[derive(Clone)]
enum Dial {
    /// Over its socket, looked for under these folders.
    Sockets(Vec<PathBuf>),
    /// Over a pipe in memory, the far end of which is handed to a test's
    /// stand-in for as long as that says it is running. Tokio's paused
    /// clock, which the tests of the timing use, cannot be relied on
    /// while a real socket is being waited for.
    #[cfg(test)]
    Memory {
        calls: mpsc::UnboundedSender<tokio::io::DuplexStream>,
        running: Arc<std::sync::atomic::AtomicBool>,
        /// How much may be written before the stand-in has to read.
        capacity: usize,
    },
}

/// Everything the task needs, so a test can give it a clock and a Discord
/// of its own.
#[derive(Clone)]
struct Setup {
    application_id: String,
    dial: Dial,
    pid: u32,
    /// The time, as Unix milliseconds.
    clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    /// [`SETTLE`] and [`RETRY`], apart from in tests.
    settle: Duration,
    retry: Duration,
}

fn spawn_with(runtime: &Handle, app: App, setup: Setup) -> Presence {
    // Subscribed here, not in the task, so nothing that happens straight
    // after this returns is missed.
    let events = app.subscribe();
    let (stop, stopping) = mpsc::channel(1);
    let task = Task {
        app,
        setup,
        connection: None,
        shown: None,
        refresh_at: None,
        refresh_due: false,
        sent: VecDeque::new(),
        retry_at: None,
        settle_at: Some(Instant::now()),
        quitting: false,
        state: None,
        complaint: None,
        nonce: 0,
    };
    runtime.spawn(task.run(events, stopping));
    Presence { stop: Some(stop) }
}

/// The presence at work.
struct Task {
    app: App,
    setup: Setup,
    connection: Option<Connection>,
    /// What Discord was last told to show; `None` for nothing.
    shown: Option<Activity>,
    /// When what is shown is to be said again.
    refresh_at: Option<Instant>,
    /// That time has come, and it has not been said again yet.
    refresh_due: bool,
    /// When the last few messages went, for the pace.
    sent: VecDeque<Instant>,
    /// Not to look for Discord again before this.
    retry_at: Option<Instant>,
    /// When to look at what should be shown.
    settle_at: Option<Instant>,
    /// The application is closing: nothing more is to be shown.
    quitting: bool,
    /// What the core was last told.
    state: Option<DiscordState>,
    /// What Discord last objected to, so the log has it once.
    complaint: Option<String>,
    nonce: u64,
}

/// Waits until `at`, or for ever when there is nothing to wait for.
async fn until(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

/// The next frame, or for ever when nobody is connected.
async fn next_frame(connection: &mut Option<Connection>) -> Option<Frame> {
    match connection {
        Some(connection) => connection.next().await,
        None => std::future::pending().await,
    }
}

impl Task {
    async fn run(
        mut self,
        mut events: broadcast::Receiver<Event>,
        mut stopping: mpsc::Receiver<oneshot::Sender<()>>,
    ) {
        loop {
            let retry_at = self.retry_at.filter(|_| self.connection.is_none());
            tokio::select! {
                done = stopping.recv() => {
                    self.hang_up().await;
                    if let Some(done) = done {
                        let _ = done.send(());
                    }
                    break;
                }
                event = events.recv() => match event {
                    Ok(Event::Player(_) | Event::SettingsChanged) | Err(RecvError::Lagged(_)) => {
                        self.settle_soon();
                    }
                    // Sent several times a second. It only matters to
                    // what Discord has been shown, and a seek is seen at
                    // the next look.
                    Ok(Event::Position(_)) => {
                        if self.shown.is_some() {
                            self.settle_soon();
                        }
                    }
                    // The window is about to close. The binary asks for
                    // the same once it has, but by then there may be no
                    // time left.
                    Ok(Event::QuitRequested | Event::RestartRequested) => {
                        self.quitting = true;
                        self.hang_up().await;
                    }
                    Ok(_) => {}
                    Err(RecvError::Closed) => {
                        self.hang_up().await;
                        break;
                    }
                },
                () = until(self.settle_at) => {
                    self.settle_at = None;
                    self.catch_up().await;
                }
                () = until(self.refresh_at) => {
                    self.refresh_at = None;
                    self.refresh_due = true;
                    self.catch_up().await;
                }
                () = until(retry_at) => {
                    self.retry_at = None;
                    self.catch_up().await;
                }
                frame = next_frame(&mut self.connection) => self.heard(frame).await,
            }
        }
    }

    /// Asks for a look at what should be shown, a moment from now.
    fn settle_soon(&mut self) {
        if self.settle_at.is_none() {
            self.settle_at = Some(Instant::now() + self.setup.settle);
        }
    }

    async fn report(&mut self, state: DiscordState) {
        if self.state.as_ref() == Some(&state) {
            return;
        }
        self.state = Some(state.clone());
        if let Err(error) = self.app.dispatch(Command::SetDiscordState(state)).await {
            tracing::debug!(%error, "could not tell the core about Discord");
        }
    }

    /// Brings Discord in line with the player and the settings: looks
    /// for it if there is something to show, and tells it what changed,
    /// or what stands when that is due to be said again.
    async fn catch_up(&mut self) {
        if self.quitting {
            return;
        }
        let settings = self.app.settings().discord;
        if !settings.enabled {
            self.hang_up().await;
            self.retry_at = None;
            self.report(DiscordState::Off).await;
            return;
        }
        let player = self.app.snapshot();

        if self.connection.is_none() {
            if player.track.is_none() {
                // Nothing to show, so nothing to look for.
                self.retry_at = None;
                self.report(DiscordState::Waiting).await;
                return;
            }
            if self.retry_at.is_some_and(|at| Instant::now() < at) {
                return;
            }
            if !self.connect().await {
                return;
            }
        }

        let wanted = if player.status == PlayerStatus::Loading {
            // A track on its way is neither the last one nor yet this
            // one: what is shown stays until it plays or fails, which
            // also keeps one skip from being two messages.
            self.shown.clone()
        } else {
            let link = player.track.as_ref().and_then(|track| {
                let url = self.app.track_url(&track.id)?;
                let (_, service) = self
                    .app
                    .providers()
                    .into_iter()
                    .find(|(id, _)| id == track.id.provider())?;
                Some(TrackLink { service, url })
            });
            activity(&settings, &player, link.as_ref(), (self.setup.clock)())
        };
        let same = match (&wanted, &self.shown) {
            (None, None) => true,
            (Some(wanted), Some(shown)) => wanted.shows_the_same_as(shown, PROGRESS_SLACK),
            _ => false,
        };
        let wanted = if same {
            if !self.refresh_due || wanted.is_none() {
                self.refresh_due = false;
                return;
            }
            // Said again exactly as before: a start a second off would
            // make the progress bar jump.
            self.shown.clone()
        } else {
            wanted
        };
        if let Some(free_at) = self.pace() {
            self.settle_at = Some(free_at);
            return;
        }
        self.say(wanted).await;
    }

    /// When the next message may go, if not now.
    fn pace(&mut self) -> Option<Instant> {
        let now = Instant::now();
        while self
            .sent
            .front()
            .is_some_and(|sent| now.duration_since(*sent) >= PACE_WINDOW)
        {
            self.sent.pop_front();
        }
        if self.sent.len() < PACE_LIMIT {
            return None;
        }
        self.sent.front().map(|oldest| *oldest + PACE_WINDOW)
    }

    /// Looks for Discord and introduces azmusic. Says how it went.
    async fn connect(&mut self) -> bool {
        match dial(&self.setup).await {
            Ok(connection) => {
                tracing::info!(socket = %connection.path().display(), "showing what plays on Discord");
                self.connection = Some(connection);
                self.shown = None;
                self.refresh_at = None;
                self.refresh_due = false;
                self.retry_at = None;
                self.complaint = None;
                self.report(DiscordState::Connected).await;
                true
            }
            Err(error) => {
                let state = match &error {
                    IpcError::Refused { code, .. } if *code == INVALID_CLIENT_ID => {
                        DiscordState::Failed(
                            "Discord does not know the application azmusic appears as.".to_owned(),
                        )
                    }
                    IpcError::Refused { message, .. } => DiscordState::Failed(format!(
                        "Discord would not talk to azmusic: {message}"
                    )),
                    _ => DiscordState::Searching,
                };
                // Once, not every quarter of a minute.
                if self.state.as_ref() != Some(&state) {
                    tracing::info!(%error, "Discord is not there to show what plays; looking again now and then");
                }
                self.retry_at = Some(Instant::now() + self.setup.retry);
                self.report(state).await;
                false
            }
        }
    }

    /// Tells Discord what to show, or to show nothing.
    async fn say(&mut self, wanted: Option<Activity>) {
        let Some(connection) = &mut self.connection else {
            return;
        };
        self.nonce += 1;
        let command = set_activity(self.setup.pid, wanted.as_ref(), self.nonce);
        match connection.send(&command).await {
            Ok(()) => {
                let now = Instant::now();
                self.sent.push_back(now);
                self.refresh_at = wanted.is_some().then(|| now + REFRESH);
                self.refresh_due = false;
                self.shown = wanted;
            }
            Err(error) => self.lost(&error).await,
        }
    }

    /// Something arrived from Discord, or the connection ended.
    async fn heard(&mut self, frame: Option<Frame>) {
        let Some(frame) = frame else {
            return self.lost(&IpcError::Closed).await;
        };
        match frame.opcode {
            ipc::OP_PING => {
                let answered = match &mut self.connection {
                    Some(connection) => connection.pong(frame).await,
                    None => Ok(()),
                };
                if let Err(error) = answered {
                    self.lost(&error).await;
                }
            }
            ipc::OP_PONG => {}
            ipc::OP_CLOSE => self.lost(&ipc::refusal(&frame)).await,
            ipc::OP_FRAME => {
                let Some(answer) = frame.value() else {
                    return self.lost(&IpcError::Unexpected).await;
                };
                if answer["evt"] == "ERROR" {
                    let message: String = answer["data"]["message"]
                        .as_str()
                        .unwrap_or("no reason given")
                        .chars()
                        .take(200)
                        .collect();
                    if self.complaint.as_deref() != Some(message.as_str()) {
                        tracing::warn!(message, "Discord did not take what azmusic sent");
                        self.complaint = Some(message.clone());
                    }
                    self.report(DiscordState::Failed(format!(
                        "Discord did not take what azmusic sent: {message}"
                    )))
                    .await;
                } else if answer["cmd"] == "SET_ACTIVITY" {
                    self.complaint = None;
                    self.report(DiscordState::Connected).await;
                }
            }
            _ => self.lost(&IpcError::Unexpected).await,
        }
    }

    /// The connection is gone, or cannot be trusted any more.
    async fn lost(&mut self, error: &IpcError) {
        if self.connection.take().is_none() {
            return;
        }
        tracing::info!(%error, "Discord went away; looking for it again now and then");
        self.shown = None;
        self.refresh_at = None;
        self.refresh_due = false;
        self.retry_at = Some(Instant::now() + self.setup.retry);
        self.report(DiscordState::Searching).await;
    }

    /// Takes the song off Discord, says goodbye and hangs up, all within
    /// [`GOODBYE`].
    async fn hang_up(&mut self) {
        let Some(mut connection) = self.connection.take() else {
            return;
        };
        self.nonce += 1;
        let clear = set_activity(self.setup.pid, None, self.nonce);
        let goodbye = async {
            // Whether or not anything is thought to be shown: Discord
            // may have been told a moment ago.
            if connection.send(&clear).await.is_ok() {
                connection.close().await;
            }
        };
        if tokio::time::timeout(GOODBYE, goodbye).await.is_err() {
            tracing::debug!("Discord did not take the goodbye in time");
        }
        tracing::info!("no longer showing what plays on Discord");
        self.shown = None;
        self.refresh_at = None;
        self.refresh_due = false;
    }
}

/// Reaches a Discord and introduces azmusic to it.
async fn dial(setup: &Setup) -> Result<Connection, IpcError> {
    let application_id = &setup.application_id;
    match &setup.dial {
        Dial::Sockets(dirs) => {
            let dirs = dirs.clone();
            // A few hundred looks at the disk, off the runtime.
            let sockets = tokio::task::spawn_blocking(move || ipc::candidates(&dirs))
                .await
                .unwrap_or_default();
            Connection::open(&sockets, application_id).await
        }
        #[cfg(test)]
        Dial::Memory {
            calls,
            running,
            capacity,
        } => {
            if !running.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(IpcError::NotFound);
            }
            let (near, far) = tokio::io::duplex(*capacity);
            calls.send(far).map_err(|_| IpcError::NotFound)?;
            Connection::over(near, application_id, std::path::Path::new("memory")).await
        }
    }
}

/// The command that sets the presence of process `pid`, or clears it.
fn set_activity(pid: u32, activity: Option<&Activity>, nonce: u64) -> Value {
    json!({
        "cmd": "SET_ACTIVITY",
        "args": { "pid": pid, "activity": activity },
        // Only has to differ from the last: Discord repeats it in its
        // answer.
        "nonce": format!("azmusic-{pid}-{nonce}"),
    })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use azmusic_audio::{AudioEngine, NullEngine};
    use azmusic_core::Settings;
    use azmusic_model::Track;
    use azmusic_provider::Provider;
    use azmusic_provider::testkit::FakeProvider;
    use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, DuplexStream};
    use tokio::net::{UnixListener, UnixStream};
    use tokio::task::JoinHandle;

    use super::super::ipc::testing::Scratch;
    use super::super::ipc::{
        OP_CLOSE, OP_FRAME, OP_HANDSHAKE, OP_PING, OP_PONG, read_frame, write_frame,
    };
    use super::*;

    /// Where the test's clock starts, as Unix seconds.
    const EPOCH: u64 = 1_800_000_000;

    /// How often the test moves the music on.
    const TICK: Duration = Duration::from_millis(250);

    /// An azmusic with a fake catalogue and a silent engine, and a
    /// stand-in for Discord at the far end of a pipe in memory.
    struct Fixture {
        app: App,
        tracks: Vec<Track>,
        /// The far end of each connection azmusic opens.
        calls: mpsc::UnboundedReceiver<DuplexStream>,
        dial: Dial,
        /// Whether the stand-in is there to be found.
        running: Arc<AtomicBool>,
        presence: Option<Presence>,
        started: Instant,
        clockwork: JoinHandle<()>,
    }

    fn azmusic(change: impl FnOnce(&mut Settings)) -> (App, Arc<NullEngine>, Vec<Track>) {
        let provider = FakeProvider::new();
        let tracks = provider.tracks().to_vec();
        let engine = Arc::new(NullEngine::new());
        let app = App::new(
            [Arc::new(provider) as Arc<dyn Provider>],
            engine.clone() as Arc<dyn AudioEngine>,
        );
        let mut settings = Settings::default();
        change(&mut settings);
        app.restore(settings);
        app.spawn_engine_listener();
        (app, engine, tracks)
    }

    /// The silent engine keeps no time, so this moves the position along
    /// as a real one does while it plays.
    fn keep_time(app: App, engine: Arc<NullEngine>) -> JoinHandle<()> {
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(TICK).await;
                // What was asked at this same moment is heard first.
                for _ in 0..8 {
                    tokio::task::yield_now().await;
                }
                let player = app.snapshot();
                if player.status == PlayerStatus::Playing {
                    let _ = engine.seek(player.position + TICK.mul_f32(player.speed));
                }
            }
        })
    }

    impl Fixture {
        /// Presence switched on, and a Discord running.
        fn new() -> Self {
            Self::with(64 * 1024, |settings| settings.discord.enabled = true)
        }

        fn with(capacity: usize, change: impl FnOnce(&mut Settings)) -> Self {
            let (app, engine, tracks) = azmusic(change);
            let (caller, calls) = mpsc::unbounded_channel();
            let running = Arc::new(AtomicBool::new(true));
            let dial = Dial::Memory {
                calls: caller,
                running: running.clone(),
                capacity,
            };
            let clockwork = keep_time(app.clone(), engine);
            Self {
                app,
                tracks,
                calls,
                dial,
                running,
                presence: None,
                started: Instant::now(),
                clockwork,
            }
        }

        fn start(&mut self) {
            let started = self.started;
            let setup = Setup {
                application_id: "42".to_owned(),
                dial: self.dial.clone(),
                pid: 7,
                clock: Arc::new(move || EPOCH * 1000 + millis(started.elapsed())),
                settle: SETTLE,
                retry: RETRY,
            };
            self.presence = Some(spawn_with(&Handle::current(), self.app.clone(), setup));
        }

        /// The time on the test's clock, as Unix seconds.
        fn now(&self) -> u64 {
            EPOCH + self.started.elapsed().as_secs()
        }

        async fn tell(&self, command: Command) {
            self.app.dispatch(command).await.expect("command succeeds");
        }

        async fn play(&self, start: usize) {
            self.tell(Command::PlayTracks {
                tracks: self.tracks.clone(),
                start,
            })
            .await;
        }

        async fn change(&self, change: impl FnOnce(&mut azmusic_core::settings::Discord)) {
            let mut discord = self.app.settings().discord;
            change(&mut discord);
            self.tell(Command::SetDiscord(discord)).await;
        }

        /// Takes the next connection and answers its handshake as
        /// Discord does.
        async fn accept(&mut self) -> Discord<DuplexStream> {
            let stream = self.calls.recv().await.expect("azmusic is running");
            Discord::greet(stream).await
        }

        /// Whether anyone connects, given `wait` to do so.
        async fn nobody_calls_for(&mut self, wait: Duration) {
            let called = tokio::time::timeout(wait, self.calls.recv()).await;
            assert!(called.is_err(), "nothing was to connect");
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            self.clockwork.abort();
        }
    }

    fn millis(duration: Duration) -> u64 {
        u64::try_from(duration.as_millis()).expect("fits")
    }

    /// The stand-in's end of one connection.
    struct Discord<S> {
        stream: S,
    }

    impl<S: AsyncRead + AsyncWrite + Unpin> Discord<S> {
        /// Answers the handshake as Discord does.
        async fn greet(mut stream: S) -> Self {
            let hello = read_frame(&mut stream).await.expect("reads the handshake");
            assert_eq!(hello.opcode, OP_HANDSHAKE);
            assert_eq!(
                hello.value().expect("is json"),
                json!({ "v": 1, "client_id": "42" })
            );
            let ready = json!({ "cmd": "DISPATCH", "evt": "READY", "data": { "v": 1 } });
            write_frame(&mut stream, &Frame::json(OP_FRAME, &ready))
                .await
                .expect("writes");
            Self { stream }
        }

        /// The next thing azmusic sends, answered as Discord answers.
        async fn frame(&mut self) -> Frame {
            let frame = read_frame(&mut self.stream).await.expect("reads a frame");
            if frame.opcode == OP_FRAME {
                let command = frame.value().expect("is json");
                let answer = json!({
                    "cmd": command["cmd"],
                    "data": command["args"]["activity"],
                    "evt": null,
                    "nonce": command["nonce"],
                });
                // Azmusic may have hung up straight after its last word.
                let _ = write_frame(&mut self.stream, &Frame::json(OP_FRAME, &answer)).await;
            }
            frame
        }

        async fn say(&mut self, opcode: u32, payload: &Value) {
            write_frame(&mut self.stream, &Frame::json(opcode, payload))
                .await
                .expect("writes");
        }

        /// The activity of the next `SET_ACTIVITY`; `Value::Null` for a
        /// clear.
        async fn activity(&mut self) -> Value {
            let frame = self.frame().await;
            assert_eq!(frame.opcode, OP_FRAME);
            let command = frame.value().expect("is json");
            assert_eq!(command["cmd"], "SET_ACTIVITY");
            assert_eq!(command["args"]["pid"], 7);
            let nonce = command["nonce"].as_str().expect("has a nonce");
            assert!(!nonce.is_empty());
            command["args"]["activity"].clone()
        }

        /// Whether azmusic sends anything in `wait`.
        async fn hears_nothing_for(&mut self, wait: Duration) {
            let heard = tokio::time::timeout(wait, read_frame(&mut self.stream)).await;
            assert!(heard.is_err(), "nothing was to be sent, but: {heard:?}");
        }

        /// Whether azmusic has hung up.
        async fn gone(&mut self) -> bool {
            matches!(read_frame(&mut self.stream).await, Err(IpcError::Closed))
        }
    }

    fn start_of(shown: &Value) -> u64 {
        shown["timestamps"]["start"]
            .as_u64()
            .unwrap_or_else(|| panic!("no start in {shown}"))
    }

    fn end_of(shown: &Value) -> u64 {
        shown["timestamps"]["end"]
            .as_u64()
            .unwrap_or_else(|| panic!("no end in {shown}"))
    }

    fn length_of(track: &Track) -> u64 {
        track
            .duration
            .expect("the fake tracks have a length")
            .as_secs()
    }

    async fn state_becomes(app: &App, wanted: DiscordState) {
        let waiting = async {
            let mut events = app.subscribe();
            while app.discord() != wanted {
                let _ = events.recv().await;
            }
        };
        let waited = tokio::time::timeout(Duration::from_secs(120), waiting).await;
        assert!(
            waited.is_ok(),
            "Discord stands as {:?}, not {wanted:?}",
            app.discord()
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_song_is_shown_once_it_plays() {
        let mut fx = Fixture::new();
        fx.start();
        state_becomes(&fx.app, DiscordState::Waiting).await;
        // Nothing plays, so Discord is not even looked for.
        fx.nobody_calls_for(Duration::from_secs(60)).await;

        fx.play(0).await;
        let mut discord = fx.accept().await;
        let shown = discord.activity().await;
        let track = &fx.tracks[0];
        assert_eq!(shown["type"], 2);
        assert_eq!(shown["details"], track.title.as_str());
        assert_eq!(shown["state"], track.artist_line().as_str());
        assert!(shown.get("name").is_none());
        // The fake catalogue has no covers: the application's own
        // picture stands in, and the album is what it says.
        assert_eq!(
            shown["assets"],
            json!({ "large_image": "azmusic", "large_text": "Test Signals" })
        );
        assert_eq!(
            shown["buttons"],
            json!([{
                "label": "Listen on Fake Music",
                "url": format!("https://fake.example/track/{}", track.id.raw()),
            }])
        );
        // The bar runs from when the track began to when it ends.
        assert_eq!(end_of(&shown) - start_of(&shown), length_of(track));
        assert!(start_of(&shown).abs_diff(fx.now()) <= 2, "{shown}");
        state_becomes(&fx.app, DiscordState::Connected).await;

        // One message for it, not one for each event of the load.
        discord.hears_nothing_for(Duration::from_secs(20)).await;
    }

    #[tokio::test(start_paused = true)]
    async fn what_stands_is_said_again_every_25_seconds() {
        let mut fx = Fixture::new();
        fx.start();
        fx.play(0).await;
        let mut discord = fx.accept().await;
        let first = discord.activity().await;
        let said = Instant::now();

        for round in 1..=3 {
            let again = discord.activity().await;
            assert_eq!(said.elapsed(), REFRESH * round, "on the dot, each time");
            // Word for word: a start that moved would make the bar jump.
            assert_eq!(again, first);
        }

        // Paused, there is still something to say again.
        fx.tell(Command::Pause).await;
        let paused = discord.activity().await;
        assert!(paused.get("timestamps").is_none(), "{paused}");
        let said = Instant::now();
        assert_eq!(discord.activity().await, paused);
        assert_eq!(said.elapsed(), REFRESH);

        // Stopped, there is not.
        fx.tell(Command::Stop).await;
        assert_eq!(discord.activity().await, Value::Null);
        discord.hears_nothing_for(REFRESH * 3).await;
    }

    #[tokio::test(start_paused = true)]
    async fn pause_seek_speed_and_the_next_track_each_change_it() {
        let mut fx = Fixture::new();
        fx.start();
        fx.play(0).await;
        let mut discord = fx.accept().await;
        let playing = discord.activity().await;
        let length = length_of(&fx.tracks[0]);

        tokio::time::sleep(Duration::from_secs(5)).await;
        fx.tell(Command::Pause).await;
        let paused = discord.activity().await;
        assert!(paused.get("timestamps").is_none());
        assert_eq!(paused["details"], playing["details"]);

        // Ten seconds paused put the start, and the end, ten seconds on.
        tokio::time::sleep(Duration::from_secs(10)).await;
        fx.tell(Command::Play).await;
        let resumed = discord.activity().await;
        assert!(
            start_of(&resumed).abs_diff(start_of(&playing) + 10) <= 2,
            "{resumed} after {playing}"
        );
        assert_eq!(end_of(&resumed) - start_of(&resumed), length);

        // A seek moves the start back by as much.
        tokio::time::sleep(PACE_WINDOW).await;
        fx.tell(Command::Seek(Duration::from_secs(60))).await;
        let sought = discord.activity().await;
        let now = fx.now();
        assert!(
            start_of(&sought).abs_diff(now - 60) <= 2,
            "{sought} at {now}"
        );
        assert_eq!(end_of(&sought) - start_of(&sought), length);

        // Twice as fast, the whole of it takes half as long.
        fx.tell(Command::SetSpeed(2.0)).await;
        let fast = discord.activity().await;
        assert!(
            (end_of(&fast) - start_of(&fast)).abs_diff(length / 2) <= 1,
            "{fast}"
        );

        tokio::time::sleep(PACE_WINDOW).await;
        fx.tell(Command::Next).await;
        let next = discord.activity().await;
        assert_eq!(next["details"], fx.tracks[1].title.as_str());
        assert_eq!(next["assets"]["large_text"], "Lanterns");
    }

    #[tokio::test(start_paused = true)]
    async fn a_burst_of_changes_is_few_messages_and_ends_on_the_truth() {
        let mut fx = Fixture::new();
        fx.start();
        fx.play(0).await;
        let mut discord = fx.accept().await;
        let _first = discord.activity().await;
        let began = Instant::now();

        // Scrubbing: a seek every half second for half a minute, each
        // some way on from the last, ending a hundred seconds in.
        let scrubbing = Duration::from_secs(30);
        let scrub = async {
            for step in 0..60u64 {
                let to = Duration::from_secs(10 + (step * 7) % 150);
                fx.tell(Command::Seek(to)).await;
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            fx.tell(Command::Seek(Duration::from_secs(100))).await;
        };
        // Long enough after it for whatever was held back to have gone.
        let until = began + scrubbing + PACE_WINDOW + Duration::from_secs(2);
        let listen = async {
            let mut heard = Vec::new();
            while let Ok(shown) = tokio::time::timeout_at(until, discord.activity()).await {
                heard.push((began.elapsed(), shown));
            }
            heard
        };
        let ((), heard) = tokio::join!(scrub, listen);

        // Never more than a few in any twenty seconds, the one before
        // the burst included.
        let mut times = vec![Duration::ZERO];
        times.extend(heard.iter().map(|(at, _)| *at));
        for (index, at) in times.iter().enumerate() {
            let within = times[index..]
                .iter()
                .filter(|later| **later < *at + PACE_WINDOW)
                .count();
            assert!(
                within <= PACE_LIMIT,
                "{within} messages in twenty seconds: {times:?}"
            );
        }
        assert!(heard.len() >= 4, "it was kept up with: {times:?}");

        // And what stands in the end is where the scrubbing ended.
        let (_, last) = heard.last().expect("something was said");
        let ended = EPOCH + (began.duration_since(fx.started) + scrubbing).as_secs();
        assert!(
            start_of(last).abs_diff(ended - 100) <= 2,
            "{last}, where a start near {} was expected",
            ended - 100
        );
    }

    #[tokio::test(start_paused = true)]
    async fn stopping_clears_it_and_the_connection_is_kept() {
        let mut fx = Fixture::new();
        fx.start();
        fx.play(0).await;
        let mut discord = fx.accept().await;
        let _playing = discord.activity().await;

        fx.tell(Command::Stop).await;
        assert_eq!(discord.activity().await, Value::Null);
        state_becomes(&fx.app, DiscordState::Connected).await;

        // The same connection carries the next song.
        fx.play(2).await;
        let shown = discord.activity().await;
        assert_eq!(shown["details"], fx.tracks[2].title.as_str());
    }

    #[tokio::test(start_paused = true)]
    async fn quitting_clears_it_and_hangs_up() {
        let mut fx = Fixture::new();
        fx.start();
        fx.play(0).await;
        let mut discord = fx.accept().await;
        let _playing = discord.activity().await;

        // However the application comes to close, the binary asks this
        // once the window has gone.
        let presence = fx.presence.take().expect("started");
        let asked = Instant::now();
        let hears = async {
            assert_eq!(discord.activity().await, Value::Null);
            assert_eq!(discord.frame().await.opcode, OP_CLOSE);
            assert!(discord.gone().await);
            // And hangs up in answer, as Discord does.
            drop(discord);
        };
        tokio::join!(presence.shutdown(), hears);
        assert_eq!(asked.elapsed(), Duration::ZERO, "quitting did not wait");
    }

    #[tokio::test(start_paused = true)]
    async fn a_quit_asked_through_the_app_clears_it_at_once() {
        let mut fx = Fixture::new();
        fx.start();
        fx.play(0).await;
        let mut discord = fx.accept().await;
        let _playing = discord.activity().await;

        fx.tell(Command::Quit).await;
        assert_eq!(discord.activity().await, Value::Null);
        assert_eq!(discord.frame().await.opcode, OP_CLOSE);
        assert!(discord.gone().await);

        // The music may go on for a moment while the window closes:
        // nothing brings the song back.
        fx.tell(Command::Next).await;
        fx.nobody_calls_for(Duration::from_secs(120)).await;
        fx.presence.take().expect("started").shutdown().await;
    }

    #[tokio::test(start_paused = true)]
    async fn quitting_does_not_wait_for_a_discord_that_has_stopped_listening() {
        // A pipe that holds less than a goodbye, so the write of one
        // waits for the stand-in to read.
        let mut fx = Fixture::with(64, |settings| settings.discord.enabled = true);
        fx.start();
        fx.play(0).await;
        let mut discord = fx.accept().await;
        let _playing = discord.activity().await;

        // From here on Discord reads nothing.
        let asked = Instant::now();
        fx.presence.take().expect("started").shutdown().await;
        assert_eq!(
            asked.elapsed(),
            GOODBYE,
            "given up on after the time allowed"
        );
        drop(discord);
    }

    #[tokio::test(start_paused = true)]
    async fn a_discord_that_comes_back_is_found_again() {
        let mut fx = Fixture::new();
        fx.start();
        fx.play(0).await;
        let mut discord = fx.accept().await;
        let first = discord.activity().await;

        // Discord quits.
        fx.running.store(false, Ordering::SeqCst);
        drop(discord);
        state_becomes(&fx.app, DiscordState::Searching).await;

        // It is looked for now and then, for as long as it takes.
        fx.nobody_calls_for(RETRY * 6).await;
        assert_eq!(fx.app.discord(), DiscordState::Searching);

        // Discord starts again, and is told what plays without anything
        // having to change.
        fx.running.store(true, Ordering::SeqCst);
        let came_back = Instant::now();
        let mut discord = fx.accept().await;
        assert!(
            came_back.elapsed() <= RETRY,
            "found within one round of looking"
        );
        let again = discord.activity().await;
        assert_eq!(again["details"], first["details"]);
        state_becomes(&fx.app, DiscordState::Connected).await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_discord_that_is_not_running_is_looked_for_only_while_something_plays() {
        let mut fx = Fixture::new();
        fx.running.store(false, Ordering::SeqCst);
        fx.start();
        state_becomes(&fx.app, DiscordState::Waiting).await;
        fx.play(0).await;
        state_becomes(&fx.app, DiscordState::Searching).await;

        // Stopping the music stops the looking, even once Discord is
        // there.
        fx.tell(Command::Stop).await;
        state_becomes(&fx.app, DiscordState::Waiting).await;
        fx.running.store(true, Ordering::SeqCst);
        fx.nobody_calls_for(RETRY * 4).await;

        fx.play(1).await;
        let mut discord = fx.accept().await;
        let shown = discord.activity().await;
        assert_eq!(shown["details"], fx.tracks[1].title.as_str());
    }

    #[tokio::test(start_paused = true)]
    async fn nothing_is_sent_while_switched_off() {
        let mut fx = Fixture::with(64 * 1024, |_| {});
        fx.start();
        state_becomes(&fx.app, DiscordState::Off).await;
        fx.play(0).await;
        tokio::time::sleep(Duration::from_secs(5)).await;
        fx.tell(Command::Pause).await;
        fx.tell(Command::Play).await;
        fx.nobody_calls_for(Duration::from_secs(60)).await;
        assert_eq!(fx.app.discord(), DiscordState::Off);

        // Switched on, the song that is already playing appears.
        fx.change(|discord| discord.enabled = true).await;
        let mut discord = fx.accept().await;
        let shown = discord.activity().await;
        assert_eq!(shown["details"], fx.tracks[0].title.as_str());

        // Switched off, it is cleared and the connection closed, and
        // nothing more is sent whatever plays.
        fx.change(|discord| discord.enabled = false).await;
        assert_eq!(discord.activity().await, Value::Null);
        assert_eq!(discord.frame().await.opcode, OP_CLOSE);
        assert!(discord.gone().await);
        state_becomes(&fx.app, DiscordState::Off).await;
        fx.tell(Command::Next).await;
        fx.nobody_calls_for(Duration::from_secs(60)).await;
    }

    #[tokio::test(start_paused = true)]
    async fn hiding_takes_the_song_away_and_the_button_can_be_left_off() {
        let mut fx = Fixture::new();
        fx.start();
        fx.play(0).await;
        let mut discord = fx.accept().await;
        let shown = discord.activity().await;
        assert!(shown.get("buttons").is_some());

        fx.change(|discord| discord.show_buttons = false).await;
        let shown = discord.activity().await;
        assert!(shown.get("buttons").is_none(), "{shown}");

        fx.change(|discord| discord.hide_listening = true).await;
        assert_eq!(discord.activity().await, Value::Null);
        // Still connected, and still nothing as the music goes on.
        fx.tell(Command::Next).await;
        discord.hears_nothing_for(Duration::from_secs(60)).await;
        assert_eq!(fx.app.discord(), DiscordState::Connected);

        fx.change(|discord| discord.hide_listening = false).await;
        let shown = discord.activity().await;
        assert_eq!(shown["details"], fx.tracks[1].title.as_str());
    }

    #[tokio::test(start_paused = true)]
    async fn with_no_application_nothing_is_started() {
        let scratch = Scratch::new("no-id");
        let listener = UnixListener::bind(scratch.path().join("discord-ipc-0")).expect("binds");
        let (app, _engine, tracks) = azmusic(|settings| settings.discord.enabled = true);
        let options = Options {
            application_id: None,
            socket_dirs: vec![scratch.path().to_owned()],
            left_alone: None,
        };
        let presence = spawn(&Handle::current(), app.clone(), options);
        let play = Command::PlayTracks { tracks, start: 0 };
        app.dispatch(play).await.expect("plays");
        let called = tokio::time::timeout(Duration::from_secs(120), listener.accept()).await;
        assert!(called.is_err(), "nothing was to connect");
        match app.discord() {
            DiscordState::Unavailable(why) => {
                assert!(why.contains("Discord application"), "{why}");
            }
            other => panic!("expected it to be unavailable, got {other:?}"),
        }
        // Nothing to wait for.
        let asked = Instant::now();
        presence.shutdown().await;
        assert_eq!(asked.elapsed(), Duration::ZERO);

        // The same for an azmusic told to leave Discord alone, even with
        // an application to appear as.
        let options = Options {
            application_id: Some("42".to_owned()),
            socket_dirs: vec![scratch.path().to_owned()],
            left_alone: Some("Left to the first azmusic.".to_owned()),
        };
        let _presence = spawn(&Handle::current(), app.clone(), options);
        app.dispatch(Command::Next).await.expect("skips");
        let called = tokio::time::timeout(Duration::from_secs(120), listener.accept()).await;
        assert!(called.is_err(), "nothing was to connect");
        assert_eq!(
            app.discord(),
            DiscordState::Unavailable("Left to the first azmusic.".to_owned())
        );
    }

    #[tokio::test(start_paused = true)]
    async fn pings_are_answered_and_anything_odd_ends_the_conversation() {
        let mut fx = Fixture::new();
        fx.start();
        fx.play(0).await;
        let mut discord = fx.accept().await;
        let _playing = discord.activity().await;

        discord.say(OP_PING, &json!({ "n": 1 })).await;
        let pong = discord.frame().await;
        assert_eq!(
            (pong.opcode, pong.value()),
            (OP_PONG, Some(json!({ "n": 1 })))
        );

        // An event nobody asked for is let pass.
        let event = json!({ "cmd": "DISPATCH", "evt": "ACTIVITY_JOIN", "data": {} });
        discord.say(OP_FRAME, &event).await;
        discord.hears_nothing_for(Duration::from_secs(5)).await;
        assert_eq!(fx.app.discord(), DiscordState::Connected);

        // A frame that is not JSON is not Discord any more: azmusic
        // hangs up, and starts over a while later.
        let nonsense = Frame {
            opcode: OP_FRAME,
            payload: b"not json".to_vec(),
        };
        write_frame(&mut discord.stream, &nonsense)
            .await
            .expect("writes");
        assert!(discord.gone().await);
        state_becomes(&fx.app, DiscordState::Searching).await;
        let mut discord = fx.accept().await;
        let again = discord.activity().await;
        assert_eq!(again["details"], fx.tracks[0].title.as_str());

        // So is a frame too long to be one, and a kind of frame there
        // is not.
        let mut bytes = OP_FRAME.to_le_bytes().to_vec();
        bytes.extend_from_slice(&u32::MAX.to_le_bytes());
        discord.stream.write_all(&bytes).await.expect("writes");
        assert!(discord.gone().await);
        let mut discord = fx.accept().await;
        let _again = discord.activity().await;
        discord.say(17, &json!({})).await;
        assert!(discord.gone().await);

        // And Discord saying it is closing.
        let mut discord = fx.accept().await;
        let _again = discord.activity().await;
        discord
            .say(OP_CLOSE, &json!({ "code": 1000, "message": "bye" }))
            .await;
        assert!(discord.gone().await);
        state_becomes(&fx.app, DiscordState::Searching).await;
    }

    #[tokio::test(start_paused = true)]
    async fn what_discord_objects_to_is_shown_in_the_settings() {
        let mut fx = Fixture::new();
        fx.start();
        fx.play(0).await;
        let mut discord = fx.accept().await;
        // Read without the usual answer, and object instead.
        let frame = read_frame(&mut discord.stream).await.expect("reads");
        let command = frame.value().expect("is json");
        let objection = json!({
            "cmd": "SET_ACTIVITY",
            "evt": "ERROR",
            "data": { "code": 4000, "message": "child \"activity\" fails" },
            "nonce": command["nonce"],
        });
        discord.say(OP_FRAME, &objection).await;
        state_becomes(
            &fx.app,
            DiscordState::Failed(
                "Discord did not take what azmusic sent: child \"activity\" fails".to_owned(),
            ),
        )
        .await;

        // The next one it takes puts that right.
        fx.tell(Command::Pause).await;
        let _paused = discord.activity().await;
        state_becomes(&fx.app, DiscordState::Connected).await;
    }

    #[tokio::test(start_paused = true)]
    async fn an_application_discord_does_not_know_is_said_so() {
        let mut fx = Fixture::new();
        fx.start();
        fx.play(0).await;
        let mut stream = fx.calls.recv().await.expect("azmusic is running");
        let _hello = read_frame(&mut stream).await.expect("reads");
        let no = json!({ "code": 4000, "message": "Invalid Client ID" });
        write_frame(&mut stream, &Frame::json(OP_CLOSE, &no))
            .await
            .expect("writes");
        state_becomes(
            &fx.app,
            DiscordState::Failed(
                "Discord does not know the application azmusic appears as.".to_owned(),
            ),
        )
        .await;
        // Asked again later, not at once.
        let refused = Instant::now();
        let _stream = fx.calls.recv().await.expect("azmusic is running");
        assert_eq!(refused.elapsed(), RETRY);
    }

    /// The same task over a real socket, on the real clock: what the
    /// tests above cannot show, since their Discord is a pipe in memory.
    struct OverASocket {
        app: App,
        tracks: Vec<Track>,
        scratch: Scratch,
        listener: UnixListener,
        presence: Presence,
    }

    impl OverASocket {
        fn new(name: &str) -> Self {
            let (app, _engine, tracks) = azmusic(|settings| settings.discord.enabled = true);
            let scratch = Scratch::new(name);
            // A dead socket and a file are in the way of the real one.
            drop(UnixListener::bind(scratch.path().join("discord-ipc-0")).expect("binds"));
            std::fs::write(scratch.path().join("discord-ipc-1"), "").expect("writes");
            let listener = UnixListener::bind(scratch.path().join("discord-ipc-2")).expect("binds");
            let began = Instant::now();
            let setup = Setup {
                application_id: "42".to_owned(),
                dial: Dial::Sockets(vec![
                    scratch.path().join("missing"),
                    scratch.path().to_owned(),
                ]),
                pid: 7,
                clock: Arc::new(move || EPOCH * 1000 + millis(began.elapsed())),
                // Short, since these are waited out for real.
                settle: Duration::from_millis(20),
                retry: Duration::from_millis(100),
            };
            let presence = spawn_with(&Handle::current(), app.clone(), setup);
            Self {
                app,
                tracks,
                scratch,
                listener,
                presence,
            }
        }

        async fn accept(&self) -> Discord<UnixStream> {
            let (stream, _) = self.listener.accept().await.expect("accepts");
            Discord::greet(stream).await
        }

        async fn play(&self, start: usize) {
            let tracks = self.tracks.clone();
            let play = Command::PlayTracks { tracks, start };
            self.app.dispatch(play).await.expect("plays");
        }
    }

    #[tokio::test]
    async fn over_a_real_socket_from_the_first_song_to_quitting() {
        let fx = OverASocket::new("real");
        fx.play(1).await;
        let mut discord = fx.accept().await;
        let shown = discord.activity().await;
        assert_eq!(shown["details"], fx.tracks[1].title.as_str());
        assert_eq!(shown["type"], 2);
        state_becomes(&fx.app, DiscordState::Connected).await;

        fx.app.dispatch(Command::Pause).await.expect("pauses");
        let paused = discord.activity().await;
        assert!(paused.get("timestamps").is_none(), "{paused}");

        fx.app.dispatch(Command::Stop).await.expect("stops");
        assert_eq!(discord.activity().await, Value::Null);

        fx.play(0).await;
        let shown = discord.activity().await;
        assert_eq!(shown["details"], fx.tracks[0].title.as_str());

        let asked = std::time::Instant::now();
        let hears = async {
            assert_eq!(discord.activity().await, Value::Null);
            assert_eq!(discord.frame().await.opcode, OP_CLOSE);
            // The end, and not a connection that broke.
            assert!(discord.gone().await);
            drop(discord);
        };
        tokio::join!(fx.presence.shutdown(), hears);
        assert!(
            asked.elapsed() < Duration::from_millis(200),
            "quitting did not wait"
        );
    }

    #[tokio::test]
    async fn over_a_real_socket_a_discord_that_restarts_is_found_again() {
        let mut fx = OverASocket::new("real-again");
        fx.play(0).await;
        let mut discord = fx.accept().await;
        let first = discord.activity().await;

        // Discord quits: its end closes and its socket goes.
        let path = fx.scratch.path().join("discord-ipc-2");
        drop(discord);
        drop(fx.listener);
        std::fs::remove_file(&path).expect("removes the socket");
        state_becomes(&fx.app, DiscordState::Searching).await;
        tokio::time::sleep(Duration::from_millis(350)).await;
        assert_eq!(fx.app.discord(), DiscordState::Searching);

        // It starts again, on another of its sockets as it happens.
        fx.listener = UnixListener::bind(fx.scratch.path().join("discord-ipc-5")).expect("binds");
        let mut discord = fx.accept().await;
        let again = discord.activity().await;
        assert_eq!(again["details"], first["details"]);
        state_becomes(&fx.app, DiscordState::Connected).await;

        let hears = async {
            assert_eq!(discord.activity().await, Value::Null);
            assert_eq!(discord.frame().await.opcode, OP_CLOSE);
            assert!(discord.gone().await);
        };
        tokio::join!(fx.presence.shutdown(), hears);
    }

    #[test]
    fn the_command_is_as_discord_documents_it() {
        let clear = set_activity(9999, None, 3);
        assert_eq!(
            clear,
            json!({
                "cmd": "SET_ACTIVITY",
                "args": { "pid": 9999, "activity": null },
                "nonce": "azmusic-9999-3",
            })
        );
        assert_ne!(clear["nonce"], set_activity(9999, None, 4)["nonce"]);
    }
}
