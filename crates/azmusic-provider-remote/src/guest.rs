// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The add-on's end of the link: a [`Provider`] served to azmusic.
//!
//! ```no_run
//! # use std::sync::Arc;
//! # use azmusic_provider::{Provider, SecretStore};
//! # use azmusic_provider_remote::{About, Link};
//! # fn my_provider(_: Arc<dyn SecretStore>) -> Arc<dyn Provider> { unimplemented!() }
//! #[tokio::main(flavor = "current_thread")]
//! async fn main() -> std::io::Result<()> {
//!     let link = Link::stdio();
//!     let provider = my_provider(link.secrets());
//!     link.serve(provider, About::default()).await
//! }
//! ```
//!
//! **One thread is enough**, which is what `current_thread` asks for.
//! Tokio's default runtime starts a thread for every processor, and
//! every thread that stays costs the user a heap of its own for as long
//! as the source is on. Take the default only for a reason.
//!
//! The program's standard output is the link from then on: nothing else
//! may be printed there. Its log goes to standard error, which azmusic
//! passes on to its own at debug level.
//!
//! When `serve` comes back, azmusic has closed the link or is gone:
//! end the program then, and whatever it started.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use async_trait::async_trait;
use azmusic_provider::{Playback, Provider, ProviderError, SecretError, SecretStore};
use serde::Serialize;
use serde_json::value::RawValue;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot};
use tokio::task::AbortHandle;

use crate::lines::{Line, TooLong, read_line};
use crate::wire::{
    Call, Description, LINE_LIMIT, LinkPattern, SECRET_LIMIT, SecretAsk, ToAddOn, ToAzmusic,
    Unread, answer_line, line_of, read_for_add_on,
};

/// What `hello` says of a provider that the [`Provider`] interface only
/// answers as functions, which cannot be asked over the link: an add-on
/// writes the patterns down and azmusic works the addresses out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct About {
    /// The address of a track's own page, with `{id}` where the track's
    /// id goes: what [`Provider::track_url`] would answer. Always
    /// `https`.
    pub track_url: Option<String>,
    /// The addresses of the service's own pages: what
    /// [`Provider::link_target`] would know.
    pub links: Vec<LinkPattern>,
}

/// The link to azmusic, from the add-on's end.
///
/// Made first, so that the provider can be given [`Link::secrets`];
/// nothing is read or written until [`Link::serve`].
pub struct Link<R, W> {
    reader: R,
    writer: W,
    lines: mpsc::UnboundedReceiver<String>,
    asks: Arc<Asks>,
}

impl<R, W> std::fmt::Debug for Link<R, W> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Link").finish_non_exhaustive()
    }
}

impl Link<tokio::io::Stdin, tokio::io::Stdout> {
    /// The link azmusic starts an add-on with: the program's standard
    /// input and output. Call it inside a Tokio runtime.
    pub fn stdio() -> Self {
        Self::new(tokio::io::stdin(), tokio::io::stdout())
    }
}

impl<R, W> Link<R, W>
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    /// A link over anything that can be read from and written to, which
    /// is how a test joins the two ends with no program between them.
    pub fn new(reader: R, writer: W) -> Self {
        let (out, lines) = mpsc::unbounded_channel();
        Self {
            reader,
            writer,
            lines,
            asks: Arc::new(Asks {
                out,
                next: AtomicU64::new(1),
                waiting: Mutex::new(Some(HashMap::new())),
            }),
        }
    }

    /// The one secret azmusic keeps for this source, in the store the
    /// user chose: where a provider keeps its sign-in. An add-on keeps
    /// none anywhere else.
    ///
    /// There is one secret, whatever key it is asked for under, and it
    /// is no longer than [`SECRET_LIMIT`](crate::SECRET_LIMIT). azmusic
    /// answers one thing at a time and reads nothing else of the link
    /// while more than a few wait, so a provider asks when a sign-in
    /// changes and not at every call. What is
    /// asked before [`Link::serve`] runs is answered once it does, so a
    /// provider must not wait for a secret before it is served.
    pub fn secrets(&self) -> Arc<dyn SecretStore> {
        self.asks.clone()
    }

    /// Serves `provider` to azmusic until azmusic ends the link: says
    /// what it is, answers every call with the method of that name, and
    /// says again what it is whenever a call has changed that. Calls run
    /// side by side, and one azmusic no longer wants is dropped where it
    /// waits.
    ///
    /// Comes back with `Ok` when azmusic has closed the link, which is
    /// when the program should end, and with the fault when the link
    /// broke.
    pub async fn serve(self, provider: Arc<dyn Provider>, about: About) -> std::io::Result<()> {
        let Self {
            reader,
            writer,
            lines,
            asks,
        } = self;
        let serving = Arc::new(Serving {
            provider,
            about,
            out: asks.out.clone(),
            said: Mutex::new(Description::default()),
            running: Mutex::new(HashMap::new()),
            begun: AtomicU64::new(0),
        });
        let hello = serving.describe();
        *lock(&serving.said) = hello.clone();
        let hello = line_of(&ToAzmusic::Hello(hello))
            .ok_or_else(|| std::io::Error::other("what the provider is does not fit on a line"))?;

        let mut writing = tokio::spawn(write(writer, hello, lines));
        // However this ends, and also when it is dropped where it waits.
        let _ending = Ending {
            writing: writing.abort_handle(),
            serving: serving.clone(),
            asks: asks.clone(),
        };
        tokio::select! {
            ended = read(reader, &serving, &asks) => ended,
            // Nothing can be said any more, so nothing need be heard.
            _ = &mut writing => Err(std::io::ErrorKind::BrokenPipe.into()),
        }
    }
}

/// What serving leaves running, to be ended with it: nobody is left to
/// hear an answer, or to answer.
struct Ending {
    writing: AbortHandle,
    serving: Arc<Serving>,
    asks: Arc<Asks>,
}

impl Drop for Ending {
    fn drop(&mut self) {
        self.writing.abort();
        for (_, (_, call)) in lock(&self.serving.running).drain() {
            call.abort();
        }
        self.asks.close();
    }
}

/// What the tasks of a served provider share.
struct Serving {
    provider: Arc<dyn Provider>,
    about: About,
    /// Lines for azmusic, in the order they are to be sent.
    out: mpsc::UnboundedSender<String>,
    /// What azmusic was last told the provider is.
    said: Mutex<Description>,
    /// The calls that are being answered, by their numbers, to give one
    /// up: for each which task it is ([`Serving::begun`]) and its handle.
    running: Mutex<HashMap<u64, (u64, AbortHandle)>>,
    /// How many calls were begun, which numbers the tasks.
    begun: AtomicU64,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Serving {
    /// What the provider is, now.
    fn describe(&self) -> Description {
        Description {
            capabilities: self.provider.capabilities(),
            sign_in_methods: self.provider.sign_in_methods(),
            save_notice: self.provider.save_notice(),
            track_url: self.about.track_url.clone(),
            links: self.about.links.clone(),
            server_sign_in: self.provider.server_sign_in(),
            library_sections: Some(self.provider.library_sections()),
            categories_name: self.provider.categories_name(),
            search_hint: self.provider.search_hint(),
        }
    }

    /// Tells azmusic what the provider is, if that is no longer what it
    /// was told.
    fn say_what_changed(&self) {
        // Looked at and said in one go: of two calls that end together,
        // the one that looked later must not be the one heard first.
        let mut said = lock(&self.said);
        let now = self.describe();
        if *said != now {
            if let Some(line) = line_of(&ToAzmusic::Changed(now.clone())) {
                let _ = self.out.send(line);
            }
            *said = now;
        }
    }

    fn send(&self, id: u64, result: Written) {
        let line = answer_line(id, &result).or_else(|| {
            tracing::warn!(id, "an answer was too long for the link");
            let too_long =
                ProviderError::Other("the answer was too long to send to azmusic".into());
            answer_line(id, &Err(too_long))
        });
        if let Some(line) = line {
            let _ = self.out.send(line);
        }
    }
}

/// Writes `hello`, then every line that comes, each as it comes.
async fn write<W: AsyncWrite + Unpin>(
    mut writer: W,
    hello: String,
    mut lines: mpsc::UnboundedReceiver<String>,
) -> std::io::Result<()> {
    let mut next = Some(hello);
    while let Some(mut line) = next {
        line.push('\n');
        writer.write_all(line.as_bytes()).await?;
        writer.flush().await?;
        next = lines.recv().await;
    }
    Ok(())
}

/// Reads what azmusic sends until it sends no more.
async fn read<R: AsyncRead + Unpin>(
    reader: R,
    serving: &Arc<Serving>,
    asks: &Asks,
) -> std::io::Result<()> {
    let mut reader = BufReader::new(reader);
    let mut line = Vec::new();
    loop {
        match read_line(&mut reader, LINE_LIMIT, TooLong::Stop, &mut line).await? {
            Line::Whole => {}
            Line::End => return Ok(()),
            Line::Cut => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "azmusic sent a line longer than the link allows",
                ));
            }
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        match read_for_add_on(&line) {
            Ok(ToAddOn::Call { id, call }) => begin(serving, id, call),
            Ok(ToAddOn::Cancel { cancel }) => {
                if let Some((_, call)) = lock(&serving.running).remove(&cancel) {
                    tracing::trace!(id = cancel, "a call is given up");
                    call.abort();
                }
            }
            Ok(ToAddOn::Answer { answer, result }) => {
                asks.answered(answer, result.map_err(SecretError));
            }
            Err(Unread::Call { id, method }) => {
                // A method of a newer azmusic, most likely.
                tracing::debug!(id, "a call was not one this add-on knows");
                let method: String = method.chars().take(40).collect();
                serving.send(
                    id,
                    Err(ProviderError::Other(format!(
                        "this add-on does not know how to answer {method:?}"
                    ))),
                );
            }
            Err(Unread::Answered(answer)) => asks.answered(
                answer,
                Err(SecretError(
                    "azmusic's answer about the kept sign-in could not be read".into(),
                )),
            ),
            Err(_) => tracing::debug!("a line from azmusic was no message and is passed over"),
        }
    }
}

/// Starts answering one call, as a task of its own.
fn begin(serving: &Arc<Serving>, id: u64, call: Call) {
    let method = call.name();
    tracing::trace!(id, method, "called");
    let task_number = serving.begun.fetch_add(1, Ordering::Relaxed);
    let task = {
        let serving = serving.clone();
        async move {
            let mut answering = Answering {
                serving: &serving,
                id,
                task_number,
                answered: false,
            };
            let result = answer(serving.provider.as_ref(), call).await;
            // First what the call changed, so that azmusic knows what
            // the provider now is by the time it has the answer.
            serving.say_what_changed();
            serving.send(id, result);
            answering.answered = true;
        }
    };
    // Held while the task starts: it may be over before it is listed,
    // and would then stay listed for ever.
    let mut running = lock(&serving.running);
    let started = tokio::spawn(task);
    if let Some((_, same)) = running.insert(id, (task_number, started.abort_handle())) {
        // Two calls of one number: only the later one can be answered.
        same.abort();
    }
}

/// A call being answered. Takes it off the list when it is over, however
/// it ended, and says so when the provider gave way under it.
struct Answering<'a> {
    serving: &'a Serving,
    id: u64,
    task_number: u64,
    answered: bool,
}

impl Drop for Answering<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() && !self.answered {
            self.serving.send(
                self.id,
                Err(ProviderError::Other(
                    "the add-on failed while it worked on this".into(),
                )),
            );
        }
        let mut running = lock(&self.serving.running);
        // Not a later call of the same number that took this one's place.
        if running
            .get(&self.id)
            .is_some_and(|(task_number, _)| *task_number == self.task_number)
        {
            running.remove(&self.id);
        }
    }
}

/// What a call is answered with: the text of what the method answered,
/// or its error.
type Written = Result<Box<RawValue>, ProviderError>;

/// An answer as it is sent: written once, as text, and not by way of a
/// tree of JSON values that a long answer would be several times the
/// size of.
fn written<T: Serialize>(answer: T) -> Written {
    serde_json::value::to_raw_value(&answer).map_err(|_| {
        ProviderError::Other("the add-on's answer could not be written for azmusic".into())
    })
}

/// A method's own answer, written.
fn sent<T: Serialize>(answer: Result<T, ProviderError>) -> Written {
    answer.and_then(written)
}

/// Asks the provider what a call asks.
async fn answer(provider: &dyn Provider, call: Call) -> Written {
    match call {
        Call::Playback { track, options } => match provider.playback(&track, &options).await? {
            Playback::Stream(stream) => written(stream),
            Playback::Session(_) => Err(ProviderError::Other(
                "This source plays in a player of its own, which an add-on cannot hand to azmusic."
                    .into(),
            )),
        },
        Call::Save {
            track,
            target,
            options,
        } => sent(provider.save(&track, &target, &options).await),
        Call::AuthState {} => written(provider.auth_state().await),
        Call::SignIn { credentials } => sent(provider.sign_in(credentials).await),
        Call::SignOut {} => sent(provider.sign_out().await),
        Call::SignInLink {} => sent(provider.sign_in_link().await),
        Call::SignInPage {} => sent(provider.sign_in_page().await),
        Call::Requirements {} => written(provider.requirements().await),
        Call::Home {} => sent(provider.home().await),
        Call::Explore {} => sent(provider.explore().await),
        Call::Moods {} => sent(provider.moods().await),
        Call::Category { id } => sent(provider.category(&id).await),
        Call::Search { query } => sent(provider.search(&query).await),
        Call::SearchSuggestions { prefix } => sent(provider.search_suggestions(&prefix).await),
        Call::Track { id } => sent(provider.track(&id).await),
        Call::Album { id } => sent(provider.album(&id).await),
        Call::Artist { id } => sent(provider.artist(&id).await),
        Call::Playlist { id } => sent(provider.playlist(&id).await),
        Call::Library { section } => sent(provider.library(section).await),
        Call::Rate { track, status } => sent(provider.rate(&track, status).await),
        Call::PlaylistAdd { playlist, tracks } => {
            sent(provider.playlist_add(&playlist, &tracks).await)
        }
        Call::PlaylistRemove { playlist, tracks } => {
            sent(provider.playlist_remove(&playlist, &tracks).await)
        }
        Call::PlaylistCreate { new } => sent(provider.playlist_create(&new).await),
        Call::PlaylistEdit {
            playlist,
            title,
            description,
        } => sent(
            provider
                .playlist_edit(&playlist, title.as_deref(), description.as_deref())
                .await,
        ),
        Call::PlaylistDelete { playlist } => sent(provider.playlist_delete(&playlist).await),
        Call::ReportPlayed { track } => sent(provider.report_played(&track).await),
        Call::Lyrics { track } => sent(provider.lyrics(&track).await),
        Call::Comments { track, more } => sent(provider.comments(&track, more.as_deref()).await),
        Call::Podcast { id } => sent(provider.podcast(&id).await),
        Call::Radio { seed } => sent(provider.radio(&seed).await),
        Call::SignInChoices {} => sent(provider.sign_in_choices().await),
        Call::SetSubscribed { podcast, on } => sent(provider.set_subscribed(&podcast, on).await),
        Call::ResumeAt { track } => sent(provider.resume_at(&track).await),
        Call::NotePosition { track, heard } => sent(provider.note_position(&track, heard).await),
        Call::ImportSubscriptions { list } => sent(provider.import_subscriptions(&list).await),
    }
}

/// What an add-on has asked azmusic and not yet heard about: the
/// [`SecretStore`] an add-on's provider is given.
struct Asks {
    /// Lines for azmusic.
    out: mpsc::UnboundedSender<String>,
    next: AtomicU64,
    /// `None` once the link has ended.
    waiting: Mutex<Option<HashMap<u64, Heard>>>,
}

type Heard = oneshot::Sender<Result<Option<String>, SecretError>>;

/// What is said when azmusic can no longer be asked.
fn gone() -> SecretError {
    SecretError("azmusic is no longer there to ask for the kept sign-in".into())
}

impl Asks {
    async fn ask(&self, secret: SecretAsk) -> Result<Option<String>, SecretError> {
        // azmusic would refuse it: said here, with nothing sent.
        if matches!(&secret, SecretAsk::Set(secret) if secret.len() > SECRET_LIMIT) {
            return Err(SecretError("the sign-in is too long to keep".into()));
        }
        let ask = self.next.fetch_add(1, Ordering::Relaxed);
        let (heard, hear) = oneshot::channel();
        lock(&self.waiting)
            .as_mut()
            .ok_or_else(gone)?
            .insert(ask, heard);
        // Whatever becomes of the wait, nothing stays listed.
        let _listed = Listed { asks: self, ask };
        let line = line_of(&ToAzmusic::Ask { ask, secret })
            .ok_or_else(|| SecretError("the sign-in is too long to keep".into()))?;
        self.out.send(line).map_err(|_| gone())?;
        hear.await.unwrap_or_else(|_| Err(gone()))
    }

    fn answered(&self, ask: u64, result: Result<Option<String>, SecretError>) {
        let heard = lock(&self.waiting)
            .as_mut()
            .and_then(|waiting| waiting.remove(&ask));
        if let Some(heard) = heard {
            let _ = heard.send(result);
        }
    }

    /// The link has ended: whoever waits hears so, and so does whoever
    /// asks from now on.
    fn close(&self) {
        lock(&self.waiting).take();
    }
}

/// Something asked of azmusic, for as long as its answer is waited for.
struct Listed<'a> {
    asks: &'a Asks,
    ask: u64,
}

impl Drop for Listed<'_> {
    fn drop(&mut self) {
        if let Some(waiting) = lock(&self.asks.waiting).as_mut() {
            waiting.remove(&self.ask);
        }
    }
}

#[async_trait]
impl SecretStore for Asks {
    fn place(&self) -> String {
        "where azmusic keeps its sign-ins".into()
    }

    async fn load(&self, _key: &str) -> Result<Option<String>, SecretError> {
        self.ask(SecretAsk::Get(())).await
    }

    async fn save(&self, _key: &str, secret: &str) -> Result<(), SecretError> {
        self.ask(SecretAsk::Set(secret.to_owned())).await.map(drop)
    }

    async fn clear(&self, _key: &str) -> Result<(), SecretError> {
        self.ask(SecretAsk::Delete(())).await.map(drop)
    }
}
