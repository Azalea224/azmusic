// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The engine that makes sound: libmpv.
//!
//! mpv does the streaming, decoding and output. This module translates the
//! [`AudioEngine`] commands into mpv commands and properties, and mpv's
//! events into [`AudioEvent`]s. See `docs/src/adr/0004-audio-engine.md` for
//! why mpv.
//!
//! A stream with a sign-in is not mpv's to fetch: mpv is handed an address
//! of the [`Relay`] in its place, and never a secret header.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use azmusic_provider::{StreamDescriptor, is_plain_header};
use libmpv2::events::{Event, PropertyData};
use libmpv2::{Format, Mpv, mpv_end_file_reason, mpv_error};
use tokio::runtime::Handle;
use tokio::sync::broadcast;

use crate::pieces::address_of;
use crate::relay::{Relay, Ticket};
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

/// How long mpv may take to let go of all it has open. It takes a few
/// milliseconds, even when a server has stopped answering, but whoever
/// loads a stream waits for it, and the core does so with its state
/// locked. What mpv cannot break off is looking up a host's name.
const LET_GO_LIMIT: Duration = Duration::from_secs(1);

/// What mpv keeps of a broadcast: [`AHEAD_OF_A_BROADCAST`] read ahead
/// and [`BEHIND_A_BROADCAST`] of what was played. Left to itself it keeps
/// 150 MiB and 50 MiB, and gives the first to the second when nothing is
/// read ahead, as of a station that sends no faster than it plays: a
/// broadcast left on then holds 200 MiB for good, to go back in a
/// stream nobody can seek in.
const AHEAD_OF_A_BROADCAST: i64 = 8 << 20;
const BEHIND_A_BROADCAST: i64 = 1 << 20;

/// Messages the engine sends its own event thread by way of mpv, so that
/// they arrive in order among mpv's events: what mpv reports between the
/// two is the engine clearing up, and no stream's.
const CLEARING: &str = "azmusic-clearing";
const CLEARED: &str = "azmusic-cleared";

/// Another such message, with the number of a load: the next stream that
/// mpv begins is that load's. mpv names none in what it says of a stream.
const LOADING: &str = "azmusic-loading";

/// How to set mpv up.
#[derive(Debug, Clone, Default)]
pub struct MpvOptions {
    /// mpv's `--ao` value. `None` lets mpv pick the system's output;
    /// `Some("null")` plays in real time without making a sound, which is
    /// what tests use.
    pub audio_output: Option<String>,
    /// Where streams that carry a sign-in are fetched, which mpv may not
    /// do itself. It must have its drivers for the network and for time
    /// on. With none, such a stream is refused.
    pub runtime: Option<Handle>,
}

/// A stream in mpv's playlist behind the one that is playing.
struct Queued {
    url: String,
    /// The number mpv gave the playlist entry, which no other entry has.
    id: i64,
    /// Its way through the relay, if it goes by that.
    ticket: Option<Arc<Ticket>>,
}

/// How mpv asks for what it opens. These are options of the whole of mpv
/// and not of one file.
#[derive(Clone, PartialEq, Eq)]
struct Manner {
    /// The headers the stream came with. Of a stream that goes by the
    /// relay mpv is told none of them, yet two of those that differ in
    /// them count as different: that is more careful than it has to be,
    /// and costs a short gap where one service's song follows another's.
    headers: BTreeMap<String, String>,
    /// The relay, for a stream that goes by it.
    relay: Option<String>,
}

impl std::fmt::Debug for Queued {
    /// Leaves out the address, which may hold a sign-in.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Queued")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for Manner {
    /// Names the headers and never prints their values.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Manner")
            .field("headers", &self.headers.keys())
            .field("relayed", &self.relay.is_some())
            .finish()
    }
}

/// What mpv was told of the streams it has.
#[derive(Default)]
struct Told {
    /// How it asks for what it opens now. `None` before the first stream,
    /// and when telling it went wrong halfway.
    manner: Option<Manner>,
    /// The playlist entry of the last stream in pieces mpv was handed,
    /// while mpv may still be fetching it: the one loaded, the one queued,
    /// or one taken back that it was already reading ahead of time. mpv
    /// numbers its entries upwards and never uses a number twice.
    ///
    /// mpv opens each part when it gets to it, in the manner that is set
    /// at that moment, so while this is here no other may be set, nor the
    /// same again: setting it takes several commands, and a part opened
    /// between two goes out without some of the headers.
    in_pieces: Option<i64>,
    /// The way through the relay of the stream that is loaded.
    loaded: Option<Arc<Ticket>>,
    /// The same of the last stream that was queued and taken back. mpv
    /// goes on reading that one ahead of time until it opens another, and
    /// the core hands the very same back a moment later more often than
    /// not.
    taken_back: Option<Arc<Ticket>>,
    /// Until when that one is kept though nothing is loaded.
    kept_until: Option<Instant>,
    /// How many streams mpv was told to load, which is the number of the
    /// last.
    loads: u64,
}

/// How long that is after a stop. Asked for the next track, the core stops
/// the engine first and then loads the very stream that was queued.
const KEPT_AFTER_A_STOP: Duration = Duration::from_secs(2);

/// In place of an entry's number while that is not known: no entry is
/// ever later than this one.
const UNKNOWN_ENTRY: i64 = i64::MAX;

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
    /// Held for the whole of a load. Whoever needs `queued` too takes that
    /// first.
    told: Arc<Mutex<Told>>,
    /// Fetches the streams mpv may not. `None` with no runtime to do it
    /// on.
    relay: Option<Relay>,
    /// The proxy mpv asks when left to itself, which is empty for the one
    /// the environment names.
    own_proxy: String,
    /// What mpv keeps of a stream when left to itself, and whether it is
    /// at the moment told to keep less, as for a broadcast.
    keeps: Keeps,
    for_a_broadcast: AtomicBool,
    thread: Mutex<Option<JoinHandle<()>>>,
    /// The output mpv was told to use, if it was told.
    asked_output: Option<String>,
}

/// How much mpv keeps of a stream by itself, in bytes: read ahead, and
/// of what was played. `None` where it would not say.
#[derive(Debug, Clone, Copy)]
struct Keeps {
    ahead: Option<i64>,
    behind: Option<i64>,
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
        Self::with_relay(options, options.runtime.clone().map(Relay::new))
    }

    fn with_relay(options: &MpvOptions, relay: Option<Relay>) -> Result<Self, AudioError> {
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

        let keeps = Keeps {
            ahead: mpv.get_property::<i64>("demuxer-max-bytes").ok(),
            behind: mpv.get_property::<i64>("demuxer-max-back-bytes").ok(),
        };

        let mpv = Arc::new(mpv);
        let (events, _) = broadcast::channel(256);
        let loaded = Arc::new(AtomicBool::new(false));
        let stopping = Arc::new(AtomicBool::new(false));
        let queued = Arc::new(Mutex::new(None));
        let told = Arc::new(Mutex::new(Told::default()));
        let own_proxy = mpv.get_property::<String>("http-proxy").unwrap_or_default();

        let thread = std::thread::Builder::new()
            .name("azmusic-mpv".into())
            .spawn({
                let (mpv, events) = (Arc::clone(&mpv), events.clone());
                let (loaded, stopping) = (Arc::clone(&loaded), Arc::clone(&stopping));
                let (queued, told) = (Arc::clone(&queued), Arc::clone(&told));
                move || event_loop(&mpv, &events, &loaded, &stopping, &queued, &told)
            })
            .map_err(|error| AudioError::Device(error.to_string()))?;

        Ok(Self {
            mpv,
            events,
            loaded,
            stopping,
            queued,
            told,
            relay,
            own_proxy,
            keeps,
            for_a_broadcast: AtomicBool::new(false),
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

    /// The number mpv gave an entry of its playlist.
    fn entry_id(&self, index: i64) -> Option<i64> {
        self.mpv
            .get_property::<i64>(&format!("playlist/{index}/id"))
            .ok()
    }

    /// A stream's way through the relay, for one that needs it.
    ///
    /// A file on this computer is nobody's to sign in to: mpv opens it
    /// itself whatever it came with, and is told of no secret.
    fn ticket_for(&self, stream: &StreamDescriptor) -> Result<Option<Arc<Ticket>>, AudioError> {
        let is_a_file = stream.pieces.is_none()
            && (stream.url.starts_with('/') || stream.url.starts_with("file:"));
        if is_a_file || !stream.needs_care() {
            return Ok(None);
        }
        let relay = self.relay.as_ref().ok_or_else(|| {
            AudioError::Stream("it needs a sign-in, which this player cannot keep safe".into())
        })?;
        relay.stand_in(stream).map(Some)
    }

    /// Whether another stream's parts would be asked for in this manner,
    /// should it be set now. Forgets the stream in pieces if mpv turns out
    /// to be done with it.
    fn would_mix(&self, told: &mut Told, manner: &Manner) -> bool {
        if told.manner.as_ref() == Some(manner) {
            return false;
        }
        if let Some(entry) = told.in_pieces {
            if !self.is_past(entry) {
                return true;
            }
            told.in_pieces = None;
        }
        false
    }

    /// Whether the loaded stream is a playlist whose parts mpv opens as it
    /// gets to them, as HLS is. mpv 0.42 opens each in the manner that is
    /// set at that moment, so a stream asked for otherwise and set up
    /// behind it, or in its place, had its own headers go out with them:
    /// one service's to another's server. `None` while mpv does not know
    /// yet what the stream is.
    ///
    /// One that is only read ahead of time does not count, since mpv does
    /// not say what that is. Nothing secret can go out with it, mpv being
    /// told of none, and nobody has heard any of it.
    fn is_opened_as_it_plays(&self) -> Option<bool> {
        let text = |name: &str| self.mpv.get_property::<String>(name);
        // The second is for one mpv has yet to begin with.
        let address = text("path").or_else(|_| text("playlist/0/filename"));
        let is_on_the_web = address
            .is_ok_and(|address| address.starts_with("http://") || address.starts_with("https://"));
        if !is_on_the_web {
            return Some(false);
        }
        let format = text("file-format").ok()?;
        Some(format.contains("hls") || format.contains("dash"))
    }

    /// Whether mpv has opened an entry later than this one, and so has
    /// closed this one: before it opens a file it closes the one it was on
    /// and whatever else it had opened ahead of time, and it opens nothing
    /// ahead that is not behind the file it is on.
    fn is_past(&self, entry: i64) -> bool {
        let playing = || {
            let at = self.mpv.get_property::<i64>("playlist-playing-pos").ok()?;
            self.entry_id(at)
        };
        let Some(on) = playing().filter(|on| *on > entry) else {
            return false;
        };
        // The format is known only once the file is open. mpv being on
        // the same entry before and after says it is that entry's.
        self.mpv.get_property::<String>("file-format").is_ok() && playing() == Some(on)
    }

    /// Tells mpv how much to keep of the stream it is about to open: little
    /// of a broadcast, and of anything else what it keeps by itself. An
    /// mpv that does not take one of these keeps what it kept, which is
    /// no fault. And one that would not say what it keeps by itself is
    /// not told to keep less of a broadcast either: there would be
    /// nothing to put back for the songs after it.
    fn keep_as_for(&self, stream: &StreamDescriptor) {
        if self.for_a_broadcast.swap(stream.live, Ordering::AcqRel) == stream.live {
            return;
        }
        let for_this = |of_a_broadcast: i64, by_itself: Option<i64>| {
            by_itself.map(|by_itself| {
                if stream.live {
                    of_a_broadcast
                } else {
                    by_itself
                }
            })
        };
        if let Some(ahead) = for_this(AHEAD_OF_A_BROADCAST, self.keeps.ahead) {
            let _ = self.mpv.set_property("demuxer-max-bytes", ahead);
        }
        if let Some(behind) = for_this(BEHIND_A_BROADCAST, self.keeps.behind) {
            let _ = self.mpv.set_property("demuxer-max-back-bytes", behind);
        }
        let _ = self.mpv.set_property("demuxer-donate-buffer", !stream.live);
    }

    /// Has mpv close everything it has open, what it reads ahead of time
    /// included, and waits until it has, for [`LET_GO_LIMIT`] at most.
    fn let_go(&self) -> Result<(), AudioError> {
        let stream_error = |error: libmpv2::Error| AudioError::Stream(describe(&error));
        self.mpv.command("stop", &[]).map_err(stream_error)?;
        let deadline = Instant::now() + LET_GO_LIMIT;
        self.wait_until_closed(deadline)?;
        // Stopping leaves alone what mpv opened ahead of time. It lets go
        // of that when it opens something else, so it is given something
        // with nothing in it.
        self.mpv
            .command("script-message", &[CLEARING])
            .map_err(stream_error)?;
        let closed = self
            .mpv
            .command("loadfile", &["memory://", "replace"])
            .map_err(stream_error)
            .and_then(|()| self.wait_until_closed(deadline));
        self.mpv
            .command("script-message", &[CLEARED])
            .map_err(stream_error)?;
        closed
    }

    /// Waits until mpv has nothing loaded and nothing to load.
    fn wait_until_closed(&self, deadline: Instant) -> Result<(), AudioError> {
        loop {
            // mpv calls itself idle as soon as it is told to stop, and has
            // no path once the file is closed.
            let idle = self.mpv.get_property::<bool>("idle-active");
            if idle.unwrap_or(false) && self.mpv.get_property::<String>("path").is_err() {
                return Ok(());
            }
            if Instant::now() > deadline {
                return Err(AudioError::Stream(
                    "the stream before could not be closed".into(),
                ));
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Has the next file mpv opens asked for in this manner, and holds to
    /// it if the stream is in pieces. Ask [`Self::would_mix`] first.
    fn use_manner(
        &self,
        told: &mut Told,
        manner: Manner,
        stream: &StreamDescriptor,
    ) -> Result<(), libmpv2::Error> {
        // What is set already is left be: mpv may open a part at any
        // moment.
        if told.manner.as_ref() != Some(&manner) {
            told.manner = None;
            self.set_manner(&manner)?;
            told.manner = Some(manner);
        }
        if stream.pieces.is_some() {
            told.in_pieces = Some(UNKNOWN_ENTRY);
        }
        Ok(())
    }

    /// Has mpv load this in place of all it has, and the event thread know
    /// the stream for this load's.
    ///
    /// What mpv was told to load before and has yet to begin is waited for.
    /// It takes a few milliseconds, and begun between the two commands it
    /// would go by this load's number: its failure would be this one's.
    fn load_file(&self, told: &mut Told, address: &str) -> Result<(), libmpv2::Error> {
        let at = |name: &str| self.mpv.get_property::<i64>(name).unwrap_or(-1);
        let deadline = Instant::now() + LET_GO_LIMIT;
        while at("playlist-playing-pos") != at("playlist-pos") && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        told.loads += 1;
        self.mpv
            .command("script-message", &[LOADING, &told.loads.to_string()])?;
        self.mpv.command("loadfile", &[address, "replace"])
    }

    /// Notes which playlist entry a stream in pieces became.
    fn note_entry(&self, told: &mut Told, stream: &StreamDescriptor, entry: Option<i64>) {
        if stream.pieces.is_some() {
            told.in_pieces = Some(entry.unwrap_or(UNKNOWN_ENTRY));
        }
    }

    /// Makes the next file mpv opens send this stream's headers, and no
    /// other stream's, by way of the proxy that is right for it.
    ///
    /// These are mpv's global options, read when a file is opened. mpv
    /// has options for one playlist entry too, but opening an entry ahead
    /// of time does not use them. A stream in pieces has a file opened
    /// for each: see `Told::in_pieces`.
    fn set_manner(&self, manner: &Manner) -> Result<(), libmpv2::Error> {
        self.mpv
            .command("change-list", &["http-header-fields", "clr", ""])?;
        self.mpv.set_property("user-agent", String::new())?;
        self.mpv.set_property("referrer", String::new())?;
        // The relay is on 127.0.0.1, and mpv would ask the system's proxy
        // even for that. Named as the proxy itself it is asked directly.
        let proxy = manner.relay.as_ref().unwrap_or(&self.own_proxy);
        self.mpv.set_property("http-proxy", proxy.clone())?;
        if manner.relay.is_some() {
            return Ok(());
        }
        for (name, value) in &manner.headers {
            // Only a file on this computer gets here with a secret one.
            if !is_plain_header(name) {
                continue;
            }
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
fn lock<T>(guarded: &Mutex<T>) -> MutexGuard<'_, T> {
    guarded
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What mpv is to open for a stream, and how it is to ask for it.
fn way_to(
    stream: &StreamDescriptor,
    ticket: Option<&Arc<Ticket>>,
) -> Result<(String, Manner), AudioError> {
    let opened = ticket.map_or(stream, |ticket| ticket.stand_in());
    let manner = Manner {
        headers: stream.headers.clone(),
        relay: ticket.map(|ticket| ticket.proxy().to_owned()),
    };
    Ok((address_of(opened)?.into_owned(), manner))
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
        // Ends what the relay has under way, or mpv might wait for it.
        *self.queued() = None;
        let mut told = lock(&self.told);
        (told.loaded, told.taken_back) = (None, None);
    }
}

impl AudioEngine for MpvEngine {
    fn load(&self, stream: &StreamDescriptor, autoplay: bool) -> Result<(), AudioError> {
        let stream_error = |error: libmpv2::Error| AudioError::Stream(describe(&error));

        // Judged as it stands, before anything stands in for it, and
        // before what is loaded is touched.
        address_of(stream)?;
        let ticket = self.ticket_for(stream)?;
        let (address, manner) = way_to(stream, ticket.as_ref())?;

        // Replacing the file empties mpv's playlist, the queued stream
        // with it.
        //
        // Its ticket is kept until mpv has the new one: they may be the
        // same, with mpv already reading it ahead of time.
        let _queued = self.queued().take();
        let mut told = lock(&self.told);
        let differs = told.manner.as_ref() != Some(&manner);
        if self.would_mix(&mut told, &manner)
            || (differs && self.is_opened_as_it_plays() == Some(true))
        {
            self.loaded.store(false, Ordering::Release);
            self.let_go()?;
            told.in_pieces = None;
        }
        // It applies to the next file opened, so set it first.
        self.use_manner(&mut told, manner, stream)
            .map_err(stream_error)?;
        self.keep_as_for(stream);
        self.mpv
            .set_property("pause", !autoplay)
            .map_err(stream_error)?;
        self.load_file(&mut told, &address).map_err(stream_error)?;
        self.note_entry(&mut told, stream, self.entry_id(0));
        // mpv is done with whatever it had.
        told.loaded = ticket;
        (told.taken_back, told.kept_until) = (None, None);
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
        // Stopping empties mpv's playlist. What mpv reads ahead of time it
        // goes on reading.
        let had = self.queued().take();
        // Held from before mpv is idle, or the event thread could let go
        // of what is to be kept.
        let mut told = lock(&self.told);
        if let Some(ticket) = had.and_then(|had| had.ticket) {
            told.taken_back = Some(ticket);
        }
        told.kept_until = Some(Instant::now() + KEPT_AFTER_A_STOP);
        self.mpv
            .command("stop", &[])
            .map_err(|error| AudioError::Stream(describe(&error)))?;
        told.loaded = None;
        Ok(())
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
        // Held throughout, so the event thread, which says when mpv moved
        // on, sees the playlist and the note of it change together.
        let mut queued = self.queued();
        let mut had = queued.take();
        // Takes out everything but the file mpv is on: the stream queued
        // before, and the files already played.
        self.mpv
            .command("playlist-clear", &[])
            .map_err(stream_error)?;
        if let Some(had) = had.take_if(|had| self.entry_id(0) == Some(had.id)) {
            // Too late: the loaded stream ended a moment ago and mpv is
            // on the queued one, which the event thread has yet to say.
            // It still must, so the note stays, and nothing can be put
            // behind a stream the caller does not know is playing.
            *queued = Some(had);
            return Err(AudioError::Stream(
                "the stream before had already ended".into(),
            ));
        }
        let mut told = lock(&self.told);
        if let Some(ticket) = had.and_then(|had| had.ticket) {
            told.taken_back = Some(ticket);
        }
        let Some(stream) = stream else {
            return Ok(());
        };
        self.require_loaded()?;
        // How much mpv keeps of a stream is set for all it has open, so a
        // broadcast cannot be behind a song, nor anything behind one.
        if stream.live || self.for_a_broadcast.load(Ordering::Acquire) {
            return Err(AudioError::Stream(
                "a broadcast is loaded by itself, and nothing behind one".into(),
            ));
        }
        address_of(stream)?;
        let ticket = self.ticket_for(stream)?;
        let (address, manner) = way_to(stream, ticket.as_ref())?;
        let differs = told.manner.as_ref() != Some(&manner);
        if self.would_mix(&mut told, &manner)
            || (differs && self.is_opened_as_it_plays() != Some(false))
        {
            return Err(AudioError::Stream(
                "it is asked for otherwise than the parts of the stream before it".into(),
            ));
        }
        // The loaded stream is open and stays as it was opened; this is
        // for the one mpv opens next.
        self.use_manner(&mut told, manner, stream)
            .map_err(stream_error)?;
        self.mpv
            .command("loadfile", &[&address, "append"])
            .map_err(stream_error)?;
        let entry = self.entry_id(1);
        self.note_entry(&mut told, stream, entry);
        // With nothing current, the loaded stream ended before the new
        // one was behind it, and mpv will not go on to it.
        let playing = self
            .mpv
            .get_property::<i64>("playlist-pos")
            .is_ok_and(|at| at >= 0);
        match entry {
            Some(id) if playing => {
                *queued = Some(Queued {
                    url: stream.url.clone(),
                    id,
                    ticket,
                });
                told.taken_back = None;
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
    /// The number of the last load heard of.
    announced: u64,
    /// The number of the load that the stream mpv is on, or was on last,
    /// came with. One queued behind another came with that one's.
    load: u64,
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
    told: &Mutex<Told>,
) {
    let mut tracker = Tracker {
        idle: true,
        reported: Some(EngineState::Idle),
        ..Tracker::default()
    };
    let mut clearing = false;

    while !stopping.load(Ordering::Acquire) {
        if !loaded.load(Ordering::Acquire) {
            let_tickets_go(mpv, told);
        }
        let Some(event) = mpv.wait_event(EVENT_WAIT_SECONDS) else {
            continue;
        };
        match event {
            Ok(Event::ClientMessage(words)) => match words.as_slice() {
                [CLEARING] => clearing = true,
                [CLEARED] => clearing = false,
                [LOADING, number] => {
                    tracker.announced = number.parse().unwrap_or(tracker.announced);
                }
                _ => {}
            },
            // See `MpvEngine::let_go`.
            Ok(Event::StartFile | Event::EndFile(_)) | Err(_) if clearing => {}
            Ok(Event::StartFile) => {
                tracker.idle = false;
                tracker.started = false;
                tracker.position_bucket = None;
                tracker.load = tracker.announced;
                // Every stream that is loaded is said to be buffering
                // before anything else is said of it, also when that was
                // the last thing said of the stream before: mpv may leave
                // out the idle moment between two loads, and the core
                // takes an end or a failure for the earlier stream's
                // until it has heard a state of the new one. A stream
                // mpv went on to by itself has been announced already.
                if !tracker.length_owed {
                    tracker.reported = None;
                }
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
                    let mut queued = lock(queued);
                    let mut next = queued.take();
                    if let Some(next) = &mut next {
                        // With `queued` still held: a load that comes now
                        // waits for it, and its ticket is the last word.
                        lock(told).loaded = next.ticket.take();
                    }
                    next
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
                        note_the_end(tracker.load, loaded, told);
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
                // A stream mpv went on to by itself and could not open
                // will never say its length: the load after it is one to
                // announce like any other.
                tracker.length_owed = false;
                // After a file that failed mpv goes on to the next in its
                // playlist. A stream that broke must stop playback, not
                // skip to the one queued behind it.
                //
                // With `queued` still held: a load that comes now waits for
                // it, and would be what is stopped. One that came before
                // took what was queued.
                let mut queued = lock(queued);
                if queued.take().is_some() {
                    let _ = mpv.command("stop", &[]);
                }
                drop(queued);
                note_the_end(tracker.load, loaded, told);
                emit(events, AudioEvent::Failed(failure(&error)));
            }
        }
        if !clearing {
            tracker.report(events);
        }
    }
}

/// Notes that nothing is loaded any more, unless the stream that ended or
/// failed is of an earlier load than the last: another was loaded before
/// this thread got to the end of that one.
///
/// mpv is not asked. It answers nothing until it has played out the sound it
/// holds, close to half a second, and whoever waits to hear of the end may
/// have the next song to look for.
///
/// The lock is the one a load holds until it is noted, so none is half done
/// here. A load may keep this waiting for as long as [`LET_GO_LIMIT`], and
/// never waits for this thread itself.
fn note_the_end(load: u64, loaded: &AtomicBool, told: &Mutex<Told>) {
    let told = lock(told);
    if load == told.loads {
        loaded.store(false, Ordering::Release);
    }
}

/// Gives back the tickets of streams that ended by themselves, and a while
/// after a stop the one that was kept, so that nothing is listened on for a
/// player that plays nothing.
///
/// Whether mpv has nothing loaded is asked with the lock held that a load
/// holds from before it takes a ticket until mpv has the stream. Asked
/// without it, a stream loaded just now could lose its own.
fn let_tickets_go(mpv: &Mpv, told: &Mutex<Told>) {
    // Whoever holds it is loading something. There is a next time.
    let Ok(mut told) = told.try_lock() else {
        return;
    };
    if told.loaded.is_none() && told.taken_back.is_none() {
        return;
    }
    let is_idle = mpv.get_property::<bool>("idle-active").unwrap_or(false)
        && mpv.get_property::<String>("path").is_err();
    let is_kept = told.kept_until.is_some_and(|until| Instant::now() < until);
    if is_idle && !is_kept {
        (told.loaded, told.taken_back) = (None, None);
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
mod relayed;

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::mpsc;

    use azmusic_provider::{StreamPiece, StreamPieces};

    use super::*;
    use crate::stand_in::{HOME, RUNTIME, Reply, StandIn, head_of};

    /// A quiet 440 Hz tone as a WAV file, deleted on drop.
    pub(super) struct Tone(pub(super) PathBuf);

    impl Tone {
        /// One second of it.
        fn new(name: &str) -> Self {
            Self::lasting(name, 1)
        }

        pub(super) fn lasting(name: &str, seconds: u32) -> Self {
            const RATE: u32 = 8000;
            let samples: Vec<u8> = (0..RATE * seconds)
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

        pub(super) fn stream(&self) -> StreamDescriptor {
            StreamDescriptor::from_url(self.0.to_string_lossy())
        }
    }

    impl Drop for Tone {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    pub(super) fn silent_engine() -> MpvEngine {
        MpvEngine::new(&MpvOptions {
            audio_output: Some("null".into()),
            runtime: Some(RUNTIME.handle().clone()),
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

    /// Collects events until `done` says so, failing after twenty seconds.
    pub(super) fn collect_until(
        events: &mut broadcast::Receiver<AudioEvent>,
        done: impl Fn(&AudioEvent) -> bool,
    ) -> Vec<AudioEvent> {
        let deadline = Instant::now() + Duration::from_secs(20);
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
        // Of a file with less left than mpv's output holds, some 0.4 s, mpv
        // says the end as it is told to play, and that it plays only if it
        // gets to it before.
        let tone = Tone::lasting("paused", 2);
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

    /// The core takes an end or a failure for the stream before's until
    /// it has heard a state of the new one, so each load must be
    /// announced, one straight after a failure included.
    #[test]
    fn every_load_is_announced_before_its_failure() {
        let engine = silent_engine();
        let mut events = engine.subscribe();
        let missing = Path::new("/nonexistent/azmusic-test.wav");
        let stream = StreamDescriptor::from_url(missing.to_string_lossy());

        for round in 0..8 {
            engine.load(&stream, true).unwrap();
            let seen = collect_until(&mut events, |e| matches!(e, AudioEvent::Failed(_)));
            assert!(
                seen.contains(&AudioEvent::State(EngineState::Buffering)),
                "round {round}: {seen:?}"
            );
        }
    }

    /// What signed addresses are full of: valid percent-escapes, and the
    /// characters mpv's own lists are cut at. The escapes are in capitals
    /// because an mpv that fetches with libcurl writes those in a path so.
    /// There is no `%` without two hex digits behind it, which no valid
    /// address has: an mpv that fetches with FFmpeg makes `%25` of it.
    const AWKWARD: &str = "a%2Fb%3D%2C%25,c;d&e=f+g==";

    /// Serves `body` over HTTP on a local port and records the head of
    /// every request: see [`head_of`].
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
                let head: Vec<String> = BufReader::new(connection.try_clone().unwrap())
                    .lines()
                    .map_while(Result::ok)
                    .take_while(|line| !line.is_empty())
                    .collect();
                // The test may have finished and dropped the receiver.
                if requests.send(head_of(&head)).is_err() {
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
    fn a_whole_stream_is_asked_for_at_its_address_as_it_stands() {
        let tone = Tone::new("awkward");
        let (url, requests) = serve(std::fs::read(&tone.0).unwrap());
        let engine = silent_engine();
        let mut events = engine.subscribe();
        let stream = StreamDescriptor::from_url(format!("{url}/{AWKWARD}?s={AWKWARD}"));
        engine.load(&stream, true).unwrap();
        collect_until(&mut events, |e| *e == AudioEvent::Finished);

        let wanted = format!("GET /tone.wav/{AWKWARD}?s={AWKWARD} HTTP/1.1");
        let heads: Vec<String> = requests.try_iter().collect();
        assert!(!heads.is_empty());
        for head in heads {
            assert_eq!(head.lines().next(), Some(wanted.as_str()));
        }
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
        let told = |name: &str| engine.mpv.get_property::<f64>(name).unwrap();
        engine.set_volume(0.5).unwrap();
        assert_eq!(told("volume"), 50.0);
        engine.set_volume(7.0).unwrap(); // clamped
        assert_eq!(told("volume"), 100.0);
        assert!(matches!(
            engine.set_volume(f32::NAN),
            Err(AudioError::InvalidValue(_))
        ));
        engine.set_speed(1.5).unwrap();
        assert_eq!(told("speed"), 1.5);
        assert!(matches!(
            engine.set_speed(5.0),
            Err(AudioError::InvalidValue(_))
        ));
        assert!(matches!(
            engine.set_speed(0.0),
            Err(AudioError::InvalidValue(_))
        ));
        // What was refused changed nothing.
        assert_eq!((told("volume"), told("speed")), (100.0, 1.5));
    }

    /// Another song is loaded before the engine's thread has got to the end
    /// of the one before, or to its failure.
    #[test]
    fn an_end_heard_late_is_not_that_of_the_song_loaded_since() {
        let (short, long) = (Tone::new("late-end"), Tone::lasting("after-it", 30));
        let slow = StandIn::http(HOME, |_| {
            std::thread::sleep(Duration::from_millis(500));
            Reply::Missing
        });
        let missing = StreamDescriptor::from_url(slow.url("/song.wav"));
        let engine = silent_engine();
        for first in [short.stream(), missing] {
            let mut events = engine.subscribe();
            engine.load(&first, true).unwrap();
            std::thread::scope(|scope| {
                // The load is held back once it is done with `queued`, and
                // then, by that, the engine's thread at the end.
                let told = lock(&engine.told);
                let load = scope.spawn(|| engine.load(&long.stream(), true));
                std::thread::sleep(Duration::from_millis(100));
                let queued = engine.queued();
                engine
                    .wait_until_closed(Instant::now() + Duration::from_secs(20))
                    .unwrap();
                // Time for the thread to get to where it is held.
                std::thread::sleep(Duration::from_millis(100));
                drop(told);
                load.join().unwrap().unwrap();
                drop(queued);
            });
            collect_until(&mut events, |event| {
                matches!(event, AudioEvent::Finished | AudioEvent::Failed(_))
            });
            engine.pause().expect("the second is loaded");
            collect_until(&mut events, |event| {
                *event == AudioEvent::State(EngineState::Paused)
            });
        }
    }

    /// The same of a failure, with the engine's thread held at the end before
    /// it: on its way to the failure it then looks at nothing the test holds.
    #[test]
    fn a_failure_heard_late_is_not_that_of_the_song_loaded_since() {
        let (short, long) = (Tone::new("before-it"), Tone::lasting("since", 30));
        let engine = silent_engine();
        let mut events = engine.subscribe();
        engine.load(&short.stream(), true).unwrap();
        let closed = || {
            let deadline = Instant::now() + Duration::from_secs(20);
            engine.wait_until_closed(deadline).unwrap();
        };
        let queued = engine.queued();
        std::thread::sleep(Duration::from_millis(100));
        closed();
        let load = |address: &str| engine.load_file(&mut lock(&engine.told), address);
        load("/nonexistent/azmusic.wav").unwrap();
        std::thread::sleep(Duration::from_millis(100));
        closed();
        load(&long.stream().url).unwrap();
        drop(queued);
        collect_until(&mut events, |event| matches!(event, AudioEvent::Failed(_)));
        engine.pause().expect("the last is loaded");
    }

    /// A stream fails with one queued behind it, which mpv is not to go on
    /// to, and another is loaded just then: that one is not to be stopped.
    #[test]
    fn a_failure_does_not_stop_the_song_loaded_since() {
        let (behind, long) = (Tone::lasting("behind", 30), Tone::lasting("chosen", 40));
        let missing = StreamDescriptor::from_url("/nonexistent/azmusic.wav");
        let engine = silent_engine();
        for turn in 0..600 {
            engine.load(&missing, true).unwrap();
            // It may have failed already.
            let _ = engine.queue_next(Some(&behind.stream()));
            let until = Instant::now() + Duration::from_micros(turn);
            while Instant::now() < until {
                std::hint::spin_loop();
            }
            engine.load(&long.stream(), true).unwrap();
            std::thread::sleep(Duration::from_millis(4));
            let on = engine.mpv.get_property::<i64>("playlist-pos");
            assert_eq!(on.ok(), Some(0), "turn {turn}");
            assert!(engine.require_loaded().is_ok(), "turn {turn}");
        }
    }

    /// Whoever hears of the end or the failure of a song loaded by itself
    /// finds nothing loaded: mpv must have let go of it by then. Of a list
    /// of songs mpv goes on to the next one, until it is told otherwise.
    #[test]
    fn nothing_is_loaded_once_the_end_of_a_single_song_is_heard_of() {
        let song = Tone::new("ends");
        let missing = StreamDescriptor::from_url("/nonexistent/azmusic.wav");
        let engine = silent_engine();
        let mut events = engine.subscribe();
        for turn in 0..30 {
            let ends = turn % 3 == 0;
            let stream = if ends { song.stream() } else { missing.clone() };
            engine.load(&stream, true).unwrap();
            if ends {
                engine.set_speed(4.0).unwrap();
                engine.seek(Duration::from_millis(900)).ok();
            } else if turn % 3 == 1 {
                // It may have failed already.
                let _ = engine.queue_next(Some(&song.stream()));
            }
            collect_until(&mut events, |event| {
                matches!(event, AudioEvent::Finished | AudioEvent::Failed(_))
            });
            assert!(engine.pause().is_err(), "turn {turn}");
        }
    }

    /// mpv still holds some of a song's sound when it says that the song has
    /// ended, and answers no question until that is played out. Whoever
    /// hears of the end may have the next song to look for, and is told at
    /// once.
    #[test]
    fn an_end_is_told_before_the_last_sound_is_out() {
        let song = Tone::lasting("told-early", 2);
        let engine = silent_engine();
        let mut events = engine.subscribe();
        engine.load(&song.stream(), true).unwrap();
        collect_until(&mut events, |event| *event == AudioEvent::Finished);
        // This waits for the rest of the sound.
        let asked = Instant::now();
        let _ = engine.mpv.get_property::<i64>("playlist-pos");
        let left = asked.elapsed();
        assert!(left > Duration::from_millis(100), "{left:?} were left");
    }

    #[test]
    fn pauses_what_plays_and_goes_on() {
        let tone = Tone::lasting("pauses", 30);
        let engine = silent_engine();
        let mut events = engine.subscribe();
        engine.load(&tone.stream(), true).unwrap();
        for (state, then) in [
            (EngineState::Playing, Some(false)),
            (EngineState::Paused, Some(true)),
            (EngineState::Playing, None),
        ] {
            collect_until(&mut events, |e| *e == AudioEvent::State(state));
            match then {
                Some(false) => engine.pause().unwrap(),
                Some(true) => engine.play().unwrap(),
                None => {}
            }
        }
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
    fn little_is_kept_of_a_broadcast_and_the_usual_of_what_follows() {
        let tone = Tone::new("broadcast");
        let engine = silent_engine();
        let kept = || {
            let bytes = |name: &str| engine.mpv.get_property::<i64>(name).unwrap();
            (
                bytes("demuxer-max-bytes"),
                bytes("demuxer-max-back-bytes"),
                engine
                    .mpv
                    .get_property::<bool>("demuxer-donate-buffer")
                    .unwrap(),
            )
        };
        let usual = kept();
        assert!(usual.0 > AHEAD_OF_A_BROADCAST && usual.1 > BEHIND_A_BROADCAST && usual.2);

        let mut live = tone.stream();
        live.live = true;
        engine.load(&live, false).unwrap();
        assert_eq!(kept(), (AHEAD_OF_A_BROADCAST, BEHIND_A_BROADCAST, false));
        // What is set is set for all mpv has open: nothing goes behind a
        // broadcast, and no broadcast behind a song.
        assert!(engine.queue_next(Some(&tone.stream())).is_err());

        engine.load(&tone.stream(), false).unwrap();
        assert_eq!(kept(), usual);
        assert!(engine.queue_next(Some(&live)).is_err());
        assert_eq!(kept(), usual);
        engine.queue_next(Some(&tone.stream())).unwrap();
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

    /// A tone as a DASH stream: FLAC in fragmented MP4, cut into parts of
    /// about a second, in a folder that is deleted on drop.
    pub(super) struct Dash {
        pub(super) folder: PathBuf,
        pub(super) parts: Vec<Duration>,
    }

    impl Dash {
        /// `None`, saying so, where there is no ffmpeg to make one.
        pub(super) fn new(name: &str, seconds: f64) -> Option<Self> {
            let folder =
                std::env::temp_dir().join(format!("azmusic-dash-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&folder).unwrap();
            let made = Command::new("ffmpeg")
                .current_dir(&folder)
                .args(["-v", "error", "-nostdin", "-f", "lavfi", "-i"])
                .arg(format!("sine=440:r=44100:d={seconds}"))
                .args(["-c:a", "flac", "-strict", "experimental"])
                .args(["-seg_duration", "1", "-f", "dash", "song.mpd"])
                .status();
            let mut dash = Self {
                folder,
                parts: Vec::new(),
            };
            match made {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    eprintln!("skipped: ffmpeg is not installed");
                    return None;
                }
                made => assert!(made.unwrap().success(), "ffmpeg made no DASH stream"),
            }
            // `<S t="0" d="45056" r="2" />`: a length, and how many more
            // parts have it.
            let manifest = std::fs::read_to_string(dash.folder.join("song.mpd")).unwrap();
            let number = |text: &str, name: &str| {
                let (_, rest) = text.split_once(&format!(" {name}=\""))?;
                rest.split('"').next()?.parse::<u32>().ok()
            };
            let scale = number(&manifest, "timescale").expect("a timescale");
            for entry in manifest.split("<S ").skip(1) {
                let entry = format!(" {}", entry.split('>').next().unwrap());
                let length = f64::from(number(&entry, "d").unwrap()) / f64::from(scale);
                for _ in 0..=number(&entry, "r").unwrap_or(0) {
                    dash.parts.push(Duration::from_secs_f64(length));
                }
            }
            assert!(dash.parts.len() > 1, "{manifest}");
            Some(dash)
        }

        /// The stream, with every address awkward in its path and in its
        /// query.
        pub(super) fn stream(&self, server: &str) -> StreamDescriptor {
            let folder = self.folder.file_name().unwrap().to_str().unwrap();
            let at =
                |file: String| format!("{server}/{folder}/{AWKWARD}/{file}?sig={AWKWARD}&length=9");
            let init = at("init-stream0.m4s".into());
            let mut stream = StreamDescriptor::from_url(init.clone());
            stream.pieces = Some(StreamPieces {
                init,
                parts: (1..)
                    .zip(&self.parts)
                    .map(|(number, duration)| StreamPiece {
                        url: at(format!("chunk-stream0-{number:05}.m4s")),
                        duration: *duration,
                    })
                    .collect(),
            });
            stream
        }

        fn length(&self) -> f64 {
            self.parts.iter().sum::<Duration>().as_secs_f64()
        }
    }

    impl Drop for Dash {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.folder);
        }
    }

    /// Serves the DASH streams' folders on a local port and passes on the
    /// head of every request: see [`head_of`]. An answer waits for
    /// `slowness`.
    fn serve_folders(slowness: Duration) -> (String, mpsc::Receiver<String>) {
        use std::io::{BufRead, BufReader};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let server = format!("http://{}", listener.local_addr().unwrap());
        let (requests, received) = mpsc::channel();
        std::thread::spawn(move || {
            for mut connection in listener.incoming().map_while(Result::ok) {
                let requests = requests.clone();
                std::thread::spawn(move || {
                    let reader = BufReader::new(connection.try_clone().unwrap());
                    let head: Vec<String> = reader
                        .lines()
                        .map_while(Result::ok)
                        .take_while(|line| !line.is_empty())
                        .collect();
                    // The folder is the first part of the path and the file
                    // the last; what is between is there to be awkward.
                    let path = head
                        .first()
                        .and_then(|line| line.split([' ', '?']).nth(1))
                        .unwrap_or_default()
                        .trim_start_matches('/');
                    let folder = path.split('/').next().unwrap_or_default();
                    let file = path.rsplit('/').next().unwrap_or_default();
                    let path = std::env::temp_dir().join(folder).join(file);
                    let _ = requests.send(head_of(&head));
                    std::thread::sleep(slowness);
                    let (status, body) = match std::fs::read(path) {
                        Ok(body) => ("200 OK", body),
                        Err(_) => ("404 Not Found", Vec::new()),
                    };
                    let _ = write!(
                        connection,
                        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = connection.write_all(&body);
                });
            }
        });
        (server, received)
    }

    fn lengths(seen: &[AudioEvent]) -> Vec<f64> {
        seen.iter()
            .filter_map(|event| match event {
                AudioEvent::Duration(length) => Some(length.as_secs_f64()),
                _ => None,
            })
            .collect()
    }

    fn last_position(seen: &[AudioEvent]) -> f64 {
        seen.iter()
            .rev()
            .find_map(|event| match event {
                AudioEvent::Position(position) => Some(position.as_secs_f64()),
                _ => None,
            })
            .expect("a position")
    }

    #[test]
    fn plays_a_stream_in_pieces_and_goes_on_to_another() {
        let Some(first) = Dash::new("first", 2.5) else {
            return;
        };
        let second = Dash::new("second", 1.8).unwrap();
        let (server, requests) = serve_folders(Duration::ZERO);
        let engine = silent_engine();
        let mut events = engine.subscribe();
        let with_headers = |dash: &Dash| {
            let mut stream = dash.stream(&server);
            stream.headers.insert("X-Test-Token".into(), "a,b".into());
            stream
        };

        engine.load(&with_headers(&first), true).unwrap();
        collect_until(&mut events, |e| {
            *e == AudioEvent::State(EngineState::Playing)
        });
        let next = with_headers(&second);
        engine.queue_next(Some(&next)).unwrap();

        let advanced = AudioEvent::Advanced(next.url.clone());
        let seen = collect_until(&mut events, |e| *e == advanced);
        assert!(
            (last_position(&seen) - first.length()).abs() < 1.0,
            "{seen:?}"
        );
        assert!(!seen.contains(&AudioEvent::Finished), "{seen:?}");

        let seen = collect_until(&mut events, |e| *e == AudioEvent::Finished);
        let length = *lengths(&seen).last().expect("a length");
        assert!((length - second.length()).abs() < 0.05, "{seen:?}");
        assert!(
            (last_position(&seen) - second.length()).abs() < 1.0,
            "{seen:?}"
        );
        assert!(
            !seen.contains(&AudioEvent::State(EngineState::Idle)),
            "{seen:?}"
        );

        // Every piece was asked for at its address as it stands, each with
        // the stream's headers, and nothing else was.
        let wanted: BTreeSet<String> = [&first, &second]
            .into_iter()
            .flat_map(|dash| {
                let pieces = dash.stream(&server).pieces.unwrap();
                std::iter::once(pieces.init).chain(pieces.parts.into_iter().map(|part| part.url))
            })
            .map(|url| format!("GET {} HTTP/1.1", url.strip_prefix(&server).unwrap()))
            .collect();
        assert!(wanted.iter().all(|line| line.matches(AWKWARD).count() == 2));
        let mut asked = BTreeSet::new();
        for head in requests.try_iter() {
            assert!(head.contains("x-test-token: a,b"), "{head}");
            asked.insert(head.lines().next().unwrap().to_owned());
        }
        assert_eq!(asked, wanted);
    }

    #[test]
    fn seeks_in_a_stream_in_pieces() {
        let Some(song) = Dash::new("seeks", 6.0) else {
            return;
        };
        let (server, _requests) = serve_folders(Duration::ZERO);
        let engine = silent_engine();
        let mut events = engine.subscribe();
        engine.load(&song.stream(&server), false).unwrap();
        let mut seen = collect_until(&mut events, |e| {
            *e == AudioEvent::State(EngineState::Paused)
        });
        // Which mpv may say after that.
        if lengths(&seen).is_empty() {
            let length = |e: &AudioEvent| matches!(e, AudioEvent::Duration(_));
            seen.extend(collect_until(&mut events, length));
        }
        assert!((lengths(&seen)[0] - song.length()).abs() < 0.05, "{seen:?}");

        for wanted in [4.6, 0.7, 5.2] {
            engine.seek(Duration::from_secs_f64(wanted)).unwrap();
            collect_until(
                &mut events,
                |e| matches!(e, AudioEvent::Position(p) if (p.as_secs_f64() - wanted).abs() < 0.1),
            );
        }
        engine.play().unwrap();
        let seen = collect_until(&mut events, |e| *e == AudioEvent::Finished);
        assert!((last_position(&seen) - song.length()).abs() < 1.0);
    }

    /// Everything mpv puts out for two streams in pieces, one behind the
    /// other, written to a file and compared with what ffmpeg reads.
    #[test]
    fn no_sound_is_lost_or_added_between_pieces_or_streams() {
        let Some(first) = Dash::new("gapless-first", 2.5) else {
            return;
        };
        let second = Dash::new("gapless-second", 1.8).unwrap();
        let (server, _requests) = serve_folders(Duration::ZERO);
        let engine = MpvEngine::new(&MpvOptions {
            audio_output: Some("pcm".into()),
            runtime: None,
        })
        .unwrap();
        let heard = first.folder.join("heard.raw");
        engine
            .mpv
            .set_property("ao-pcm-file", heard.to_str().unwrap().to_owned())
            .unwrap();
        engine.mpv.set_property("ao-pcm-waveheader", false).unwrap();
        engine
            .mpv
            .set_property("audio-format", "s16".to_owned())
            .unwrap();
        let mut events = engine.subscribe();
        engine.load(&first.stream(&server), false).unwrap();
        collect_until(&mut events, |e| {
            *e == AudioEvent::State(EngineState::Paused)
        });
        engine.queue_next(Some(&second.stream(&server))).unwrap();
        engine.play().unwrap();
        collect_until(&mut events, |e| *e == AudioEvent::Finished);
        drop(engine);

        let mut wanted = Vec::new();
        for dash in [&first, &second] {
            let read = Command::new("ffmpeg")
                .current_dir(&dash.folder)
                .args(["-v", "error", "-nostdin", "-i", "song.mpd"])
                .args(["-f", "s16le", "-"])
                .output()
                .unwrap();
            assert!(read.status.success());
            wanted.extend(read.stdout);
        }
        let heard = std::fs::read(&heard).unwrap();
        assert_eq!(heard.len(), wanted.len(), "bytes of sound");
        assert!(heard == wanted, "the same length, but not the same sound");
    }

    #[test]
    fn one_stream_s_headers_never_go_out_with_the_pieces_of_another() {
        let Some(song) = Dash::new("headers", 12.0) else {
            return;
        };
        let tone = Tone::new("headers-after");
        let (url, tone_requests) = serve(std::fs::read(&tone.0).unwrap());
        let mut secret = StreamDescriptor::from_url(url);
        secret
            .headers
            .insert("Authorization".into(), "hunter2".into());
        // Slow enough that mpv is still fetching parts throughout.
        let (server, requests) = serve_folders(Duration::from_millis(60));
        let engine = silent_engine();
        let mut events = engine.subscribe();

        // Not behind the stream in pieces, nor in place of it.
        engine.load(&song.stream(&server), true).unwrap();
        collect_until(&mut events, |e| {
            *e == AudioEvent::State(EngineState::Playing)
        });
        assert!(engine.queue_next(Some(&secret)).is_err());
        engine.load(&secret, true).unwrap();
        let seen = collect_until(&mut events, |e| *e == AudioEvent::Finished);
        assert!(
            !seen.iter().any(|e| matches!(e, AudioEvent::Failed(_))),
            "{seen:?}"
        );

        // Nor while mpv reads one ahead of time that was taken back.
        let mut heads: Vec<String> = requests.try_iter().collect();
        engine.load(&tone.stream(), true).unwrap();
        collect_until(&mut events, |e| {
            *e == AudioEvent::State(EngineState::Playing)
        });
        engine.queue_next(Some(&song.stream(&server))).unwrap();
        heads.push(requests.recv_timeout(Duration::from_secs(5)).unwrap());
        assert!(engine.queue_next(Some(&secret)).is_err());
        engine.load(&secret, true).unwrap();
        let seen = collect_until(&mut events, |e| *e == AudioEvent::Finished);
        assert!(
            !seen.iter().any(|e| matches!(e, AudioEvent::Failed(_))),
            "{seen:?}"
        );
        heads.extend(requests.try_iter());
        assert!(!heads.iter().any(|head| head.contains("hunter2")));
        assert!(
            tone_requests
                .try_iter()
                .all(|head| head.contains("authorization: hunter2"))
        );

        // All of it closed, others may be queued ahead again.
        engine.load(&tone.stream(), true).unwrap();
        engine.queue_next(Some(&secret)).unwrap();

        // So they may once mpv has opened something else after the one it
        // read ahead of time, which closes that.
        engine.load(&tone.stream(), true).unwrap();
        engine.queue_next(Some(&song.stream(&server))).unwrap();
        requests.recv_timeout(Duration::from_secs(5)).unwrap();
        engine.queue_next(None).unwrap();
        while events.try_recv().is_ok() {}
        engine.load(&tone.stream(), true).unwrap();
        collect_until(&mut events, |e| {
            *e == AudioEvent::State(EngineState::Playing)
        });
        engine.queue_next(Some(&secret)).unwrap();
        collect_until(&mut events, |e| *e == AudioEvent::Finished);
        assert!(!requests.try_iter().any(|head| head.contains("hunter2")));
    }

    #[test]
    fn no_piece_goes_without_headers_while_the_same_are_handed_over_again() {
        let Some(song) = Dash::new("handed-over", 12.0) else {
            return;
        };
        let (server, requests) = serve_folders(Duration::from_millis(20));
        let engine = silent_engine();
        let mut events = engine.subscribe();
        let mut stream = song.stream(&server);
        // Set one by one, so many of them leave a part a long time to be
        // opened without the last.
        for number in 0..40 {
            stream.headers.insert(format!("X-{number:02}"), "a".into());
        }
        stream.headers.insert("X-Last".into(), "here".into());
        let mut whole = StreamDescriptor::from_url(format!("{server}/none"));
        whole.headers = stream.headers.clone();

        // Handing over one behind the other, and one in place of another.
        for _ in 0..3 {
            engine.load(&stream, true).unwrap();
            collect_until(&mut events, |e| {
                *e == AudioEvent::State(EngineState::Playing)
            });
            let until = Instant::now() + Duration::from_millis(400);
            while Instant::now() < until {
                engine.queue_next(Some(&whole)).unwrap();
                engine.queue_next(None).unwrap();
            }
        }
        let heads: Vec<String> = requests.try_iter().collect();
        assert!(heads.len() > song.parts.len(), "{}", heads.len());
        let without = heads.iter().filter(|h| !h.contains("x-last: here"));
        assert_eq!(without.count(), 0, "of {} requests", heads.len());
    }

    #[test]
    fn headers_are_held_no_longer_than_the_stream_in_pieces() {
        let Some(song) = Dash::new("held", 1.5) else {
            return;
        };
        let tone = Tone::new("held-after");
        let mut other = tone.stream();
        other.headers.insert("Authorization".into(), "x".into());
        let (server, _requests) = serve_folders(Duration::ZERO);
        let engine = silent_engine();
        let mut events = engine.subscribe();
        let playing = |e: &AudioEvent| *e == AudioEvent::State(EngineState::Playing);

        // It ended, and one at one address with the same headers was
        // loaded after it.
        engine.load(&song.stream(&server), true).unwrap();
        collect_until(&mut events, playing);
        assert!(engine.queue_next(Some(&other)).is_err());
        collect_until(&mut events, |e| *e == AudioEvent::Finished);
        engine.load(&tone.stream(), true).unwrap();
        collect_until(&mut events, playing);
        engine.queue_next(Some(&other)).unwrap();

        // It ended, and mpv went on to one that was queued behind it.
        engine.load(&song.stream(&server), true).unwrap();
        collect_until(&mut events, playing);
        engine.queue_next(Some(&tone.stream())).unwrap();
        collect_until(&mut events, |e| matches!(e, AudioEvent::Advanced(_)));
        collect_until(&mut events, playing);
        engine.queue_next(Some(&other)).unwrap();
    }

    /// The same, but with another stream in pieces read ahead and taken
    /// back in between, and mpv getting past both without a load.
    #[test]
    fn headers_are_let_go_when_mpv_goes_past_one_taken_back_by_itself() {
        let Some(first) = Dash::new("past-first", 3.0) else {
            return;
        };
        let second = Dash::new("past-second", 40.0).unwrap();
        let whole = Tone::lasting("past-whole", 3);
        let last = Tone::new("past-last");
        let (first_server, first_requests) = serve_folders(Duration::ZERO);
        // Slow enough that mpv would still be fetching parts of this one
        // long after everything here has played.
        let (second_server, second_requests) = serve_folders(Duration::from_millis(500));
        let (whole_url, whole_requests) = serve(std::fs::read(&whole.0).unwrap());
        let (last_url, last_requests) = serve(std::fs::read(&last.0).unwrap());
        let with = |mut stream: StreamDescriptor, name: &str, value: &str| {
            stream.headers.insert(name.into(), value.into());
            stream
        };
        let first = with(first.stream(&first_server), "X-One", "hunter1");
        let taken_back = with(second.stream(&second_server), "X-One", "hunter1");
        let whole = with(StreamDescriptor::from_url(whole_url), "X-One", "hunter1");
        let last = with(StreamDescriptor::from_url(last_url), "X-Other", "hunter2");
        let engine = silent_engine();
        let mut events = engine.subscribe();
        let playing = |e: &AudioEvent| *e == AudioEvent::State(EngineState::Playing);
        let advanced = |e: &AudioEvent| matches!(e, AudioEvent::Advanced(_));

        engine.load(&first, true).unwrap();
        collect_until(&mut events, playing);
        assert!(engine.queue_next(Some(&last)).is_err());

        // Read ahead of time as far as its first part, and taken back.
        engine.queue_next(Some(&taken_back)).unwrap();
        let mut in_pieces = Vec::new();
        while !in_pieces.iter().any(|head: &String| head.contains("chunk")) {
            let head = second_requests.recv_timeout(Duration::from_secs(20));
            in_pieces.push(head.expect("a part read ahead of time"));
        }
        engine.queue_next(None).unwrap();
        assert!(engine.queue_next(Some(&last)).is_err());
        engine.queue_next(Some(&whole)).unwrap();

        // mpv goes on by itself, and is past both once the next one plays.
        let seen = collect_until(&mut events, advanced);
        assert_eq!(seen.last(), Some(&AudioEvent::Advanced(whole.url.clone())));
        collect_until(&mut events, playing);
        engine
            .queue_next(Some(&last))
            .expect("mpv is past the streams in pieces");
        let seen = collect_until(&mut events, advanced);
        assert_eq!(seen.last(), Some(&AudioEvent::Advanced(last.url.clone())));
        let seen = collect_until(&mut events, |e| *e == AudioEvent::Finished);
        assert!(seen.iter().any(playing), "{seen:?}");

        in_pieces.extend(second_requests.try_iter());
        // Or this would not show that mpv stopped fetching it.
        assert!(in_pieces.len() < second.parts.len(), "read to its end");
        in_pieces.extend(first_requests.try_iter());
        for head in in_pieces.into_iter().chain(whole_requests.try_iter()) {
            assert!(head.contains("x-one: hunter1"), "{head}");
            assert!(!head.contains("hunter2"), "{head}");
        }
        let heads: Vec<String> = last_requests.try_iter().collect();
        assert!(!heads.is_empty());
        for head in heads {
            assert!(head.contains("x-other: hunter2"), "{head}");
            assert!(!head.contains("hunter1"), "{head}");
        }
    }

    #[test]
    fn a_server_that_hangs_does_not_hold_up_the_next_load() {
        let Some(song) = Dash::new("hangs", 12.0) else {
            return;
        };
        let tone = Tone::new("hangs-after");
        let mut other = tone.stream();
        other.headers.insert("Authorization".into(), "x".into());
        let (server, requests) = serve_folders(Duration::from_secs(60));
        let engine = silent_engine();
        let mut events = engine.subscribe();
        for ahead in [false, true] {
            if ahead {
                engine.load(&tone.stream(), true).unwrap();
                engine.queue_next(Some(&song.stream(&server))).unwrap();
            } else {
                engine.load(&song.stream(&server), true).unwrap();
            }
            requests.recv_timeout(Duration::from_secs(5)).unwrap();
            let start = Instant::now();
            engine.load(&other, true).unwrap();
            assert!(start.elapsed() < LET_GO_LIMIT, "{:?}", start.elapsed());
            collect_until(&mut events, |e| *e == AudioEvent::Finished);
        }
    }

    #[test]
    fn a_stream_in_pieces_that_is_refused_is_not_loaded() {
        let tone = Tone::new("refused");
        let engine = silent_engine();
        let mut refused = StreamDescriptor::from_url("https://a.example/init");
        refused.pieces = Some(StreamPieces {
            init: refused.url.clone(),
            parts: vec![StreamPiece {
                url: "file:///etc/passwd".into(),
                duration: Duration::from_secs(1),
            }],
        });
        assert!(matches!(
            engine.load(&refused, true),
            Err(AudioError::Stream(_))
        ));
        assert_eq!(engine.play(), Err(AudioError::NothingLoaded));
        engine.load(&tone.stream(), false).unwrap();
        assert!(matches!(
            engine.queue_next(Some(&refused)),
            Err(AudioError::Stream(_))
        ));
    }
}
