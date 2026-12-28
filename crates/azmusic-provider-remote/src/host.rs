// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! azmusic's end of the link: an add-on's program as a [`Provider`].
//!
//! The program is started the first time something is asked that has to
//! be waited for, as the leader of a process group of its own, and ended
//! with everything it started when the [`RemoteProvider`] is dropped or
//! told to shut down. If it ends by itself, whatever waited for it fails
//! in words that say so and it is started again the next time something
//! is asked, at most once every ten seconds.
//!
//! A call that is not answered in time fails by itself, and the program
//! is told that its answer is no longer wanted. The program is ended
//! only when it is stuck: when a call has waited the whole of its time
//! and nothing at all came from the program in it, and no sign-in waits
//! on the same program for the user to finish it in a browser, which
//! ending the program would throw away. Time in which
//! azmusic's own store is asked on the program's behalf, which may wait
//! for the user to unlock a keyring, is nobody's time: see [`Pace`].
//!
//! An add-on that cannot be asked to sign out is not needed for it: its
//! sign-in is in azmusic's store and nowhere else, and is forgotten
//! there ([`RemoteProvider::forget`]).
//!
//! A source that is switched off is still asked what the core asks of
//! it, which is how a song of it that was queued before plays: so its
//! program may be started while it is off. Told that its source is off
//! ([`RemoteProvider::set_switched_on`]), the provider ends the program
//! again by itself, at once when nothing waits for it and otherwise
//! when nothing has for three minutes.
//!
//! Nothing a message carries is ever logged or put in an error of this
//! module's own: a call's number and its method's name, and no more. A
//! sign-in carries a password or a pasted address, and an answer may
//! carry an address with a token in it.

use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use async_trait::async_trait;
use azmusic_model::{
    Album, AlbumId, Artist, ArtistId, CategoryId, Comments, Episode, Item, LikeStatus, Lyrics,
    Page, Playlist, PlaylistId, Podcast, PodcastId, ProviderId, SearchQuery, SearchResults,
    SearchSuggestion, Track, TrackId,
};
use azmusic_provider::{
    Account, AuthState, Capabilities, Credentials, Imported, LibrarySection, LinkSignIn,
    LinkTarget, Listened, NewPlaylist, Playback, Provider, ProviderError, Requirement,
    RequirementState, ResolveOptions, Result, SaveTarget, SavedFile, SecretStore, ServerSignIn,
    SignInChoice, SignInMethod, SourceKind,
};
use serde::de::DeserializeOwned;
use serde_json::value::RawValue;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::Child;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::AbortHandle;
use tokio::time::Instant;

use crate::answers::{Answered, Check, Refused, WebPage, Words, plain, said};
use crate::lines::{Line, TooLong, read_line};
use crate::links;
use crate::manifest::Manifest;
use crate::wire::{
    Call, Description, FromAddOn, LINE_LIMIT, PROTOCOL, PROTOCOL_VARIABLE, SECRET_LIMIT, SecretAsk,
    ToAddOn, Unread, line_of, read_for_azmusic,
};

/// How long a call is waited for, by the program's own time ([`Pace`]).
/// A save has no limit here: whoever asks for one has its own.
///
/// Who is signed in and what the source needs are waited for as long as
/// anything else. An add-on may ask its service who is signed in, and
/// run programs to see what is there, as the sources built in do. The
/// core asks its sources side by side and takes each answer as it
/// comes, so a slow one holds up nobody; and a call that runs out of
/// time ends nothing, so a shorter limit would only make the wrong
/// answer likelier: nobody signed in, nothing needed.
const CALL_LIMIT: Duration = Duration::from_secs(120);

/// How long taking in a list of what to follow is waited for.
const IMPORT_LIMIT: Duration = Duration::from_secs(10 * 60);

/// The most that azmusic's own store adds to the time a call is waited
/// for, and the longest it is waited for when azmusic itself has it
/// forget a sign-in. The desktop's keyring gives the user two minutes to
/// answer a prompt, and unlocking it and reading from it may each show
/// one.
const LONGEST_STORE_WAIT: Duration = Duration::from_secs(5 * 60);

/// The longest a sign-in that the user finishes in a web browser is
/// waited for, whatever the add-on says the link lasts.
const LONGEST_SIGN_IN: Duration = Duration::from_secs(30 * 60);

/// The least time between two starts of the program.
const RESTART_GAP: Duration = Duration::from_secs(10);

/// How long the program of a source that is switched off is left
/// running with nothing asked of it. Long enough that the songs of one
/// album queued from it do not each start it anew, since the next
/// one's stream is asked for while the one before it plays.
const IDLE_WHEN_OFF: Duration = Duration::from_secs(3 * 60);

/// How much of a line of the program's log is passed on, in bytes.
const LOG_LINE: usize = 2000;

/// How long the program is given to end by itself when it is shut down,
/// before it is ended.
const GRACE: Duration = Duration::from_secs(2);

/// How many things asked about the secret may wait to be answered. They
/// are answered one at a time, each with a call to the store, and while
/// this many wait nothing more is read from the add-on: a program that
/// asks without end is held to the pace of the store, and what it sends
/// stays in its own pipe.
const ASKS_WAITING: usize = 4;

/// How many lines may wait to be sent to the add-on. One that does not
/// read what it is sent is ended when more than this wait: every answer
/// about the secret carries the secret, and they would pile up without
/// end.
const MOST_UNSENT: usize = 256;

/// What a program started by an AppImage must not inherit: it would take
/// itself for a part of that AppImage.
const NOT_INHERITED: [&str; 4] = ["APPIMAGE", "APPDIR", "ARGV0", "OWD"];

pub(crate) type Reader = Box<dyn AsyncRead + Send + Unpin>;
pub(crate) type Writer = Box<dyn AsyncWrite + Send + Unpin>;

/// A link that has just been made.
struct Started {
    reader: Reader,
    writer: Writer,
    /// The program's standard error.
    log: Option<Reader>,
    /// The program, when there is one at the other end.
    child: Option<Child>,
}

/// How a link is made. Called again after one has ended.
type Start = Box<dyn Fn() -> std::io::Result<Started> + Send + Sync>;

/// Why a call has no answer of the add-on's own.
#[derive(Debug)]
enum Trouble {
    /// The add-on answered with an error, which is passed on as it is.
    Said(ProviderError),
    /// The program could not be started.
    NotStarted,
    /// The program ended a moment ago and is not started again yet.
    Resting,
    /// The program ended, or the link broke, before the answer came.
    Stopped,
    /// No answer came in time. The call was given up by itself, unless
    /// the program was stuck, in which case it was ended.
    Slow,
    /// What was to be asked does not fit on a line.
    TooLong,
    /// The answer is not what this method answers.
    Unreadable(&'static str),
    /// The answer could be read and is not one azmusic passes on.
    Refused(&'static str, Refused),
}

impl Trouble {
    /// Whether the add-on could not be asked, or did not say, as
    /// opposed to having answered something, whatever that was.
    fn is_the_links(&self) -> bool {
        match self {
            Self::NotStarted | Self::Resting | Self::Stopped | Self::Slow => true,
            Self::Said(_) | Self::TooLong | Self::Unreadable(_) | Self::Refused(..) => false,
        }
    }
}

/// How long a call is waited for, and what it says of the program when
/// that runs out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wait {
    /// For as long as whoever asked cares to wait.
    Unlimited,
    /// This long for the program, which has only to answer: one that
    /// says nothing at all in that time is stuck.
    For(Duration),
    /// This long for the user, who has something to do elsewhere before
    /// the program can answer. That they did not do it says nothing of
    /// the program, which is right to be silent meanwhile.
    ForTheUser(Duration),
}

/// An add-on source: a [`Provider`] whose every method that can be
/// waited for is answered by the add-on's program, over the link.
///
/// What a provider answers at once comes from the add-on's `source.toml`
/// until the program has said what it is, and from the program after
/// that. Its id, its name and its notice are always the file's.
pub struct RemoteProvider {
    manifest: Manifest,
    secrets: Arc<dyn SecretStore>,
    /// Held while the store is asked for a program, and while azmusic
    /// itself has it forget the sign-in: what a program asks for then
    /// is answered after, with nothing.
    store_turn: Arc<tokio::sync::Mutex<()>>,
    /// What the source is, as last heard.
    said: Arc<Mutex<Description>>,
    /// The number of the next call. Never begun afresh, so that an answer
    /// to a call of an earlier program is no answer to a later one's.
    next: AtomicU64,
    /// Shared with the task that ends the program of a source that is
    /// off, which outlives no link.
    link: Arc<Mutex<LinkState>>,
    start: Start,
    /// How long the add-on said its last sign-in link lasts.
    sign_in_lasts: Mutex<Option<Duration>>,
    /// Who is signed in, as last heard: what the add-on answered when it
    /// was asked, or what a sign-in or a sign-out that worked made of
    /// it. `None` until the first of those. It is what is answered when
    /// the add-on cannot be asked.
    account: Mutex<Option<AuthState>>,
}

#[derive(Default)]
struct LinkState {
    /// Whether the source is switched off, as far as the provider was
    /// told. It is taken for on until it hears otherwise.
    off: bool,
    /// The task that ends the program once nothing has been asked of it
    /// for a while. There is one only while the source is off and a
    /// program runs, and it is listed only until it takes the link to
    /// end it: whoever finds it here may stop it.
    idler: Option<AbortHandle>,
    link: Option<Arc<Open>>,
    /// The links that were taken from `link` to be ended and have not
    /// ended yet: each is some [`Taken`]'s. Nothing is asked through
    /// them any more, but their programs are still this provider's to
    /// end when azmusic quits before they have.
    ending: Vec<Arc<Open>>,
    /// When the program was last started, or tried to be.
    begun: Option<Instant>,
    /// Whether azmusic is quitting: no program is started any more.
    over: bool,
}

/// A link that was taken off its provider to be ended, and that nobody
/// else will end.
///
/// **A link taken out of the state is always ended**: let go of however
/// that comes about, this closes it, which ends the program and all it
/// started on the spot. That holds when the future that took it is
/// dropped half way through the moment the program is given to end by
/// itself, and when its task is stopped. Until then the link is listed
/// as one that is being ended, so that [`RemoteProvider::shut_down`],
/// [`RemoteProvider::end_now`] and a dropped provider find its program
/// too.
struct Taken {
    state: Arc<Mutex<LinkState>>,
    open: Arc<Open>,
}

impl Taken {
    /// Takes the link there is off `link`, which is what `state` holds
    /// and the caller has locked.
    fn off(state: &Arc<Mutex<LinkState>>, link: &mut LinkState) -> Option<Self> {
        let open = link.link.take()?;
        link.ending.push(open.clone());
        Some(Self {
            state: state.clone(),
            open,
        })
    }

    /// Ends the link gently: the program is told that the link has
    /// closed and given a moment to end by itself, and then it is ended
    /// with everything it started.
    async fn end(self) {
        if self.open.is_open() {
            let mut ended = self.open.ended.subscribe();
            let _ = self.open.out.send(Out::End);
            let _ = tokio::time::timeout(GRACE, ended.wait_for(|ended| *ended)).await;
        }
        // Closed as this is let go of, here or wherever the wait was
        // given up.
    }
}

impl Drop for Taken {
    fn drop(&mut self) {
        self.open.close();
        lock(&self.state)
            .ending
            .retain(|open| !Arc::ptr_eq(open, &self.open));
    }
}

impl std::fmt::Debug for RemoteProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteProvider")
            .field("id", &self.manifest.id)
            .field("program", &self.manifest.program)
            .field("process_id", &self.process_id())
            .finish_non_exhaustive()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl RemoteProvider {
    /// The source `manifest` describes. Nothing is started until
    /// something is asked that has to be waited for.
    ///
    /// `secrets` is where the one secret the add-on may keep goes, under
    /// the source's id.
    pub fn new(manifest: Manifest, secrets: Arc<dyn SecretStore>) -> Self {
        let program = manifest.program.clone();
        Self::with_start(
            manifest,
            secrets,
            Box::new(move || start(command(&program))),
        )
    }

    /// A source at the other end of a link that is already there, with
    /// no program of this end's making: how a test joins an add-on's
    /// provider (see [`Link::new`](crate::Link::new)) to azmusic's end.
    /// Once that link has ended there is no other, and every call fails.
    pub fn over<R, W>(
        manifest: Manifest,
        secrets: Arc<dyn SecretStore>,
        reader: R,
        writer: W,
    ) -> Self
    where
        R: AsyncRead + Send + Unpin + 'static,
        W: AsyncWrite + Send + Unpin + 'static,
    {
        let ends: Mutex<Option<(Reader, Writer)>> =
            Mutex::new(Some((Box::new(reader), Box::new(writer))));
        let start = move || {
            let (reader, writer) = lock(&ends)
                .take()
                .ok_or_else(|| std::io::Error::other("the one link there was has ended"))?;
            Ok(Started {
                reader,
                writer,
                log: None,
                child: None,
            })
        };
        Self::with_start(manifest, secrets, Box::new(start))
    }

    fn with_start(manifest: Manifest, secrets: Arc<dyn SecretStore>, start: Start) -> Self {
        Self {
            said: Arc::new(Mutex::new(links::tidied(manifest.description.clone()))),
            manifest,
            secrets,
            store_turn: Arc::default(),
            next: AtomicU64::new(1),
            link: Arc::new(Mutex::new(LinkState::default())),
            start,
            sign_in_lasts: Mutex::new(None),
            account: Mutex::new(None),
        }
    }

    /// What the add-on's `source.toml` says.
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// The id of the add-on's program while it runs, which is also the
    /// id of its process group.
    pub fn process_id(&self) -> Option<u32> {
        let link = lock(&self.link);
        link.link.as_ref().and_then(|open| open.leader())
    }

    /// Ends the add-on's program and everything it started, whatever
    /// waits for it. The program is first told
    /// that the link has closed and given a moment to end by itself.
    /// Whatever still waits for it fails. A program that was being
    /// ended already, by the source having been switched off, is ended
    /// without its moment; and if this is given up half way, the
    /// program is ended on the spot.
    ///
    /// The source is not spoilt by this: the next call starts the
    /// program again, at once. Before azmusic quits, that is what must not
    /// happen: [`shut_down_for_good`](Self::shut_down_for_good).
    pub async fn shut_down(&self) {
        let (taken, ending) = {
            let mut link = lock(&self.link);
            link.begun = None;
            // While the task is listed it has taken nothing: stopping
            // it leaves no link without an owner.
            if let Some(idler) = link.idler.take() {
                idler.abort();
            }
            let ending = link.ending.clone();
            (Taken::off(&self.link, &mut link), ending)
        };
        // One that is being ended more gently elsewhere has had its
        // moment: azmusic quits.
        for open in ending {
            open.close();
        }
        let Some(taken) = taken else { return };
        taken.end().await;
        tracing::debug!(source = %self.manifest.id, "the add-on was shut down");
    }

    /// Does what [`shut_down`](Self::shut_down) does, and starts no
    /// program from then on: for when azmusic quits. What waited for the
    /// program is told that it ended, and one that then asks once more, as
    /// [`auth_state`](Provider::auth_state) does, would start another that
    /// nobody is left to end. Whatever is asked after this fails.
    pub async fn shut_down_for_good(&self) {
        lock(&self.link).over = true;
        self.shut_down().await;
    }

    /// Ends the add-on's program and everything it started, this
    /// instant: for when azmusic itself is about to be ended at once,
    /// with no time to shut anything down and nothing run on its way
    /// out. Nothing is told, waited for or collected, so this needs no
    /// runtime and does not block; whatever waits for the program
    /// fails when the link notices, if azmusic lives that long.
    ///
    /// Anywhere else, [`shut_down_for_good`](Self::shut_down_for_good) is
    /// the way.
    pub fn end_now(&self) {
        let link = lock(&self.link);
        // One that is being ended gently is in its moment's grace, and
        // azmusic will not be there when that is over.
        for open in link.link.iter().chain(&link.ending) {
            open.end_group_now();
        }
    }

    /// Tells the provider whether its source is switched on. It is
    /// taken for on until it is told otherwise.
    ///
    /// Nothing is refused of a source that is off: the core still asks
    /// it for the stream of a song that was queued before, and that
    /// starts its program. But the program of a source that is off is
    /// not left running:
    ///
    /// - switched off with nothing waiting for an answer, it is ended
    ///   before this comes back, as [`shut_down`](Self::shut_down) ends
    ///   it;
    /// - otherwise, and whenever it is started while off, it is ended
    ///   once nothing has waited for it for three minutes.
    ///
    /// Telling it the same again changes nothing. While the source is
    /// on, and while no program runs, nothing keeps time.
    pub async fn set_switched_on(&self, on: bool) {
        let idle = {
            let mut link = lock(&self.link);
            if link.off != on {
                return;
            }
            link.off = !on;
            if let Some(idler) = link.idler.take() {
                idler.abort();
            }
            if on {
                return;
            }
            match link.link.clone() {
                // Taken here, where no call can have begun since it was
                // found idle.
                Some(open) if open.idle_for().is_some() => {
                    link.begun = None;
                    Taken::off(&self.link, &mut link)
                }
                Some(open) => {
                    link.idler = Some(self.end_when_idle(&open));
                    None
                }
                None => None,
            }
        };
        if let Some(idle) = idle {
            tracing::info!(
                source = %self.manifest.id,
                "ending the program of an add-on that was switched off"
            );
            idle.end().await;
        }
    }

    /// Starts the task that ends `open`'s program once the source is
    /// off and nothing has waited for it for a while.
    fn end_when_idle(&self, open: &Arc<Open>) -> AbortHandle {
        tokio::spawn(end_when_idle(self.link.clone(), open.clone())).abort_handle()
    }

    /// The link, started if there is none, and counted as in use until
    /// what comes back is dropped.
    fn open_link(&self) -> Result<Using, Trouble> {
        let mut link = lock(&self.link);
        if let Some(open) = link.link.take() {
            if open.is_open() && !open.program_has_ended() {
                link.link = Some(open.clone());
                return Ok(Using::begin(open));
            }
            open.close();
        }
        if link.over {
            return Err(Trouble::Stopped);
        }
        if link.begun.is_some_and(|at| at.elapsed() < RESTART_GAP) {
            return Err(Trouble::Resting);
        }
        link.begun = Some(Instant::now());
        let started = (self.start)().map_err(|error| {
            tracing::warn!(
                source = %self.manifest.id,
                error = %error.kind(),
                "the add-on's program could not be started"
            );
            Trouble::NotStarted
        })?;
        tracing::debug!(source = %self.manifest.id, "the add-on was started");
        let open = Open::begin(
            started,
            &self.manifest.id,
            self.said.clone(),
            self.secrets.clone(),
            self.store_turn.clone(),
        );
        link.link = Some(open.clone());
        if link.off {
            // Asked of a source that is off, for a song queued before.
            if let Some(idler) = link.idler.replace(self.end_when_idle(&open)) {
                idler.abort();
            }
        }
        Ok(Using::begin(open))
    }

    /// Asks the add-on one thing and waits for what it answers: the
    /// text of it, as it came.
    async fn ask(&self, call: Call, wait: Wait) -> Result<Box<RawValue>, Trouble> {
        let method = call.name();
        let open = self.open_link()?;
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let line = line_of(&ToAddOn::Call { id, call }).ok_or(Trouble::TooLong)?;
        let mut answer = open.expect(id).ok_or(Trouble::Stopped)?;
        // From here on, giving up the wait tells the add-on so.
        let mut waiting = Waiting {
            open: &open.0,
            id,
            heard: false,
        };
        // Counted until this is over, however that comes about.
        let _for_the_user = matches!(wait, Wait::ForTheUser(_)).then(|| ForTheUser::begin(&open));
        // Before the call is sent: whatever comes after it counts.
        let lines = open.lines_heard();
        tracing::trace!(source = %self.manifest.id, id, method, "asked");
        if !open.send(line) {
            return Err(Trouble::Stopped);
        }
        let (limit, for_the_program) = match wait {
            Wait::Unlimited => (None, false),
            Wait::For(limit) => (Some(limit), true),
            Wait::ForTheUser(limit) => (Some(limit), false),
        };
        let heard = match limit {
            Some(limit) => match open.in_time(limit, &mut answer).await {
                Ok(heard) => heard,
                // It had the whole of its time and said nothing at all
                // in it, to this call or to any other. While a sign-in
                // waits for the user that is not held against it:
                // ending it would end the sign-in too. The next call
                // that is late once that is over judges as ever.
                Err(Late::Program)
                    if for_the_program
                        && open.lines_heard() == lines
                        && !open.waits_for_the_user() =>
                {
                    tracing::warn!(
                        source = %self.manifest.id,
                        id,
                        method,
                        "the add-on said nothing for as long as a call waited, and is ended"
                    );
                    // Nothing is left to tell that the answer is no
                    // longer wanted.
                    waiting.heard = true;
                    self.give_up_on(&open.0);
                    return Err(Trouble::Slow);
                }
                // Late with this and alive, or waiting for the user as
                // it should, with this or with a sign-in beside it: the
                // call fails by itself, and the add-on is told as the
                // wait is dropped.
                Err(late) => {
                    tracing::warn!(
                        source = %self.manifest.id,
                        id,
                        method,
                        ?late,
                        "the add-on did not answer a call in time"
                    );
                    return Err(Trouble::Slow);
                }
            },
            None => answer.await,
        };
        waiting.heard = true;
        match heard {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(error)) => Err(Trouble::Said(error)),
            Err(_) => {
                tracing::debug!(source = %self.manifest.id, id, method, "the add-on stopped");
                Err(Trouble::Stopped)
            }
        }
    }

    /// Gives up on a link whose program is stuck: the program is ended
    /// with everything it started, and whatever else waited for it
    /// fails. A program that is stuck stays stuck; the next thing asked
    /// starts it afresh, by the rule for one that ended by itself.
    fn give_up_on(&self, open: &Arc<Open>) {
        {
            let mut link = lock(&self.link);
            if link
                .link
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(current, open))
            {
                link.link = None;
            }
        }
        open.close();
    }

    /// How long a call is waited for.
    fn wait_of(&self, call: &Call) -> Wait {
        match call {
            Call::Save { .. } => Wait::Unlimited,
            // This one waits for the user, for as long as the add-on
            // said they have. A user who never finished in the browser
            // is no program that is stuck.
            Call::SignIn {
                credentials: Credentials::Link,
            } => {
                let lasts = lock(&self.sign_in_lasts).unwrap_or(CALL_LIMIT);
                Wait::ForTheUser(lasts.clamp(CALL_LIMIT, LONGEST_SIGN_IN))
            }
            // A list may be of hundreds of shows, each to be asked for
            // before the add-on can say how it went.
            Call::ImportSubscriptions { .. } => Wait::For(IMPORT_LIMIT),
            _ => Wait::For(CALL_LIMIT),
        }
    }

    /// A call's answer as what its method answers, and no more of it
    /// than azmusic believes: see [`crate::answers`].
    async fn try_call<T: DeserializeOwned + Answered>(&self, call: Call) -> Result<T, Trouble> {
        let method = call.name();
        let wait = self.wait_of(&call);
        let answer = self.ask(call, wait).await?;
        // Straight into what the method answers: a tree of JSON values
        // between the two would be several times the size of a long
        // answer.
        let answer: T = serde_json::from_str(answer.get()).map_err(|_| {
            tracing::debug!(source = %self.manifest.id, method, "an answer could not be read");
            Trouble::Unreadable(method)
        })?;
        let mut check = Check::new(&self.manifest.id);
        let answer = answer.checked(&mut check).map_err(|refused| {
            tracing::debug!(
                source = %self.manifest.id,
                method,
                ?refused,
                "an answer was refused"
            );
            Trouble::Refused(method, refused)
        })?;
        if check.dropped > 0 {
            tracing::debug!(
                source = %self.manifest.id,
                method,
                rows = check.dropped,
                "rows with an id that is not the add-on's own, or is none, were dropped from an answer"
            );
        }
        Ok(answer)
    }

    async fn call<T: DeserializeOwned + Answered>(&self, call: Call) -> Result<T> {
        self.try_call(call)
            .await
            .map_err(|trouble| self.failed(trouble))
    }

    /// What a call that came to `trouble` fails with, having noted what
    /// that says of who is signed in.
    fn failed(&self, trouble: Trouble) -> ProviderError {
        // The core takes this to mean the same.
        if matches!(trouble, Trouble::Said(ProviderError::AuthExpired)) {
            self.note_account(AuthState::Expired);
        }
        self.in_words(trouble)
    }

    /// Notes who is signed in, having heard it.
    fn note_account(&self, state: AuthState) -> AuthState {
        *lock(&self.account) = Some(state.clone());
        state
    }

    /// Who is signed in as far as azmusic's own store knows, for when
    /// the add-on has never said: nobody where nothing is kept for the
    /// source, and a sign-in that could not be confirmed where one is.
    /// What is kept is looked at and dropped. A store that cannot be
    /// read knows of no sign-in.
    async fn as_far_as_is_kept(&self) -> AuthState {
        match self.secrets.load(self.manifest.id.as_str()).await {
            Ok(Some(_)) => AuthState::Expired,
            Ok(None) | Err(_) => AuthState::SignedOut,
        }
    }

    /// Forgets the sign-in without the add-on: takes it out of
    /// azmusic's store, where it is kept under the source's id and
    /// under no other key (see [`keep_secret`]).
    ///
    /// A program that still runs is ended first. It may hold the
    /// sign-in it once read, would go on as that account, and could
    /// have it kept again; one started afresh asks the store. That
    /// holds for a program started while the store is at it too, whose
    /// question waits for its turn.
    ///
    /// Fails in fixed words when the store does.
    async fn forget(&self) -> Result<()> {
        self.end_links();
        let forgotten = tokio::time::timeout(LONGEST_STORE_WAIT, async {
            let _turn = self.store_turn.lock().await;
            // One started since may have been given it before the turn
            // came.
            self.end_links();
            self.secrets.clear(self.manifest.id.as_str()).await
        });
        match forgotten.await {
            Ok(Ok(())) => {
                tracing::info!(
                    source = %self.manifest.id,
                    "the add-on could not be asked to sign out: azmusic forgot its sign-in"
                );
                Ok(())
            }
            Ok(Err(_)) | Err(_) => Err(ProviderError::Other(format!(
                "The {} add-on could not be asked to sign out, and azmusic could not remove the \
                 sign-in it keeps for it.",
                self.manifest.name
            ))),
        }
    }

    /// Ends every program of this source there is, on the spot, the
    /// ones that are being ended gently included.
    fn end_links(&self) {
        let links: Vec<_> = {
            let mut link = lock(&self.link);
            let current = link.link.take();
            current
                .into_iter()
                .chain(link.ending.iter().cloned())
                .collect()
        };
        for open in links {
            open.close();
        }
    }

    /// How long the program still rests before it is started again.
    fn rest_left(&self) -> Duration {
        lock(&self.link).begun.map_or(Duration::ZERO, |at| {
            RESTART_GAP.saturating_sub(at.elapsed())
        })
    }

    /// What the user is told. Fixed words, but for an error the add-on
    /// answered, whose words are its own made plain: nothing of what the
    /// program printed or the system said.
    fn in_words(&self, trouble: Trouble) -> ProviderError {
        let name = &self.manifest.name;
        match trouble {
            Trouble::Said(error) => said(error),
            Trouble::NotStarted => {
                ProviderError::Other(format!("The {name} add-on could not be started."))
            }
            Trouble::Resting => ProviderError::Other(format!(
                "The {name} add-on stopped. azmusic starts it again in a few seconds."
            )),
            Trouble::Stopped => {
                ProviderError::Other(format!("The {name} add-on stopped before it answered."))
            }
            Trouble::Slow => {
                ProviderError::Other(format!("The {name} add-on did not answer in time."))
            }
            Trouble::TooLong => ProviderError::Other(format!(
                "That is more than azmusic can send to the {name} add-on at once."
            )),
            Trouble::Unreadable(method) | Trouble::Refused(method, Refused::Page) => {
                ProviderError::Incompatible(format!(
                    "the {name} add-on's answer to {method} is not one azmusic can read"
                ))
            }
            Trouble::Refused(method, Refused::NotItsOwn) => ProviderError::Incompatible(format!(
                "the {name} add-on answered {method} with something of another source"
            )),
            Trouble::Refused(method, Refused::NoId) => ProviderError::Incompatible(format!(
                "the {name} add-on answered {method} with an id that azmusic does not take"
            )),
            Trouble::Refused(_, Refused::Stream) => ProviderError::Incompatible(format!(
                "the {name} add-on answered a stream that azmusic does not open: it is not at \
                 an https address"
            )),
        }
    }
}

impl Drop for RemoteProvider {
    fn drop(&mut self) {
        let mut link = lock(&self.link);
        if let Some(idler) = link.idler.take() {
            idler.abort();
        }
        if let Some(open) = link.link.take() {
            open.close();
        }
        // Whoever took these lets go of them in time and finds them
        // closed.
        for open in &link.ending {
            open.close();
        }
    }
}

/// Ends the program behind `open` once its source is off and nothing
/// has waited for it for [`IDLE_WHEN_OFF`]. Started only for a source
/// that is off and a program that runs; over when the link is, when it
/// is no longer the provider's, or when the source is on again.
///
/// It keeps time only while nothing waits for the program, and wakes
/// otherwise only when a call begins or ends.
async fn end_when_idle(state: Arc<Mutex<LinkState>>, open: Arc<Open>) {
    let mut ended = open.ended.subscribe();
    let mut in_use = open.in_use.subscribe();
    let idle = loop {
        let wake = {
            let mut link = lock(&state);
            let still_this = link.off
                && link
                    .link
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, &open));
            if !still_this {
                return;
            }
            match open.idle_for() {
                // Taken here, under the lock a call begins under: none
                // can have begun since it was found idle.
                Some(idle) if idle >= IDLE_WHEN_OFF => {
                    link.begun = None;
                    // From here on the link is this task's to end, so
                    // nobody may stop the task: it is no longer listed.
                    // Letting go of the handle stops nothing.
                    link.idler = None;
                    match Taken::off(&state, &mut link) {
                        Some(idle) => break idle,
                        None => return,
                    }
                }
                Some(idle) => Some(Instant::now() + (IDLE_WHEN_OFF - idle)),
                None => None,
            }
        };
        let idle_long_enough = async {
            match wake {
                Some(at) => tokio::time::sleep_until(at).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            () = idle_long_enough => {}
            changed = in_use.changed() => {
                if changed.is_err() {
                    return;
                }
            }
            _ = ended.wait_for(|ended| *ended) => return,
        }
    };
    tracing::info!(
        source = %open.source,
        "ending the program of an add-on that is switched off: nothing was asked of it for a while"
    );
    idle.end().await;
}

/// How an add-on's program is started: no arguments, a process group of
/// its own, its three standard streams this end's, and azmusic's
/// environment but for what says which version of the link is spoken
/// and what only an AppImage's own programs should see.
fn command(program: &Path) -> tokio::process::Command {
    let mut command = tokio::process::Command::new(program);
    command
        .env(PROTOCOL_VARIABLE, PROTOCOL.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    for variable in NOT_INHERITED {
        command.env_remove(variable);
    }
    command
}

/// Starts an add-on's program.
fn start(mut command: tokio::process::Command) -> std::io::Result<Started> {
    let mut child = command.spawn()?;
    match (child.stdin.take(), child.stdout.take()) {
        (Some(stdin), Some(stdout)) => Ok(Started {
            reader: Box::new(stdout),
            writer: Box::new(stdin),
            log: child.stderr.take().map(|log| Box::new(log) as Reader),
            child: Some(child),
        }),
        _ => {
            end_group(child.id());
            Err(std::io::Error::other("the program has no streams"))
        }
    }
}

/// Ends the process group a program was started as the leader of, which
/// takes what it started with it. `leader` is the program's id while it
/// has not been waited for: until then the number cannot have gone to
/// another program.
fn end_group(leader: Option<u32>) {
    let group = leader
        .and_then(|id| i32::try_from(id).ok())
        .and_then(rustix::process::Pid::from_raw);
    if let Some(group) = group {
        // It may have gone by itself a moment ago, which is no failure.
        let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
    }
}

/// Ends the link when the program has ended and the link has not heard
/// of it, which happens when something the program started holds its
/// output open: no end of that output ever comes, and what waits for an
/// answer would wait its whole time.
///
/// No thread and no clock: the system says when a program azmusic
/// started has ended (SIGCHLD, which Tokio listens for already), and
/// only then is the add-on's looked at, without waiting for it, so that
/// its id stays its own and its group's until the link has ended the
/// group. Another program's end wakes this too, for one look.
async fn notice_the_end(open: Arc<Open>) {
    let Ok(mut a_program_ended) = signal(SignalKind::child()) else {
        // Then it is noticed when the next thing is asked.
        return;
    };
    // It may have ended before anyone listened.
    while !open.program_has_ended() {
        if a_program_ended.recv().await.is_none() {
            return;
        }
    }
    // What the program said last may still be on its way, and the end
    // of its output behind that: the reader is given a moment to come
    // to it by itself.
    let mut ended = open.ended.subscribe();
    let heard = tokio::time::timeout(GRACE, ended.wait_for(|ended| *ended)).await;
    if heard.is_err() {
        tracing::debug!(
            source = %open.source,
            "the add-on's program ended and something holds its output open"
        );
    }
    open.close();
}

/// What the writing task is handed.
enum Out {
    /// A line to send.
    Line(String),
    /// Nothing more is coming: close the link from this end.
    End,
}

/// What a call is answered with: the text of what the method answered,
/// as it came, or the add-on's error.
type Answer = Result<Box<RawValue>, ProviderError>;

type Heard = oneshot::Sender<Answer>;

/// How much a link is in use.
#[derive(Debug, Clone, Copy)]
struct InUse {
    /// The calls that wait for an answer.
    calls: usize,
    /// When the last of them ended, or the link was made.
    since: Instant,
}

/// What tells the program's time from azmusic's own, and a program that
/// works from one that is stuck.
///
/// The add-on keeps its sign-in in azmusic's store, and the store may be
/// a keyring that shows the user a prompt and waits for them. While
/// azmusic has yet to answer something the program asked about its
/// secret, it is azmusic that is waited for: that time counts against
/// no call. It is also the only time in which the link is not read (see
/// [`ASKS_WAITING`]), so an answer the program gave and that lies unread
/// is never taken for one it did not give.
///
/// Nothing here keeps time: these are notes, read when a call's own
/// wait runs out.
#[derive(Debug, Clone, Copy)]
struct Pace {
    /// How many lines the program has sent, of any kind: an answer, a
    /// question, what it is, or noise. A call that waited its whole
    /// time while this stood still waited for a program that is stuck.
    lines: u64,
    /// How many things asked about the secret azmusic has yet to
    /// answer.
    asks: usize,
    /// Since when at least one has waited, while one does.
    asked: Instant,
    /// How long azmusic's store was waited for before that, all told.
    store_took: Duration,
}

/// Why the wait for a call's answer was given up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Late {
    /// The program had the whole of the call's time.
    Program,
    /// azmusic's own store was waited for, for longer than a call waits
    /// for it.
    Store,
}

/// A link while one call uses it. Made under the provider's lock, so
/// that whoever looks under that lock and finds the link idle knows no
/// call is about to begin on it.
struct Using(Arc<Open>);

impl Using {
    fn begin(open: Arc<Open>) -> Self {
        open.in_use.send_modify(|in_use| in_use.calls += 1);
        Self(open)
    }
}

impl std::ops::Deref for Using {
    type Target = Open;

    fn deref(&self) -> &Open {
        &self.0
    }
}

impl Drop for Using {
    fn drop(&mut self) {
        self.0.in_use.send_modify(|in_use| {
            in_use.calls = in_use.calls.saturating_sub(1);
            in_use.since = Instant::now();
        });
    }
}

/// A call that waits for the user while it does: for as long as this is
/// kept, its link's program is not taken for stuck.
struct ForTheUser<'a>(&'a Open);

impl<'a> ForTheUser<'a> {
    fn begin(open: &'a Open) -> Self {
        open.for_the_user.fetch_add(1, Ordering::Relaxed);
        Self(open)
    }
}

impl Drop for ForTheUser<'_> {
    fn drop(&mut self) {
        self.0.for_the_user.fetch_sub(1, Ordering::Relaxed);
    }
}

/// One link to an add-on, from when it was made until it ended.
struct Open {
    source: ProviderId,
    /// What is to be sent, in order. Lines go through [`Open::send`],
    /// which counts them.
    out: mpsc::UnboundedSender<Out>,
    /// How many lines wait to be sent.
    unsent: AtomicUsize,
    /// How many calls wait for the program, and since when none does.
    in_use: watch::Sender<InUse>,
    /// How many of them wait for the user: each is a [`ForTheUser`].
    for_the_user: AtomicUsize,
    /// What tells the program's time from azmusic's own.
    pace: watch::Sender<Pace>,
    /// The calls that wait for an answer. `None` once the link has
    /// ended.
    waiting: Mutex<Option<HashMap<u64, Heard>>>,
    /// The program, for as long as it has not been waited for: its id is
    /// its own, and its group's, until then and no longer.
    child: Mutex<Option<Child>>,
    /// The tasks that read and write.
    tasks: Mutex<Vec<AbortHandle>>,
    /// Whether the link has ended.
    ended: watch::Sender<bool>,
}

impl Open {
    fn begin(
        started: Started,
        source: &ProviderId,
        said: Arc<Mutex<Description>>,
        secrets: Arc<dyn SecretStore>,
        store_turn: Arc<tokio::sync::Mutex<()>>,
    ) -> Arc<Self> {
        let (out, lines) = mpsc::unbounded_channel();
        let (asked, asks) = mpsc::channel(ASKS_WAITING);
        let open = Arc::new(Self {
            source: source.clone(),
            out,
            unsent: AtomicUsize::new(0),
            in_use: watch::Sender::new(InUse {
                calls: 0,
                since: Instant::now(),
            }),
            for_the_user: AtomicUsize::new(0),
            pace: watch::Sender::new(Pace {
                lines: 0,
                asks: 0,
                asked: Instant::now(),
                store_took: Duration::ZERO,
            }),
            waiting: Mutex::new(Some(HashMap::new())),
            child: Mutex::new(started.child),
            tasks: Mutex::new(Vec::new()),
            ended: watch::Sender::new(false),
        });
        // Held while the tasks start: one may find the link ended at
        // once, and must then find the others to end them.
        let mut tasks = lock(&open.tasks);
        tasks.push(tokio::spawn(write(open.clone(), started.writer, lines)).abort_handle());
        tasks.push(tokio::spawn(read(open.clone(), started.reader, said, asked)).abort_handle());
        let keeping = keep_secret(open.clone(), secrets, store_turn, asks);
        tasks.push(tokio::spawn(keeping).abort_handle());
        if open.leader().is_some() {
            tasks.push(tokio::spawn(notice_the_end(open.clone())).abort_handle());
        }
        drop(tasks);
        if let Some(log) = started.log {
            // Left to read to the end, whatever becomes of the link:
            // what a program says last is why it ended.
            tokio::spawn(pass_on_log(source.clone(), log));
        }
        open
    }

    fn is_open(&self) -> bool {
        lock(&self.waiting).is_some()
    }

    /// For how long no call has waited for the program. `None` while
    /// one does.
    fn idle_for(&self) -> Option<Duration> {
        let in_use = *self.in_use.borrow();
        (in_use.calls == 0).then(|| in_use.since.elapsed())
    }

    /// Whether a call waits on this link for the user to do something.
    fn waits_for_the_user(&self) -> bool {
        self.for_the_user.load(Ordering::Relaxed) > 0
    }

    /// How many lines the program has sent so far.
    fn lines_heard(&self) -> u64 {
        self.pace.borrow().lines
    }

    /// Notes that the program sent a line.
    fn heard_a_line(&self) {
        self.pace.send_if_modified(|pace| {
            pace.lines += 1;
            false
        });
    }

    /// Notes that the program asked something about its secret, which
    /// azmusic now has to answer.
    fn store_is_asked(&self) {
        self.pace.send_if_modified(|pace| {
            if pace.asks == 0 {
                pace.asked = Instant::now();
            }
            pace.asks += 1;
            false
        });
    }

    /// Notes that azmusic answered one thing asked about the secret.
    /// Whoever waits for the store to be free hears when none is left.
    fn store_has_answered(&self) {
        self.pace.send_if_modified(|pace| {
            pace.asks = pace.asks.saturating_sub(1);
            if pace.asks == 0 {
                pace.store_took += pace.asked.elapsed();
            }
            pace.asks == 0
        });
    }

    /// How long azmusic's store has been waited for on this link, all
    /// told and up to now.
    fn store_took(&self) -> Duration {
        let pace = *self.pace.borrow();
        if pace.asks == 0 {
            pace.store_took
        } else {
            pace.store_took + pace.asked.elapsed()
        }
    }

    /// Waits for a call's answer for `limit` of the program's own time:
    /// what azmusic's store took meanwhile is added, up to
    /// [`LONGEST_STORE_WAIT`]. One timer at a time, and none once this
    /// is over.
    async fn in_time(
        &self,
        limit: Duration,
        answer: &mut oneshot::Receiver<Answer>,
    ) -> Result<Result<Answer, oneshot::error::RecvError>, Late> {
        let asked = Instant::now();
        let took_before = self.store_took();
        let longest = asked + limit + LONGEST_STORE_WAIT;
        let mut store = self.pace.subscribe();
        let mut until = asked + limit;
        loop {
            if let Ok(heard) = tokio::time::timeout_at(until, &mut *answer).await {
                return Ok(heard);
            }
            if until >= longest {
                return Err(Late::Store);
            }
            // While the store is asked the program's time stands still,
            // and how long that goes on is not known until it has
            // answered.
            tokio::select! {
                heard = &mut *answer => return Ok(heard),
                _ = store.wait_for(|pace| pace.asks == 0) => {}
                () = tokio::time::sleep_until(longest) => return Err(Late::Store),
            }
            let took = self.store_took().saturating_sub(took_before);
            let due = (asked + limit + took).min(longest);
            if due <= until {
                return Err(Late::Program);
            }
            until = due;
        }
    }

    /// The program's id while it has not been waited for.
    fn leader(&self) -> Option<u32> {
        lock(&self.child).as_ref().and_then(Child::id)
    }

    /// Whether the program has ended without the link having noticed,
    /// which happens when something it started still holds its output
    /// open. Asked without waiting for the program, so that its id stays
    /// its own.
    fn program_has_ended(&self) -> bool {
        use rustix::process::{Pid, WaitId, WaitIdOptions, waitid};
        let Some(leader) = self
            .leader()
            .and_then(|id| i32::try_from(id).ok())
            .and_then(Pid::from_raw)
        else {
            return false;
        };
        let look = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
        matches!(waitid(WaitId::Pid(leader), look), Ok(Some(_)))
    }

    /// Ends the program's group and does nothing else about it.
    fn end_group_now(&self) {
        // Under the lock the program is collected under: its id is
        // still its own.
        let child = lock(&self.child);
        end_group(child.as_ref().and_then(Child::id));
    }

    /// Lists a call as waiting. `None` when the link has ended.
    fn expect(&self, id: u64) -> Option<oneshot::Receiver<Answer>> {
        let (heard, hear) = oneshot::channel();
        lock(&self.waiting).as_mut()?.insert(id, heard);
        Some(hear)
    }

    /// Hands an answer to whoever waits for it. Nobody may: the wait may
    /// have been given up.
    fn heard(&self, id: u64, result: Answer) {
        let heard = lock(&self.waiting)
            .as_mut()
            .and_then(|waiting| waiting.remove(&id));
        match heard {
            Some(heard) => {
                let _ = heard.send(result);
            }
            None => tracing::trace!(source = %self.source, id, "an answer nobody waits for"),
        }
    }

    /// Queues a line for the add-on. `false` when the link has ended,
    /// which it does here when the add-on has left too many unread.
    fn send(&self, line: String) -> bool {
        if self.unsent.fetch_add(1, Ordering::Relaxed) >= MOST_UNSENT {
            if self.is_open() {
                tracing::warn!(
                    source = %self.source,
                    "the add-on does not read what azmusic sends it, and is ended"
                );
            }
            self.close();
            return false;
        }
        self.out.send(Out::Line(line)).is_ok()
    }

    fn say(&self, message: &ToAddOn) {
        if let Some(line) = line_of(message) {
            self.send(line);
        }
    }

    /// Ends the link: whoever waits hears that it has, the program and
    /// everything it started is ended, and the tasks stop. Does nothing
    /// the second time.
    fn close(&self) {
        // Dropped, which is how every wait hears.
        let waiting = lock(&self.waiting).take();
        drop(waiting);
        if let Some(mut child) = lock(&self.child).take() {
            // In this order: the id is the program's only until it has
            // been waited for.
            end_group(child.id());
            match tokio::runtime::Handle::try_current() {
                Ok(runtime) => {
                    runtime.spawn(async move {
                        let _ = child.wait().await;
                    });
                }
                // With no runtime left, Tokio keeps it until it can.
                Err(_) => drop(child),
            }
            tracing::debug!(source = %self.source, "the add-on's program was ended");
        }
        for task in lock(&self.tasks).drain(..) {
            task.abort();
        }
        self.ended.send_replace(true);
    }
}

/// A call that is waited for. Given up, it is taken off the list and the
/// add-on is told that its answer is no longer wanted.
struct Waiting<'a> {
    open: &'a Open,
    id: u64,
    heard: bool,
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        if self.heard {
            return;
        }
        let listed = lock(&self.open.waiting)
            .as_mut()
            .is_some_and(|waiting| waiting.remove(&self.id).is_some());
        if listed {
            tracing::trace!(source = %self.open.source, id = self.id, "a call is given up");
            self.open.say(&ToAddOn::Cancel { cancel: self.id });
        }
    }
}

/// Sends what there is to send, in order.
async fn write(open: Arc<Open>, mut writer: Writer, mut lines: mpsc::UnboundedReceiver<Out>) {
    while let Some(Out::Line(mut line)) = lines.recv().await {
        open.unsent.fetch_sub(1, Ordering::Relaxed);
        line.push('\n');
        let sent = async {
            writer.write_all(line.as_bytes()).await?;
            writer.flush().await
        };
        if sent.await.is_err() {
            tracing::debug!(source = %open.source, "the add-on no longer listens");
            open.close();
            return;
        }
    }
    // Told to end: the add-on sees its input close, which is how it
    // knows to end too.
    let _ = writer.shutdown().await;
}

/// Hears what the add-on sends until it sends no more.
async fn read(
    open: Arc<Open>,
    reader: Reader,
    said: Arc<Mutex<Description>>,
    asked: mpsc::Sender<(u64, SecretAsk)>,
) {
    let mut reader = BufReader::new(reader);
    let mut line = Vec::new();
    loop {
        match read_line(&mut reader, LINE_LIMIT, TooLong::Stop, &mut line).await {
            // Whatever it says, a program that says something is not
            // stuck.
            Ok(Line::Whole) => open.heard_a_line(),
            Ok(Line::End) => {
                tracing::debug!(source = %open.source, "the add-on closed the link");
                break;
            }
            Ok(Line::Cut) => {
                tracing::warn!(
                    source = %open.source,
                    "the add-on sent a line longer than the link allows, and is ended"
                );
                break;
            }
            Err(error) => {
                tracing::debug!(source = %open.source, error = %error.kind(), "the link broke");
                break;
            }
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        match read_for_azmusic(&line) {
            Ok(FromAddOn::Hello(description) | FromAddOn::Changed(description)) => {
                tracing::trace!(source = %open.source, "the add-on said what it is");
                *lock(&said) = links::tidied(description);
            }
            Ok(FromAddOn::Answer { id, result }) => open.heard(id, result),
            Ok(FromAddOn::Ask {
                ask,
                secret: SecretAsk::Set(secret),
            }) if secret.len() > SECRET_LIMIT => {
                drop(secret);
                open.say(&ToAddOn::Answer {
                    answer: ask,
                    result: Err("That is too long for azmusic to keep as a sign-in.".into()),
                });
            }
            Ok(FromAddOn::Ask { ask, secret }) => {
                // From here until it is answered, it is azmusic that is
                // waited for.
                open.store_is_asked();
                // Waited for: while the store is busy and a few more
                // wait, nothing is read, and the add-on's pipe fills.
                // No call's time runs meanwhile.
                let _ = asked.send((ask, secret)).await;
            }
            Err(Unread::Answer(id)) => open.heard(
                id,
                Err(ProviderError::Incompatible(
                    "the add-on's answer is not one azmusic can read".into(),
                )),
            ),
            Err(Unread::Ask(answer)) => open.say(&ToAddOn::Answer {
                answer,
                result: Err("azmusic could not read what the add-on asked".into()),
            }),
            Err(_) => tracing::debug!(
                source = %open.source,
                "a line from the add-on was no message and is passed over"
            ),
        }
    }
    open.close();
}

/// Answers what the add-on asks about its secret, one thing after
/// another, so that what was kept first is kept first.
async fn keep_secret(
    open: Arc<Open>,
    secrets: Arc<dyn SecretStore>,
    store_turn: Arc<tokio::sync::Mutex<()>>,
    mut asks: mpsc::Receiver<(u64, SecretAsk)>,
) {
    let key = open.source.to_string();
    while let Some((answer, secret)) = asks.recv().await {
        let turn = store_turn.lock().await;
        // Ended while it waited, perhaps so that the sign-in could be
        // forgotten: nothing more is kept for it.
        if !open.is_open() {
            return;
        }
        let result = match secret {
            SecretAsk::Get(()) => secrets.load(&key).await,
            SecretAsk::Set(secret) => secrets.save(&key, &secret).await.map(|()| None),
            SecretAsk::Delete(()) => secrets.clear(&key).await.map(|()| None),
        };
        drop(turn);
        let result = result.map_err(|error| error.0);
        match line_of(&ToAddOn::Answer { answer, result }) {
            Some(line) => {
                open.send(line);
            }
            None => open.say(&ToAddOn::Answer {
                answer,
                result: Err("what is kept is too long to send".into()),
            }),
        }
        open.store_has_answered();
    }
}

/// Passes the program's log on to azmusic's, a line at a time and no
/// more of a line than [`LOG_LINE`].
async fn pass_on_log(source: ProviderId, log: Reader) {
    let mut reader = BufReader::new(log);
    let mut line = Vec::new();
    loop {
        match read_line(&mut reader, LOG_LINE, TooLong::SkipTheRest, &mut line).await {
            Ok(Line::Whole | Line::Cut) => {}
            Ok(Line::End) | Err(_) => return,
        }
        // Nothing that would steer a terminal the log is read in.
        let mut said = String::from_utf8_lossy(&line).into_owned();
        plain(&mut said, Words::Log);
        let said = said.trim_end();
        if !said.is_empty() {
            tracing::debug!(source = %source, "{said}");
        }
    }
}

#[async_trait]
impl Provider for RemoteProvider {
    fn id(&self) -> &ProviderId {
        &self.manifest.id
    }

    fn display_name(&self) -> &str {
        &self.manifest.name
    }

    /// An add-on, which azmusic knows for itself: what the program would
    /// say of its own provider is not asked for, so none can pass for a
    /// source that came with azmusic.
    fn kind(&self) -> SourceKind {
        SourceKind::AddOn
    }

    fn capabilities(&self) -> Capabilities {
        lock(&self.said).capabilities.clone()
    }

    fn link_target(&self, url: &str) -> Option<LinkTarget> {
        links::target(&lock(&self.said).links, &self.manifest.id, url)
    }

    /// What the add-on says it needs. An add-on whose program cannot be
    /// started at all is itself what is missing.
    async fn requirements(&self) -> Vec<Requirement> {
        match self.try_call(Call::Requirements {}).await {
            Ok(requirements) => requirements,
            Err(Trouble::NotStarted) => vec![Requirement {
                name: format!("{} add-on", self.manifest.name),
                purpose: format!("playing from {}", self.manifest.name),
                state: RequirementState::Broken,
                version: Some(self.manifest.version.clone()),
                location: Some(self.manifest.program.clone()),
                note: None,
                advice: "Its program could not be started. Install the add-on again, or switch \
                         the source off."
                    .into(),
            }],
            Err(_) => Vec::new(),
        }
    }

    fn notice(&self) -> Option<String> {
        self.manifest.notice.clone()
    }

    fn track_url(&self, track: &TrackId) -> Option<String> {
        if track.provider() != &self.manifest.id {
            return None;
        }
        let pattern = lock(&self.said).track_url.clone()?;
        links::track_url(&pattern, track.raw())
    }

    async fn playback(&self, track: &TrackId, options: &ResolveOptions) -> Result<Playback> {
        self.call(Call::Playback {
            track: track.clone(),
            options: options.clone(),
        })
        .await
        .map(Playback::Stream)
    }

    async fn save(
        &self,
        track: &Track,
        target: &SaveTarget,
        options: &ResolveOptions,
    ) -> Result<SavedFile> {
        self.call(Call::Save {
            track: Box::new(track.clone()),
            target: target.clone(),
            options: options.clone(),
        })
        .await
    }

    fn save_notice(&self) -> Option<String> {
        lock(&self.said).save_notice.clone()
    }

    /// Who is signed in, as the add-on says. This cannot fail, and the
    /// core asks it as azmusic starts and believes the answer for the
    /// whole session, so when the add-on does not say, the answer is
    /// the least wrong one there is:
    ///
    /// - what was last heard, if anything was: the add-on's own answer,
    ///   or what a sign-in or sign-out that worked made of it. A program
    ///   that ended has not signed anyone out; the sign-in is kept by
    ///   azmusic.
    /// - when nothing was ever heard and the trouble is the link's (the
    ///   program ended, rests after ending, or was late), the rest is
    ///   waited out (ten seconds at most) and the add-on asked once
    ///   more, with the whole of a call's time again. The core asks its
    ///   sources side by side, so this holds up no other.
    /// - when that fails too, or the program cannot be started, or what
    ///   it answered is no answer: what azmusic's own store says. With
    ///   nothing kept for the source nobody is signed in, and that is
    ///   then right, since an add-on keeps its sign-in nowhere else.
    ///   With a sign-in kept, it is one that could not be confirmed:
    ///   [`AuthState::Expired`], under which the window offers to sign
    ///   in again and to forget the sign-in. Never "nobody" while a
    ///   sign-in is kept.
    ///
    /// The last of these is a guess the core keeps until something
    /// asks again; it is not noted here as heard.
    async fn auth_state(&self) -> AuthState {
        let trouble = match self.try_call(Call::AuthState {}).await {
            Ok(state) => return self.note_account(state),
            Err(trouble) => trouble,
        };
        if let Some(last) = lock(&self.account).clone() {
            return last;
        }
        if matches!(trouble, Trouble::Resting | Trouble::Stopped | Trouble::Slow) {
            tokio::time::sleep(self.rest_left()).await;
            if let Ok(state) = self.try_call(Call::AuthState {}).await {
                return self.note_account(state);
            }
            // A sign-in may have worked meanwhile.
            if let Some(last) = lock(&self.account).clone() {
                return last;
            }
        }
        self.as_far_as_is_kept().await
    }

    async fn sign_in(&self, credentials: Credentials) -> Result<Account> {
        let account: Account = self.call(Call::SignIn { credentials }).await?;
        self.note_account(AuthState::SignedIn(account.clone()));
        Ok(account)
    }

    /// Signs out, which the add-on does: it may have more to do than
    /// forget, such as telling its service. When it cannot be asked, or
    /// does not say (it cannot be started, rests after ending, ended or
    /// was late), azmusic forgets the sign-in itself: the user can
    /// always be rid of one, whatever became of the program. The
    /// service is then told nothing. An error of the add-on's own is
    /// passed on, and what is kept is left to it.
    async fn sign_out(&self) -> Result<()> {
        match self.try_call::<()>(Call::SignOut {}).await {
            Ok(()) => {}
            Err(trouble) if trouble.is_the_links() => self.forget().await?,
            Err(trouble) => return Err(self.failed(trouble)),
        }
        self.note_account(AuthState::SignedOut);
        Ok(())
    }

    fn sign_in_methods(&self) -> Vec<SignInMethod> {
        lock(&self.said).sign_in_methods.clone()
    }

    async fn sign_in_link(&self) -> Result<LinkSignIn> {
        let link: LinkSignIn = self.call(Call::SignInLink {}).await?;
        *lock(&self.sign_in_lasts) = Some(link.expires_in);
        Ok(link)
    }

    async fn sign_in_page(&self) -> Result<String> {
        let WebPage(page) = self.call(Call::SignInPage {}).await?;
        Ok(page)
    }

    async fn home(&self) -> Result<Page> {
        self.call(Call::Home {}).await
    }

    async fn explore(&self) -> Result<Page> {
        self.call(Call::Explore {}).await
    }

    async fn moods(&self) -> Result<Page> {
        self.call(Call::Moods {}).await
    }

    async fn category(&self, id: &CategoryId) -> Result<Page> {
        self.call(Call::Category { id: id.clone() }).await
    }

    async fn search(&self, query: &SearchQuery) -> Result<SearchResults> {
        self.call(Call::Search {
            query: query.clone(),
        })
        .await
    }

    async fn search_suggestions(&self, prefix: &str) -> Result<Vec<SearchSuggestion>> {
        self.call(Call::SearchSuggestions {
            prefix: prefix.to_owned(),
        })
        .await
    }

    async fn track(&self, id: &TrackId) -> Result<Track> {
        self.call(Call::Track { id: id.clone() }).await
    }

    async fn album(&self, id: &AlbumId) -> Result<(Album, Vec<Track>)> {
        self.call(Call::Album { id: id.clone() }).await
    }

    async fn artist(&self, id: &ArtistId) -> Result<(Artist, Page)> {
        self.call(Call::Artist { id: id.clone() }).await
    }

    async fn playlist(&self, id: &PlaylistId) -> Result<(Playlist, Vec<Track>)> {
        self.call(Call::Playlist { id: id.clone() }).await
    }

    async fn library(&self, section: LibrarySection) -> Result<Vec<Item>> {
        self.call(Call::Library { section }).await
    }

    async fn rate(&self, track: &TrackId, status: LikeStatus) -> Result<()> {
        self.call(Call::Rate {
            track: track.clone(),
            status,
        })
        .await
    }

    async fn playlist_add(&self, playlist: &PlaylistId, tracks: &[TrackId]) -> Result<()> {
        self.call(Call::PlaylistAdd {
            playlist: playlist.clone(),
            tracks: tracks.to_vec(),
        })
        .await
    }

    async fn playlist_remove(&self, playlist: &PlaylistId, tracks: &[TrackId]) -> Result<()> {
        self.call(Call::PlaylistRemove {
            playlist: playlist.clone(),
            tracks: tracks.to_vec(),
        })
        .await
    }

    async fn playlist_create(&self, new: &NewPlaylist) -> Result<Playlist> {
        self.call(Call::PlaylistCreate { new: new.clone() }).await
    }

    async fn playlist_edit(
        &self,
        playlist: &PlaylistId,
        title: Option<&str>,
        description: Option<&str>,
    ) -> Result<()> {
        self.call(Call::PlaylistEdit {
            playlist: playlist.clone(),
            title: title.map(str::to_owned),
            description: description.map(str::to_owned),
        })
        .await
    }

    async fn playlist_delete(&self, playlist: &PlaylistId) -> Result<()> {
        self.call(Call::PlaylistDelete {
            playlist: playlist.clone(),
        })
        .await
    }

    async fn report_played(&self, track: &TrackId) -> Result<()> {
        self.call(Call::ReportPlayed {
            track: track.clone(),
        })
        .await
    }

    async fn lyrics(&self, track: &TrackId) -> Result<Option<Lyrics>> {
        self.call(Call::Lyrics {
            track: track.clone(),
        })
        .await
    }

    async fn comments(&self, track: &TrackId, more: Option<&str>) -> Result<Comments> {
        self.call(Call::Comments {
            track: track.clone(),
            more: more.map(str::to_owned),
        })
        .await
    }

    async fn podcast(&self, id: &PodcastId) -> Result<(Podcast, Vec<Episode>)> {
        self.call(Call::Podcast { id: id.clone() }).await
    }

    async fn radio(&self, seed: &TrackId) -> Result<Vec<Track>> {
        self.call(Call::Radio { seed: seed.clone() }).await
    }

    fn server_sign_in(&self) -> ServerSignIn {
        lock(&self.said).server_sign_in
    }

    /// Asked of the add-on each time: what there is to pick from is
    /// whatever its look finds now. The core asks only when the user
    /// does.
    async fn sign_in_choices(&self) -> Result<Vec<SignInChoice>> {
        self.call(Call::SignInChoices {}).await
    }

    /// Every part there is for an add-on that does not say, as with a
    /// provider that does not.
    fn library_sections(&self) -> Vec<LibrarySection> {
        lock(&self.said)
            .library_sections
            .clone()
            .unwrap_or_else(|| LibrarySection::ALL.to_vec())
    }

    fn categories_name(&self) -> Option<String> {
        lock(&self.said).categories_name.clone()
    }

    async fn set_subscribed(&self, podcast: &PodcastId, on: bool) -> Result<()> {
        self.call(Call::SetSubscribed {
            podcast: podcast.clone(),
            on,
        })
        .await
    }

    async fn resume_at(&self, track: &TrackId) -> Result<Option<Duration>> {
        self.call(Call::ResumeAt {
            track: track.clone(),
        })
        .await
    }

    async fn note_position(&self, track: &TrackId, heard: Listened) -> Result<()> {
        self.call(Call::NotePosition {
            track: track.clone(),
            heard,
        })
        .await
    }

    async fn import_subscriptions(&self, list: &[u8]) -> Result<Imported> {
        self.call(Call::ImportSubscriptions {
            list: list.to_vec(),
        })
        .await
    }

    fn search_hint(&self) -> Option<String> {
        lock(&self.said).search_hint.clone()
    }
}

#[cfg(test)]
impl RemoteProvider {
    /// A source whose link is made by `start`, each time one is wanted.
    pub(crate) fn started_by(
        manifest: Manifest,
        secrets: Arc<dyn SecretStore>,
        start: impl Fn() -> std::io::Result<(Reader, Writer)> + Send + Sync + 'static,
    ) -> Self {
        let start = move || {
            let (reader, writer) = start()?;
            Ok(Started {
                reader,
                writer,
                log: None,
                child: None,
            })
        };
        Self::with_start(manifest, secrets, Box::new(start))
    }

    /// Who is signed in, as last heard and with nobody asked.
    pub(crate) fn last_heard(&self) -> Option<AuthState> {
        lock(&self.account).clone()
    }

    /// A source whose program is started as an add-on's is, says
    /// nothing, starts a program of its own and does not end when its
    /// input closes: nothing gentle ends it, and ending it alone leaves
    /// what it started. No file is written for it, so starting it
    /// beside other tests is no trouble.
    pub(crate) fn that_stays(manifest: Manifest, secrets: Arc<dyn SecretStore>) -> Self {
        let start = || {
            let mut command = command(Path::new("/bin/sh"));
            command.arg("-c").arg("sleep 600 & exec sleep 600");
            start(command)
        };
        Self::with_start(manifest, secrets, Box::new(start))
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use super::*;

    #[test]
    fn the_program_is_told_the_links_version_and_not_that_it_is_an_appimage() {
        let command = command(Path::new("/nowhere/add-on"));
        let command = command.as_std();
        assert_eq!(command.get_program(), "/nowhere/add-on");
        assert_eq!(command.get_args().count(), 0);
        let changed: Vec<_> = command.get_envs().collect();
        assert!(
            changed.contains(&(OsStr::new("AZMUSIC_SOURCE_PROTOCOL"), Some(OsStr::new("1")))),
            "{changed:?}"
        );
        for gone in ["APPIMAGE", "APPDIR", "ARGV0", "OWD"] {
            assert!(
                changed.contains(&(OsStr::new(gone), None)),
                "{gone}: {changed:?}"
            );
        }
        assert_eq!(changed.len(), 5);
    }
}
