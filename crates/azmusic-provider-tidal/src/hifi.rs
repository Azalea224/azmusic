// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Playing through TIDAL Hi-Fi.
//!
//! [TIDAL Hi-Fi](https://github.com/Mastermindzh/tidal-hifi) is a free
//! program for Linux that shows Tidal's own web player in a window of its
//! own. The user signs in there, on Tidal's page, and Tidal's player
//! fetches, unlocks and plays the music as it does in a browser. From
//! version 9 on it can be told, over HTTP on this computer, to play a
//! track by its id. So azmusic leaves the playing to it: this file says
//! what to play and when to pause, and looks how far it has got. azmusic
//! never touches the audio.
//!
//! It is to azmusic what yt-dlp is: a program the user installs and
//! updates, which azmusic finds, says when it is missing, and runs when
//! there is something to play ([`installed`]). Unlike yt-dlp it has a
//! window, and stays open.
//!
//! Nothing else is said to it. Its port is open to every program on the
//! computer, so no token and nothing about the account ever goes there.
//!
//! # What it tells, and what has to be made of it
//!
//! Read in its source (version 9.1.0, December 2026):
//!
//! - It writes down twice a second what the page shows, and answers with
//!   that. So an answer is up to half a second old ([`LAG`]), and says
//!   where the track is in whole seconds. While one track makes way for
//!   the next it may write nothing down for three seconds.
//! - It says yes to everything at once and tries afterwards. Whether a
//!   track has begun is only seen by looking. It gives up by itself after
//!   ten seconds and tells nobody.
//! - It does not say that a track has ended: Tidal's player goes on to
//!   the next one of the album by itself. So the end is worked out
//!   ([`Clock`]) and the page paused just before it: about a second too
//!   soon, and never two, rather than a moment too late.
//! - Asked for the track it already has, it presses the button in that
//!   track's row, which goes on from where it was. Such a track is wound
//!   back instead.
//! - The volume is set on whatever sounds at the moment and not in the
//!   page, which may set its own again when a track begins.
//!
//! None of this has been tried against the real program: there was no
//! Tidal account to sign in with. The tests play a stand-in written from
//! the same source.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use azmusic_provider::{
    PlayerSession, ProviderError, Requirement, RequirementState, Result, SessionCommand,
    SessionEvent,
};
use reqwest::Method;
use serde_json::Value;
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;

use crate::http;

mod installed;

use installed::Installed;
pub use installed::PlayerPlaces;

/// Where TIDAL Hi-Fi answers unless its settings say otherwise.
pub const PLAYER_ADDRESS: &str = "http://127.0.0.1:47836";

/// How long one request may take. This is a program on this computer.
const REQUEST_TIME: Duration = Duration::from_secs(2);
/// How long an idle connection is kept. TIDAL Hi-Fi closes one after five
/// seconds, and a request must not be sent into one it is closing.
const IDLE_TIME: Duration = Duration::from_secs(3);
/// The most one answer may weigh. The longest one asked for is its
/// description of itself, some tens of kilobytes.
const MOST_ANSWER: usize = 1024 * 1024;

// The times below are in seconds of the music, see `Hifi::second`.

/// How old an answer can be, with a little to spare.
const LAG: f64 = 0.6;
/// The time between two looks at what plays.
const LOOK: f64 = 0.25;
/// The same while a track is to begin. Each look then sets the volume
/// first, and until one does the track may be far too loud.
const LOOK_BEGINNING: f64 = 0.1;
/// The same while the track is paused: the user may press play there.
const LOOK_PAUSED: f64 = 1.0;
/// The same while it has been started and does not answer yet.
const LOOK_STARTING: f64 = 0.5;
/// How long TIDAL Hi-Fi tries to play what it was asked for. Then it is
/// asked once more: a page that was still loading heard nothing.
const TO_GIVE_UP: f64 = 10.5;
/// How long a track has to begin, both times taken together.
const TO_BEGIN: f64 = 17.0;
/// How long one has when TIDAL Hi-Fi is to be started first, and to load
/// Tidal's page.
const TO_START: f64 = 45.0;
/// How often it is asked for the track until then. It answers before the
/// page hears anything, and what the page does not hear is lost.
const ASK_AGAIN: f64 = 5.0;
/// How long the page may have the track and not play it before it is told
/// to: asked for it twice, it plays it and pauses it again.
const TO_PLAY: f64 = 2.0;
/// How long after a track has begun its volume is looked after.
const TO_LEVEL: f64 = 5.0;
/// How often in a row it may fail to answer before it counts as closed.
const MOST_MISSED: u32 = 4;
/// How often it is told again to play or pause when it does not.
const MOST_REPEATED: u32 = 2;

/// How to get it: what the notice says, and the end of what a song says
/// when it is not there.
const GET_IT: &str = "Install TIDAL Hi-Fi, version 9 or newer: from the AUR (tidal-hifi-bin), from \
     Flathub (com.mastermindzh.tidal-hifi) or from https://github.com/Mastermindzh/tidal-hifi. \
     Then open it once and sign in to Tidal there. azmusic uses the one it finds, starts it when \
     you play something from Tidal, and does not download it.";
/// Said when it is running and then no longer answers.
const CLOSED: &str = "TIDAL Hi-Fi, which plays Tidal's music for azmusic, was closed";
/// Said when it was started and never answered.
const NOT_ANSWERING: &str = "TIDAL Hi-Fi was started and does not answer. If its window is there, \
     switch on Web API in its settings, under API. If not, start it yourself to see what is wrong";
/// Said when it does not know what it was told.
const NOT_ABLE: &str = "this TIDAL Hi-Fi does not let itself be told what to play: that takes \
     version 9 or newer, with Playback control switched on in its settings, under API";
/// Said when a track does not begin.
const NOT_BEGUN: &str = "TIDAL Hi-Fi did not play it. Its window may say why: someone has to be \
     signed in to Tidal there";
/// Said when it plays half a minute of a longer track.
const ONLY_PREVIEW: &str = "TIDAL Hi-Fi has only a preview of it. Sign in there to a Tidal account \
     with a subscription";

/// TIDAL Hi-Fi, wherever it answers.
#[derive(Debug, Clone)]
pub(crate) struct Hifi {
    /// Its address, without a slash at the end.
    address: String,
    /// `None` when the system's TLS cannot be set up, which the client
    /// wants although nothing here uses it.
    http: Option<reqwest::Client>,
    /// Where it is looked for when it is to be started.
    places: PlayerPlaces,
    /// How long a second of the music takes. A second, but in a test.
    second: Duration,
    /// How many sessions there have been: each is numbered by it.
    sessions: Arc<AtomicU64>,
    /// Held while the page is told something, so that an older session's
    /// word never falls between two of a newer one's.
    turn: Arc<tokio::sync::Mutex<Turn>>,
}

/// Whose turn it is to say what plays.
#[derive(Debug, Default)]
struct Turn {
    /// The number of the session that asked for its track last.
    session: u64,
    /// The id of the track that last began, and what the page calls it.
    last: Option<(String, String)>,
    /// When TIDAL Hi-Fi was started, until it answers.
    started: Option<Instant>,
}

impl Hifi {
    /// The TIDAL Hi-Fi that answers at `address`, or once it is started
    /// from one of `places`.
    pub(crate) fn new(address: &str, places: PlayerPlaces) -> Self {
        let address = address.trim().trim_end_matches('/');
        Self {
            address: if address.contains("://") {
                address.to_owned()
            } else {
                format!("http://{address}")
            },
            // No proxy: it is on this computer whatever the environment
            // says about the web. And no redirect: it gives none.
            http: reqwest::Client::builder()
                .no_proxy()
                .timeout(REQUEST_TIME)
                .connect_timeout(REQUEST_TIME)
                .pool_idle_timeout(IDLE_TIME)
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .ok(),
            places,
            second: Duration::from_secs(1),
            sessions: Arc::default(),
            turn: Arc::default(),
        }
    }

    /// Makes the music's seconds pass at another pace, for a test.
    #[cfg(test)]
    pub(crate) fn with_second(mut self, second: Duration) -> Self {
        self.second = second;
        self
    }

    /// One request: the status and the body of what came back. `None`
    /// when nothing answers.
    async fn ask(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
    ) -> Option<(u16, Vec<u8>)> {
        let mut url = url::Url::parse(&format!("{}{path}", self.address)).ok()?;
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        let request = self.http.as_ref()?.request(method, url);
        let response = request.send().await.ok()?;
        let status = response.status().as_u16();
        let body = http::read(response, MOST_ANSWER).await.ok()?;
        Some((status, body))
    }

    /// What the page shows. `None` when nothing answers.
    async fn page(&self) -> Result<Option<Page>> {
        let Some((status, body)) = self.ask(Method::GET, "/current", &[]).await else {
            return Ok(None);
        };
        match Page::read(&body) {
            Some(page) if status == 200 => Ok(Some(page)),
            _ => Err(ProviderError::Other(format!(
                "what answers at {} is not TIDAL Hi-Fi",
                self.address
            ))),
        }
    }

    /// Whether it is to answer on this computer.
    fn is_here(&self) -> bool {
        url::Url::parse(&self.address).is_ok_and(|address| match address.host() {
            Some(url::Host::Ipv4(address)) => address.is_loopback() || address.is_unspecified(),
            Some(url::Host::Ipv6(address)) => address.is_loopback() || address.is_unspecified(),
            Some(url::Host::Domain(name)) => name == "localhost",
            None => false,
        })
    }

    /// The one that can be started, if it is to answer on this computer.
    fn installed(&self) -> Option<Installed> {
        self.is_here().then(|| self.places.find()).flatten()
    }

    /// What is wrong when nothing answers and there is none to start, and
    /// what to do about it.
    fn absent(&self) -> (RequirementState, String) {
        if self.is_here() {
            (RequirementState::Missing, GET_IT.to_owned())
        } else {
            let advice = format!(
                "Nothing answers at {}, where azmusic was told that TIDAL Hi-Fi is. Start it there.",
                self.address
            );
            (RequirementState::Broken, advice)
        }
    }

    /// Starts it, unless that was done a moment ago.
    async fn start(&self) -> Result<()> {
        let mut turn = self.turn.lock().await;
        let starting = turn
            .started
            .is_some_and(|at| at.elapsed() < self.second.mul_f64(TO_START));
        if starting {
            return Ok(());
        }
        let missing = || {
            ProviderError::Other(format!(
                "TIDAL Hi-Fi is missing, and azmusic needs it to play Tidal's music. {}",
                self.absent().1
            ))
        };
        let installed = self.installed().ok_or_else(missing)?;
        installed.start().map_err(|error| {
            ProviderError::Other(format!("TIDAL Hi-Fi could not be started: {error}"))
        })?;
        tracing::info!(from = %installed.location.display(), "started TIDAL Hi-Fi");
        turn.started = Some(Instant::now());
        Ok(())
    }

    /// Whether it is there and can play what it is told.
    pub(crate) async fn requirement(&self) -> Requirement {
        let installed = self.installed();
        let requirement = Requirement {
            name: "TIDAL Hi-Fi".to_owned(),
            purpose: "Plays Tidal's music".to_owned(),
            state: RequirementState::Ok,
            version: None,
            location: installed.map(|installed| installed.location),
            note: None,
            advice: String::new(),
        };
        // How it describes itself, which costs it nothing.
        let Some((_, body)) = self.ask(Method::GET, "/swagger.json", &[]).await else {
            if requirement.location.is_some() {
                let idle =
                    "It is not running. azmusic starts it when you play something from Tidal.";
                return Requirement {
                    note: Some(idle.to_owned()),
                    ..requirement
                };
            }
            let (state, advice) = self.absent();
            return Requirement {
                state,
                advice,
                ..requirement
            };
        };
        let described = serde_json::from_slice(&body).unwrap_or(Value::Null);
        let is_it = described["info"]["title"]
            .as_str()
            .is_some_and(|title| title.to_ascii_lowercase().contains("tidal hi-fi"));
        if !is_it {
            return Requirement {
                state: RequirementState::Broken,
                advice: format!(
                    "Something else answers at {}, where TIDAL Hi-Fi should. Close that, or give \
                     TIDAL Hi-Fi another port in its settings, under API, and tell azmusic: \
                     azmusic --help says how.",
                    self.address
                ),
                ..requirement
            };
        }
        let requirement = Requirement {
            version: described["info"]["version"]
                .as_str()
                .filter(|version| !version.is_empty() && version.len() < 32)
                .map(str::to_owned),
            ..requirement
        };
        // Asked for something it cannot play, one that would play a
        // track says so, and plays nothing.
        let probe = self.ask(Method::POST, "/player/play/nothing/0", &[]);
        if probe.await.is_some_and(|(status, _)| status == 400) {
            return requirement;
        }
        let (state, advice) = if described["paths"]["/player/play/{type}/{id}"].is_object() {
            (
                RequirementState::Broken,
                "Switch on Playback control in TIDAL Hi-Fi's settings, under API, and start it \
                 again.",
            )
        } else {
            (
                RequirementState::TooOld,
                "Update TIDAL Hi-Fi to version 9 or newer. An older one cannot be told which \
                 track to play.",
            )
        };
        Requirement {
            state,
            advice: advice.to_owned(),
            ..requirement
        }
    }

    /// Begins a session for the track with this id. `length` is how long
    /// azmusic takes the track to be. Nothing is said to TIDAL Hi-Fi until
    /// the session is told to play.
    pub(crate) fn session(&self, track: &str, length: Option<Duration>) -> Box<dyn PlayerSession> {
        let number = self.sessions.fetch_add(1, Ordering::Relaxed) + 1;
        let (orders, taken) = mpsc::unbounded_channel();
        let (reports, events) = mpsc::unbounded_channel();
        let driver = Driver {
            hifi: self.clone(),
            number,
            track: track.to_owned(),
            supposed: length.map(|length| length.as_secs_f64()),
            reports,
            began: Instant::now(),
            stage: Stage::Waiting,
            playing: false,
            heeded: true,
            repeated: 0,
            told: 0.0,
            asked: false,
            ask_again: None,
            looked: 0.0,
            answered: false,
            missed: 0,
            title: String::new(),
            length: 0.0,
            position: None,
            start_at: None,
            was_there: false,
            jumped: f64::NEG_INFINITY,
            gain: 1.0,
            level_until: 0.0,
            clock: Clock::default(),
        };
        tokio::spawn(driver.run(taken));
        Box::new(Session {
            orders,
            events: tokio::sync::Mutex::new(events),
        })
    }
}

/// What the page shows, as TIDAL Hi-Fi last wrote it down.
#[derive(Debug, Clone, Default, PartialEq)]
struct Page {
    /// Which track it has: see [`Page::has`].
    track: String,
    title: String,
    playing: bool,
    /// Where in the track it is, in whole seconds.
    position: f64,
    /// How long the track is, in whole seconds. 0 when it does not say.
    length: f64,
    /// How loud it plays, as a factor.
    volume: Option<f64>,
}

impl Page {
    /// Reads an answer. `None` for one that says nothing of a player.
    fn read(body: &[u8]) -> Option<Self> {
        let said: Value = serde_json::from_slice(body).ok()?;
        let text = |name: &str| said[name].as_str().unwrap_or_default().to_owned();
        let number = |name: &str| {
            said[name]
                .as_f64()
                .filter(|number| number.is_finite() && *number >= 0.0)
        };
        Some(Self {
            playing: said["status"].as_str()? == "playing",
            track: match &said["trackId"] {
                Value::Number(id) => id.to_string(),
                _ => text("trackId"),
            },
            title: text("title"),
            position: number("currentInSeconds").unwrap_or(0.0),
            length: number("durationInSeconds").unwrap_or(0.0),
            volume: number("volume"),
        })
    }

    /// Whether this is the track `id`. TIDAL Hi-Fi gives the digits out
    /// of the link on the title, where the album's may come before the
    /// track's, or without a link the address of the page, which ends in
    /// the track's.
    fn has(&self, id: &str) -> bool {
        let address = self.track.split(['?', '#']).next().unwrap_or_default();
        address.trim_end_matches('/').ends_with(id)
    }

    /// Whether this is the track `id` by the link on the title. The
    /// page's address may be that of a track nobody has played.
    fn surely_has(&self, id: &str) -> bool {
        self.has(id) && self.track.bytes().all(|byte| byte.is_ascii_digit())
    }
}

/// Works out when a track ends, from looks that see where it is in whole
/// seconds and a moment late.
///
/// What it keeps is the latest time the track can be shown not to have
/// begun before. Counted from there the end comes too soon if anything,
/// and every second seen to change can bring it closer to the truth. A
/// track that stood still for a while began later, as far as this goes:
/// but not in its last seconds, where it is what is written down that
/// stands still, because the next track is on its way.
#[derive(Debug, Default)]
struct Clock {
    /// The last look: when it was made and the second it saw.
    last: Option<(f64, f64)>,
    /// The track began no earlier than this.
    began: Option<f64>,
}

impl Clock {
    /// Forgets everything: the track was paused, or jumped.
    fn reset(&mut self) {
        *self = Self::default();
    }

    /// Takes in what a look made at `at` saw while the track played,
    /// which is `length` seconds long or, for all that is known, 0.
    fn seen(&mut self, at: f64, second: f64, length: f64) {
        let began = match self.last {
            Some((_, other)) if second == other && about_to_end(second, length) => return,
            // Written down since the last look, and by then it was past
            // the last second and had not reached this one: it is
            // rounded, and written down every half second.
            Some((before, other)) if second == other + 1.0 => before - second,
            // Written down since the last look, however far it came.
            Some((before, other)) if second != other => before - second - 0.5,
            // Written down half a second ago at most.
            _ => at - second - 1.0,
        };
        self.began = Some(match self.began {
            Some(known) if second <= at - known + 1.0 => known.max(began),
            // Further than it can have come: it has jumped ahead.
            _ => began,
        });
        self.last = Some((at, second));
    }

    /// The earliest a track of this length can end, once it is about to.
    fn end(&self, length: f64) -> Option<f64> {
        let (_, second) = self.last?;
        // The length is rounded too. What is left over is for the pause
        // to get there.
        about_to_end(second, length).then_some(self.began? + length - 0.6)
    }
}

/// Whether a track that was seen in this second is in its last ones.
fn about_to_end(second: f64, length: f64) -> bool {
    length > 0.0 && second + 2.5 > length
}

/// One thing the core wants done, and where to say how that went.
type Order = (SessionCommand, oneshot::Sender<Result<()>>);

/// The core's end of a track played in TIDAL Hi-Fi. The other end is a
/// task of its own ([`Driver`]), which does one thing at a time.
struct Session {
    orders: mpsc::UnboundedSender<Order>,
    events: tokio::sync::Mutex<mpsc::UnboundedReceiver<SessionEvent>>,
}

#[async_trait]
impl PlayerSession for Session {
    async fn command(&self, command: SessionCommand) -> Result<()> {
        let (done, outcome) = oneshot::channel();
        if self.orders.send((command, done)).is_err() {
            // Stopped before: there is nothing left to steer.
            return Ok(());
        }
        outcome.await.unwrap_or(Ok(()))
    }

    async fn next_event(&self) -> SessionEvent {
        match self.events.lock().await.recv().await {
            Some(event) => event,
            None => std::future::pending().await,
        }
    }
}

/// How far a session is with its track.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Stage {
    /// TIDAL Hi-Fi has not been asked for the track, or has something
    /// else since, chosen there while this was paused.
    Waiting,
    /// It was asked, or is being started, and does not play it yet. It
    /// has until `until`.
    Beginning { until: f64 },
    /// It has the track, playing or paused.
    Open,
    /// The track ended or failed, or a newer session took over.
    Over,
}

/// Plays one track in TIDAL Hi-Fi.
struct Driver {
    hifi: Hifi,
    /// Which session this is: see [`Turn`].
    number: u64,
    /// The track's id, digits only.
    track: String,
    /// How long azmusic takes the track to be.
    supposed: Option<f64>,
    reports: mpsc::UnboundedSender<SessionEvent>,
    /// When this session began: what every time below counts from.
    began: Instant,
    stage: Stage,
    /// Whether the track plays or is to play, as the core was last told
    /// or has last asked.
    playing: bool,
    /// Whether the page has been seen to do as it was last told, and how
    /// often it has been told again since it was not.
    heeded: bool,
    repeated: u32,
    /// When it was last told to play or pause.
    told: f64,
    /// Whether it was asked for the track, and when it is to be asked
    /// again if it has done nothing by then.
    asked: bool,
    ask_again: Option<f64>,
    /// When it was last looked at, whether it has ever answered, and how
    /// many looks have failed since.
    looked: f64,
    answered: bool,
    missed: u32,
    /// What the page calls the track.
    title: String,
    /// How long the page says the track is; 0 until it does.
    length: f64,
    /// Where the track is, as the core was last told.
    position: Option<f64>,
    /// Where the track is to be once it has begun.
    start_at: Option<f64>,
    /// Whether the page may have had the track before it was asked for,
    /// and goes on with it from where it was.
    was_there: bool,
    /// When it was last told to jump.
    jumped: f64,
    /// How loud it is to play, as a factor.
    gain: f64,
    level_until: f64,
    clock: Clock,
}

impl Driver {
    /// Carries out what the core wants and watches the page in between,
    /// until the session is stopped or dropped.
    async fn run(mut self, mut orders: mpsc::UnboundedReceiver<Order>) {
        loop {
            let look = self.next_look();
            let look = async {
                match look {
                    Some(at) => tokio::time::sleep_until(at).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                biased;
                order = orders.recv() => {
                    let stop = matches!(order, None | Some((SessionCommand::Stop, _)));
                    let (command, done) = match order {
                        Some((command, done)) => (command, Some(done)),
                        None => (SessionCommand::Stop, None),
                    };
                    let outcome = self.carry_out(command).await;
                    if let Some(done) = done {
                        // Whoever asked may have stopped waiting.
                        let _ = done.send(outcome);
                    }
                    if stop {
                        break;
                    }
                }
                () = look => self.look().await,
            }
        }
        self.stop_a_late_start().await;
    }

    /// The time since the session began, in seconds of the music.
    fn now(&self) -> f64 {
        self.began.elapsed().as_secs_f64() / self.hifi.second.as_secs_f64()
    }

    fn tell(&self, event: SessionEvent) {
        // The core may have let go of the session.
        let _ = self.reports.send(event);
    }

    /// When the page is to be looked at next, if at all.
    fn next_look(&self) -> Option<Instant> {
        let at = match self.stage {
            Stage::Waiting | Stage::Over => return None,
            Stage::Beginning { .. } if !self.answered => self.looked + LOOK_STARTING,
            Stage::Beginning { .. } => self.looked + LOOK_BEGINNING,
            Stage::Open if !self.playing => self.looked + LOOK_PAUSED,
            Stage::Open => {
                let end = self.clock.end(self.length).unwrap_or(f64::INFINITY);
                end.min(self.looked + LOOK)
            }
        };
        Some(self.began + self.hifi.second.mul_f64(at.max(0.0)))
    }

    /// Whether a newer session has asked for its track since this one did.
    async fn is_past(&self) -> bool {
        self.hifi.turn.lock().await.session != self.number
    }

    /// Tells TIDAL Hi-Fi something, unless a newer session has taken
    /// over: then this one is over, and says nothing.
    async fn say(&mut self, method: Method, path: &str, query: &[(&str, String)]) -> Result<()> {
        let turn = self.hifi.turn.clone();
        let turn = turn.lock().await;
        if turn.session != self.number {
            self.stage = Stage::Over;
            return Ok(());
        }
        let answer = self.hifi.ask(method, path, query).await;
        match answer.map(|(status, _)| status) {
            Some(200..=299) => Ok(()),
            None => Err(ProviderError::Other(CLOSED.to_owned())),
            Some(404) => Err(ProviderError::Other(NOT_ABLE.to_owned())),
            Some(status) => Err(ProviderError::Incompatible(format!(
                "TIDAL Hi-Fi answered with status {status}"
            ))),
        }
    }

    /// Asks for the track.
    async fn say_track(&mut self) -> Result<()> {
        self.told = self.now();
        self.asked = true;
        let path = format!("/player/play/track/{}", self.track);
        self.say(Method::POST, &path, &[]).await
    }

    async fn say_play(&mut self) -> Result<()> {
        self.told = self.now();
        self.say(Method::POST, "/player/play", &[]).await
    }

    async fn say_pause(&mut self) -> Result<()> {
        self.told = self.now();
        self.say(Method::POST, "/player/pause", &[]).await
    }

    async fn say_volume(&mut self) -> Result<()> {
        let volume = [("volume", format!("{:.4}", self.gain))];
        self.say(Method::PUT, "/player/volume", &volume).await
    }

    async fn say_jump(&mut self, to: f64) -> Result<()> {
        self.clock.reset();
        self.jumped = self.now();
        let seconds = [("seconds", format!("{to:.3}"))];
        self.say(Method::PUT, "/player/seek/absolute", &seconds)
            .await
    }

    async fn carry_out(&mut self, command: SessionCommand) -> Result<()> {
        match command {
            SessionCommand::Play => self.play().await,
            SessionCommand::Pause => self.pause().await,
            SessionCommand::Seek(to) => self.seek(to.as_secs_f64()).await,
            SessionCommand::SetVolume(volume) => {
                // The page takes a plain factor. azmusic's engine plays
                // at the cube of its volume, which is closer to how loud
                // things seem; this is to be as loud.
                self.gain = f64::from(volume.clamp(0.0, 1.0)).powi(3);
                match self.stage {
                    // Said once it answers, see `look`.
                    Stage::Beginning { .. } if !self.answered => Ok(()),
                    Stage::Beginning { .. } | Stage::Open => self.say_volume().await,
                    Stage::Waiting | Stage::Over => Ok(()),
                }
            }
            SessionCommand::Stop => {
                if matches!(self.stage, Stage::Beginning { .. } | Stage::Open) {
                    // It may have been closed, which is as good.
                    let _ = self.say_pause().await;
                }
                Ok(())
            }
        }
    }

    async fn play(&mut self) -> Result<()> {
        match self.stage {
            Stage::Waiting => self.open().await,
            Stage::Beginning { .. } => {
                self.playing = true;
                self.tell(SessionEvent::Buffering);
                Ok(())
            }
            Stage::Open => {
                self.say_play().await?;
                self.turned(true, false);
                Ok(())
            }
            Stage::Over => Ok(()),
        }
    }

    async fn pause(&mut self) -> Result<()> {
        match self.stage {
            Stage::Open => {
                self.say_pause().await?;
                self.turned(false, false);
            }
            // Paused as soon as it has begun.
            Stage::Waiting | Stage::Beginning { .. } => {
                self.playing = false;
                self.tell(SessionEvent::Paused);
            }
            Stage::Over => {}
        }
        Ok(())
    }

    async fn seek(&mut self, to: f64) -> Result<()> {
        // At the very end the page would go on to another track at once.
        let near_the_end = self.length > 0.0 && to + 1.0 >= self.length;
        let to = if near_the_end {
            (self.length - 1.0).max(0.0)
        } else {
            to
        };
        match self.stage {
            Stage::Open if near_the_end && self.playing => {
                self.finish().await;
                return Ok(());
            }
            Stage::Open => self.say_jump(to).await?,
            Stage::Waiting | Stage::Beginning { .. } => self.start_at = Some(to),
            Stage::Over => return Ok(()),
        }
        self.moved(to);
        Ok(())
    }

    /// Asks TIDAL Hi-Fi for the track, or starts it. From here on it is
    /// this session's turn.
    async fn open(&mut self) -> Result<()> {
        let last = {
            let mut turn = self.hifi.turn.lock().await;
            turn.session = self.number.max(turn.session);
            turn.last.clone()
        };
        let time = match self.hifi.page().await? {
            Some(page) => {
                self.ask_for_it(&page, last).await?;
                TO_BEGIN
            }
            None => {
                self.hifi.start().await?;
                // It may come up with what it had when it was closed.
                self.was_there = true;
                self.ask_again = Some(self.now());
                TO_START
            }
        };
        if self.stage == Stage::Over {
            return Ok(());
        }
        self.playing = true;
        self.missed = 0;
        self.looked = self.now();
        self.stage = Stage::Beginning {
            until: self.looked + time,
        };
        self.tell(SessionEvent::Buffering);
        Ok(())
    }

    /// Asks a TIDAL Hi-Fi that runs, and shows `page`, for the track.
    /// `last` is the one that played there last, and what it is called.
    async fn ask_for_it(&mut self, page: &Page, last: Option<(String, String)>) -> Result<()> {
        self.answers().await;
        if page.playing {
            // The user's own choice, there: it would sound until the
            // track begins, and look as if it were the track.
            self.say_pause().await?;
        }
        self.was_there = page.has(&self.track);
        // By its name too: without a link the page's address may be this
        // track's and what it plays another.
        let surely = page.surely_has(&self.track)
            || self.was_there
                && last.is_some_and(|(id, title)| id == self.track && title == page.title);
        if surely && page.length > 0.0 {
            self.say_jump(self.start_at.unwrap_or(0.0)).await?;
            self.say_play().await?;
            self.was_there = false;
            self.start_at = None;
            self.asked = true;
        } else {
            self.say_track().await?;
        }
        self.ask_again = Some(self.now() + TO_GIVE_UP);
        tracing::debug!(track = self.track, "asked TIDAL Hi-Fi to play");
        Ok(())
    }

    /// It has answered: it runs, whoever started it.
    async fn answers(&mut self) {
        self.missed = 0;
        if !self.answered {
            self.answered = true;
            self.hifi.turn.lock().await.started = None;
        }
    }

    /// Looks at the page, and takes in what has changed.
    async fn look(&mut self) {
        let at = self.now();
        self.looked = at;
        if self.clock.end(self.length).is_some_and(|end| at >= end) {
            return self.finish().await;
        }
        if self.is_past().await {
            self.stage = Stage::Over;
            return;
        }
        if self.answered && matches!(self.stage, Stage::Beginning { .. }) {
            // Said over and over, since it only reaches what sounds: the
            // track would begin at whatever volume the page has.
            let _ = self.say_volume().await;
        }
        match self.hifi.page().await {
            Ok(Some(page)) => {
                self.answers().await;
                match self.stage {
                    Stage::Beginning { until } => self.see_it_begin(&page, at, until).await,
                    Stage::Open => self.see_it_go_on(&page, at).await,
                    Stage::Waiting | Stage::Over => {}
                }
            }
            Ok(None) => self.see_nothing(at, ProviderError::Other(CLOSED.to_owned())),
            Err(error) => self.see_nothing(at, error),
        }
    }

    /// Nothing answers, or nothing that can be read. `error` says so.
    fn see_nothing(&mut self, at: f64, error: ProviderError) {
        self.missed += 1;
        match self.stage {
            // It is still being started.
            Stage::Beginning { until } if !self.answered => {
                if at >= until {
                    self.fail(ProviderError::Other(NOT_ANSWERING.to_owned()));
                }
            }
            _ if self.missed < MOST_MISSED => {}
            _ if self.playing => self.fail(error),
            // Closed while this was paused, which is nothing to complain
            // of. Asked to play, this begins again where it was.
            _ => self.leave(),
        }
    }

    async fn see_it_begin(&mut self, page: &Page, at: f64, until: f64) {
        if !page.playing || !page.has(&self.track) || at < self.told + LAG {
            return self.see_it_wait(page, at, until).await;
        }
        tracing::debug!(track = self.track, "TIDAL Hi-Fi has begun");
        self.stage = Stage::Open;
        self.title = page.title.clone();
        if !self.title.is_empty() {
            let last = (self.track.clone(), self.title.clone());
            self.hifi.turn.lock().await.last = Some(last);
        }
        self.level_until = at + TO_LEVEL;
        self.heeded = true;
        // Where it is to begin, if that is not where it does.
        let left_off = self.was_there && page.position > 3.0;
        if let Some(from) = self.start_at.take().or(left_off.then_some(0.0)) {
            let _ = self.say_jump(from).await;
        }
        if self.playing {
            self.tell(SessionEvent::Playing);
        } else {
            // Paused while it was on its way.
            let _ = self.say_pause().await;
            self.heeded = false;
            self.repeated = 0;
        }
        self.see_it_go_on(page, at).await;
    }

    /// The page does not play the track yet.
    async fn see_it_wait(&mut self, page: &Page, at: f64, until: f64) {
        if at >= until {
            tracing::info!(
                track = self.track,
                playing = page.playing,
                shows_a_track = !page.title.is_empty(),
                "TIDAL Hi-Fi did not play what it was asked for"
            );
            // Whatever does play is not what was asked for.
            let _ = self.say_pause().await;
            self.fail(ProviderError::Other(NOT_BEGUN.to_owned()));
        } else if self.asked && !page.playing && page.surely_has(&self.track) {
            if at >= self.told + TO_PLAY {
                let _ = self.say_play().await;
            }
        } else if self.ask_again.is_some_and(|when| at >= when) {
            self.ask_again = Some(at + ASK_AGAIN);
            if let Err(error) = self.say_track().await {
                self.fail(error);
            }
        }
    }

    async fn see_it_go_on(&mut self, page: &Page, at: f64) {
        if self.title.is_empty() {
            self.title = page.title.clone();
        }
        // By its title as well: without a link the page's address says
        // nothing of what it plays.
        let another =
            !page.title.is_empty() && page.title != self.title && !page.surely_has(&self.track);
        if another {
            return self.see_it_leave(page).await;
        }
        if page.length > 0.0 && page.length != self.length {
            if page.length <= 31.0 && self.supposed.is_some_and(|long| long > page.length + 15.0) {
                let _ = self.say_pause().await;
                return self.fail(ProviderError::Unplayable(ONLY_PREVIEW.to_owned()));
            }
            self.length = page.length;
            self.tell(SessionEvent::Duration(Duration::from_secs_f64(page.length)));
        }
        if at < self.level_until
            && page
                .volume
                .is_some_and(|now| (now - self.gain).abs() > 0.02)
        {
            let _ = self.say_volume().await;
        }
        if at >= self.told + LAG {
            self.see_whether_it_plays(page.playing).await;
        }
        if at < self.jumped + LAG {
            // Still where it was before it was told to jump.
            return;
        }
        // Played over from the beginning, as the page can be set to.
        if self.playing
            && self.length > 0.0
            && page.position < 3.0
            && self
                .position
                .is_some_and(|last| last + 3.0 > self.length && last > page.position + 3.0)
        {
            return self.finish().await;
        }
        if page.playing && self.playing {
            self.clock.seen(at, page.position, self.length);
        }
        if self.position != Some(page.position) {
            self.moved(page.position);
        }
    }

    /// Whether the page does as it was told, and if it did whether
    /// someone has pressed a button there since, or a media key that
    /// reached it.
    async fn see_whether_it_plays(&mut self, playing: bool) {
        if playing == self.playing {
            self.heeded = true;
        } else if self.heeded || self.repeated >= MOST_REPEATED {
            self.turned(playing, true);
        } else {
            self.repeated += 1;
            let _ = match self.playing {
                true => self.say_play().await,
                false => self.say_pause().await,
            };
        }
    }

    /// The page has another track than this one.
    async fn see_it_leave(&mut self, page: &Page) {
        if !self.playing {
            // Chosen there by the user while this was paused, and theirs
            // to hear.
            return self.leave();
        }
        // It has ended after all, or the user pressed next, there or on
        // the keyboard. What comes next is azmusic's to say.
        tracing::debug!(track = self.track, "TIDAL Hi-Fi went on to another track");
        if page.playing {
            let _ = self.say_pause().await;
        }
        self.end();
    }

    /// Leaves TIDAL Hi-Fi alone while this is paused. Asked to play, this
    /// begins again where it was.
    fn leave(&mut self) {
        self.start_at = self.position;
        self.stage = Stage::Waiting;
        self.answered = false;
        self.asked = false;
        self.missed = 0;
        self.clock.reset();
    }

    /// The track plays or is paused from now on. `heeded` says whether
    /// that was seen, or only asked for.
    fn turned(&mut self, playing: bool, heeded: bool) {
        self.playing = playing;
        self.heeded = heeded;
        self.repeated = 0;
        self.clock.reset();
        self.tell(if playing {
            SessionEvent::Playing
        } else {
            SessionEvent::Paused
        });
    }

    fn moved(&mut self, to: f64) {
        self.position = Some(to);
        self.tell(SessionEvent::Position(Duration::from_secs_f64(to)));
    }

    /// The track has played to its end, or as near as can be told.
    async fn finish(&mut self) {
        let _ = self.say_pause().await;
        self.end();
    }

    fn end(&mut self) {
        if self.stage != Stage::Over {
            self.stage = Stage::Over;
            self.tell(SessionEvent::Finished);
        }
    }

    fn fail(&mut self, error: ProviderError) {
        if self.stage != Stage::Over {
            self.stage = Stage::Over;
            self.tell(SessionEvent::Failed(error));
        }
    }

    /// Stops a track that was let go of before it had begun and begins
    /// all the same: nobody would be left to stop it.
    async fn stop_a_late_start(&mut self) {
        let Stage::Beginning { until } = self.stage else {
            return;
        };
        let mut paused = None;
        while self.asked && self.now() < until {
            tokio::time::sleep(self.hifi.second.mul_f64(LOOK)).await;
            if self.is_past().await {
                return;
            }
            let Ok(Some(page)) = self.hifi.page().await else {
                return;
            };
            if page.playing && page.has(&self.track) {
                paused = Some(self.now());
                let _ = self.say_pause().await;
            } else if paused.is_some_and(|paused| self.now() > paused + 2.0 * LAG) {
                return;
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
