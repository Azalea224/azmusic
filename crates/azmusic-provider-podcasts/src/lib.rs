// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Podcasts provider: shows by the addresses of their feeds.
//!
//! There is no service behind it, no directory and no account. The user
//! types a feed's address, or that of a page that names one, into the
//! search ([`Provider::search`]) and gets the show; following it
//! ([`PodcastsProvider::subscribe`]) keeps it in the one folder the
//! provider is given (`store`). Everything else is answered from what is
//! kept, and a feed is asked again only when its show is opened or
//! [`PodcastsProvider::refresh`] is called.
//!
//! - **A feed is a stranger's document** (`feed`): its markup is taken
//!   out, its lengths are limited, and nothing it names is opened but the
//!   audio, when it is that episode's turn.
//! - **A feed's address may be a paying listener's own** (`address`), so
//!   it is in no log line, no error and no id. An id is a digest.
//! - **A feed is asked seldom and politely** (`http`): not again within
//!   half an hour, only for what is new, and three at a time at most when
//!   all of them are looked at.
//!
//! A directory to search would be one more module, asked in
//! [`Provider::search`] where the words are looked for among the shows the
//! user follows; what it finds is a feed's address, which goes the way a
//! typed one does.

mod address;
mod dates;
mod feed;
mod http;
mod known;
mod opml;
mod page;
mod store;
#[cfg(test)]
mod tests;
mod text;

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant, SystemTime};

use async_trait::async_trait;
use azmusic_model::{
    AlbumRef, ArtistRef, Artwork, Item, LikeStatus, Page, Podcast, PodcastId, ProviderId,
    SearchFilter, SearchQuery, SearchResults, Shelf, Thumbnail, Track, TrackId,
};
use azmusic_provider::{
    Capabilities, Capability, LibrarySection, LinkTarget, Listened, OwnServer, Playback, Provider,
    ProviderError, ResolveOptions, Result, SourceKind, StreamDescriptor,
};
use tokio::sync::{OnceCell, Semaphore};
use tokio::task::{JoinHandle, JoinSet, spawn_blocking};
use url::Url;

use address::{Place, Typed};
use dates::Moment;
use feed::{Episode, Feed, Show};
use http::{Body, Came, FLOOR, Failure, Http, Limits, Marks};
use known::Known;
use store::{Entry, MOST_MARKS, MOST_SHOWS, Mark, Store};
use text::fold;

/// The provider id that prefixes every podcast's and every episode's id.
pub const PROVIDER_ID: &str = "podcasts";

/// How long a feed is left alone once its server has answered: a
/// [`PodcastsProvider::refresh`] sooner than that passes over it.
pub const LEFT_ALONE: Duration = FLOOR;

/// How many shows that were only looked at are remembered, so that their
/// pages open and their episodes play: the ones last opened, played or
/// asked about. In memory alone, where the largest take half a megabyte
/// each.
const MOST_LOOKED_AT: usize = 50;

/// How many feeds [`PodcastsProvider::refresh`] asks at a time.
const AT_ONCE: usize = 3;

/// After how many answers it writes down how the feeds stand. What is not
/// written when azmusic is closed is asked for again at the next start, and
/// where it is the first time a show is asked, whole.
const BETWEEN_NOTES: usize = 10;

/// How long a show's page waits for its feed when there are episodes to
/// show already. The request goes on without it.
const PATIENCE: Duration = Duration::from_secs(5);

/// How often positions are written while an episode plays, at most.
const BETWEEN_WRITES: Duration = Duration::from_secs(30);

/// How long the lists on the home page are.
const MOST_CONTINUED: usize = 10;
const MOST_NEW: usize = 30;

/// How many of the newest episodes the library lists.
const MOST_LISTED: usize = 200;

/// How many a search finds.
const MOST_FOUND: usize = 100;

/// How [`PodcastsProvider::refresh`] went.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Refreshed {
    /// How many feeds were asked. The others had been a short while ago.
    pub asked: usize,
    /// How many episodes there are that there were not before, in shows
    /// that had some.
    pub new_episodes: usize,
    /// How many shows were heard of for the first time: they were nothing
    /// but an address, as an imported one is, and are no longer.
    pub first_heard: usize,
    /// How many of the feeds gave nothing.
    pub failed: usize,
}

/// How [`PodcastsProvider::import_opml`] went.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Imported {
    /// How many shows are followed now that were not.
    pub added: usize,
    /// How many of the list were followed already, or were in it twice.
    pub already: usize,
    /// How many there was no room for.
    pub left_out: usize,
}

/// A show the user follows, for a list of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subscription {
    /// The show.
    pub podcast: Podcast,
    /// How many of its episodes are known.
    pub episodes: usize,
    /// Why its feed gave nothing when it was last asked, in words for the
    /// user. The episodes from before are still there.
    pub trouble: Option<String>,
}

/// Podcasts, by the addresses of their feeds.
pub struct PodcastsProvider {
    id: ProviderId,
    inner: Arc<Inner>,
}

impl std::fmt::Debug for PodcastsProvider {
    /// Prints nothing of what is followed.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PodcastsProvider").finish_non_exhaustive()
    }
}

struct Inner {
    folder: PathBuf,
    limits: Limits,
    patience: Duration,
    /// Made when it is first needed, which it is not while the source is
    /// off.
    http: OnceLock<Result<Http>>,
    /// Read when it is first needed, for the same reason.
    kept: OnceCell<Kept>,
    /// Feeds that links led to, by the show's id. They are asked when the
    /// show is opened.
    linked: Mutex<VecDeque<(String, Vec<Url>)>>,
    /// Whoever asks a feed holds the one of its show, by the show's id: two
    /// that want the same show then make one request. Those nobody holds
    /// any more go as another is made.
    turns: Mutex<HashMap<String, Weak<tokio::sync::Mutex<()>>>>,
    /// Holds [`PodcastsProvider::refresh`] to a few requests at a time.
    at_once: Semaphore,
    /// Whoever writes to the folder holds this.
    writing: Arc<tokio::sync::Mutex<()>>,
}

struct Kept {
    store: Store,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    followed: Vec<One>,
    /// The one looked at last is first.
    looked_at: VecDeque<One>,
    marks: HashMap<String, Mark>,
    /// Whether the marks differ from what is in the folder, and when they
    /// were written last.
    marks_changed: bool,
    marks_written: Option<Instant>,
}

/// A show: where its feed is, and what that said.
#[derive(Clone)]
struct One {
    entry: Entry,
    show: Arc<Known>,
    /// Whether the folder has older episodes of it than these. Whoever
    /// was to write them may have been let go of first. Of a show that
    /// is not followed it says nothing.
    unwritten: bool,
}

/// What there is of a show that there was not before.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct News {
    episodes: usize,
    /// Whether nothing was known of it but its address.
    first: bool,
}

impl State {
    fn all(&self) -> impl Iterator<Item = &One> {
        self.followed.iter().chain(&self.looked_at)
    }

    fn find(&self, id: &str) -> Option<&One> {
        self.all().find(|one| one.entry.id == id)
    }

    fn find_mut(&mut self, id: &str) -> Option<&mut One> {
        self.followed
            .iter_mut()
            .chain(&mut self.looked_at)
            .find(|one| one.entry.id == id)
    }

    fn follows(&self, id: &str) -> bool {
        self.followed.iter().any(|one| one.entry.id == id)
    }

    /// The show whose feed is at one of these addresses.
    fn at(&self, addresses: &[Url]) -> Option<&One> {
        self.all().find(|one| {
            addresses.iter().any(|address| {
                one.entry.id == address::show_id(address)
                    || address::same(&one.entry.address, address)
            })
        })
    }

    fn episode(&self, id: &str) -> Option<(&One, &Episode)> {
        self.all()
            .find_map(|one| Some((one, one.show.episode(id)?)))
    }

    /// The same for an episode that is wanted now, which keeps its show
    /// from being the next that is forgotten.
    fn use_episode(&mut self, id: &str) -> Option<(&One, &Episode)> {
        let show = self.episode(id)?.0.entry.id.clone();
        self.touch(&show);
        self.episode(id)
    }

    /// Puts a show that was only looked at before the others.
    fn touch(&mut self, id: &str) {
        let at = self.looked_at.iter().position(|one| one.entry.id == id);
        if let Some(one) = at.and_then(|at| self.looked_at.remove(at)) {
            self.looked_at.push_front(one);
        }
    }

    fn look_at(&mut self, one: One) {
        self.looked_at
            .retain(|other| other.entry.id != one.entry.id);
        self.looked_at.push_front(one);
        self.looked_at.truncate(MOST_LOOKED_AT);
    }

    /// How the followed shows stand, to be written. The mark of a feed
    /// is left out while its episodes are not in the folder: the next run
    /// would ask for what is newer than episodes it does not have, and be
    /// told that there is nothing.
    fn entries(&self) -> Vec<Entry> {
        let entry = |one: &One| {
            let mut entry = one.entry.clone();
            if one.unwritten {
                entry.marks = Marks::default();
            }
            entry
        };
        self.followed.iter().map(entry).collect()
    }

    /// Changes what is noted of an episode, and lets go of the oldest
    /// notes that are too many.
    fn mark(&mut self, id: &str, change: impl FnOnce(&mut Mark)) {
        let mark = self.marks.entry(id.to_owned()).or_default();
        change(mark);
        mark.at = now();
        if self.marks.len() > MOST_MARKS {
            let oldest = self
                .marks
                .iter()
                .filter(|(other, _)| *other != id)
                .min_by_key(|(_, mark)| mark.at)
                .map(|(id, _)| id.clone());
            if let Some(oldest) = oldest {
                self.marks.remove(&oldest);
            }
        }
        self.marks_changed = true;
    }
}

/// What came of asking for a feed.
enum Look {
    /// There is nothing newer.
    Same,
    New(Box<New>),
}

struct New {
    /// Where it came from in the end, and where to ask from now on.
    from: Place,
    address: Place,
    marks: Marks,
    feed: Feed,
}

/// What a document turned out to be.
enum Document {
    Feed(Box<New>),
    /// No feed, but perhaps a page that names one.
    Page(Option<Place>),
}

impl Inner {
    fn http(&self) -> Result<&Http> {
        self.http
            .get_or_init(|| Http::new(self.limits))
            .as_ref()
            .map_err(Clone::clone)
    }

    /// What is kept, read from the folder the first time.
    ///
    /// The reading goes on to its end whoever stops waiting for it. Given
    /// up half way, it would still hold the folder's lock on its thread
    /// while the next that asks begins afresh, and that one would find
    /// the folder taken, by this very azmusic and for the whole run.
    async fn kept(self: &Arc<Self>) -> &Kept {
        if self.kept.get().is_none() {
            let inner = Arc::clone(self);
            finished(tokio::spawn(async move {
                inner.kept.get_or_init(|| inner.read_kept()).await;
            }))
            .await;
        }
        self.kept.get().expect("it was read above")
    }

    async fn read_kept(&self) -> Kept {
        let folder = self.folder.clone();
        finished(spawn_blocking(move || {
            let (store, loaded) = Store::open(folder);
            let followed = loaded.shows.into_iter().map(|(entry, show)| One {
                entry,
                show: Arc::new(show.into()),
                unwritten: false,
            });
            let state = State {
                followed: followed.collect(),
                marks: loaded.marks,
                ..State::default()
            };
            Kept {
                store,
                state: Mutex::new(state),
            }
        }))
        .await
    }

    /// Does something that writes to the folder: off the runtime's own
    /// threads, one at a time, and to its end whoever stops waiting.
    async fn write<T: Send + 'static>(
        self: &Arc<Self>,
        what: impl FnOnce(&Kept) -> T + Send + 'static,
    ) -> T {
        self.kept().await;
        let turn = Arc::clone(&self.writing).lock_owned().await;
        let inner = Arc::clone(self);
        finished(spawn_blocking(move || {
            let _turn = turn;
            what(inner.kept.get().expect("it was read above"))
        }))
        .await
    }

    /// Keeps what was heard of a show, if it is followed: its episodes
    /// where they changed, and how its feed stands.
    async fn keep(self: &Arc<Self>, id: &str, standing: bool) {
        let id = id.to_owned();
        self.write(move |kept| {
            if !lock(&kept.state).follows(&id) {
                return;
            }
            if standing {
                write_standing(kept);
            } else {
                write_episodes(kept, Some(&id));
            }
        })
        .await;
    }

    /// Asks an address for a feed: the first of its readings, and the
    /// next only where nobody takes a connection at the one before. An
    /// address that was `typed` may be that of a page that names one.
    async fn look(
        &self,
        addresses: &[Place],
        marks: &Marks,
        typed: bool,
    ) -> std::result::Result<Look, Failure> {
        let http = self.http()?;
        let mut came = Err(Failure::answered(NO_PODCAST));
        for (at, address) in addresses.iter().enumerate() {
            came = http.get(address, marks).await;
            let Err(failure) = &mut came else { break };
            if !failure.nobody_there {
                if failure.is_silence()
                    && at + 1 < addresses.len()
                    && let ProviderError::Network(why) = &mut failure.error
                {
                    why.push_str(UNENCRYPTED);
                }
                break;
            }
        }
        let body = match came? {
            Came::Same => return Ok(Look::Same),
            Came::Body(body) => body,
        };
        let new = match open(body, typed).await {
            Document::Feed(new) => new,
            Document::Page(None) => return Err(Failure::answered(NO_PODCAST)),
            // One step, and not another page after that.
            Document::Page(Some(feed)) => match fresh(http, &feed).await? {
                Document::Feed(new) => new,
                Document::Page(_) => return Err(Failure::answered(NO_PODCAST)),
            },
        };
        // A feed says where it has gone in words of its own as well. That
        // is believed once there is a feed there.
        let moved = new.feed.moved.as_ref();
        if let Some(moved) = moved.filter(|moved| !address::same(moved, &new.address.url))
            && let Ok(Document::Feed(there)) = fresh(http, &new.from.leads_to(moved.clone())).await
            && there.feed.has_episodes()
        {
            return Ok(Look::New(there));
        }
        if typed && !new.feed.has_episodes() {
            return Err(Failure::answered(
                "That feed has no episodes azmusic can play.",
            ));
        }
        Ok(Look::New(new))
    }

    /// Finds the show whose feed is at an address, in the readings to try,
    /// asking for it if it is not known, and answers its id. The address
    /// is the user's `own` word, or one that a link of anyone's led to.
    async fn find(self: &Arc<Self>, addresses: &[Url], own: bool) -> Result<String> {
        let kept = self.kept().await;
        let known = |addresses: &[Url]| {
            let state = lock(&kept.state);
            state.at(addresses).map(|one| one.entry.id.clone())
        };
        if let Some(id) = known(addresses) {
            return Ok(id);
        }
        let first = addresses.first().ok_or_else(no_podcast)?;
        let _turn = self.turn(&address::show_id(first)).lock_owned().await;
        if let Some(id) = known(addresses) {
            return Ok(id);
        }
        let place = if own { Place::own } else { Place::strangers };
        let places: Vec<Place> = addresses.iter().cloned().map(place).collect();
        let new = match self.look(&places, &Marks::default(), true).await {
            Ok(Look::New(new)) => *new,
            Ok(Look::Same) => return Err(no_podcast()),
            Err(failure) => return Err(failure.error),
        };
        // A page, or an address from before the feed moved, can lead to a
        // show that is known by another.
        if let Some(id) = known(std::slice::from_ref(&new.address.url)) {
            return Ok(id);
        }
        let id = address::show_id(&new.address.url);
        let mut show = new.feed.into_show(&id);
        name(&mut show, &new.address.url);
        let mut entry = Entry::new(id.clone(), new.address, show.title.clone());
        entry.marks = new.marks;
        entry.heard(now(), FLOOR, None);
        lock(&kept.state).look_at(One {
            entry,
            show: Arc::new(show.into()),
            unwritten: false,
        });
        Ok(id)
    }

    fn turn(&self, id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut turns = lock(&self.turns);
        if let Some(turn) = turns.get(id).and_then(Weak::upgrade) {
            return turn;
        }
        turns.retain(|_, turn| turn.strong_count() > 0);
        let turn = Arc::default();
        turns.insert(id.to_owned(), Arc::downgrade(&turn));
        turn
    }

    /// Asks a show's feed for what is new, unless that was done a short
    /// while ago, and answers what there is of it that there was not. How
    /// the feed stands is written down if `standing` is set; whoever asks
    /// many does that for several at once.
    async fn renew(self: Arc<Self>, id: String, standing: bool) -> Result<News> {
        let kept = self.kept().await;
        let turn = self.turn(&id).lock_owned().await;
        let (address, marks) = {
            let state = lock(&kept.state);
            let one = state.find(&id).ok_or_else(|| not_found(&id))?;
            if !one.entry.is_due(now()) {
                return Ok(News::default());
            }
            // With no episodes at hand there is nothing for them to be
            // newer than.
            let marks = if one.show.episodes.is_empty() {
                Marks::default()
            } else {
                one.entry.marks.clone()
            };
            (one.entry.place(), marks)
        };
        let look = self.look(&[address], &marks, false).await;
        let (answer, changed) = {
            let mut state = lock(&kept.state);
            let begun: HashSet<String> = state
                .marks
                .iter()
                .filter(|(_, mark)| mark.is_begun())
                .map(|(id, _)| id.clone())
                .collect();
            let Some(one) = state.find_mut(&id) else {
                return Ok(News::default());
            };
            let entry = &mut one.entry;
            match look {
                Err(failure) => {
                    let trouble = failure.error.to_string();
                    entry.heard(now(), failure.wait, Some(trouble));
                    (Err(failure.error), false)
                }
                Ok(Look::Same) => {
                    entry.heard(now(), FLOOR, None);
                    (Ok(News::default()), false)
                }
                Ok(Look::New(new)) => {
                    let New {
                        address,
                        marks,
                        feed,
                        ..
                    } = *new;
                    let trouble = (!feed.has_episodes())
                        .then(|| "The podcast's feed has no episodes in it.".to_owned());
                    let whole = feed.whole;
                    let mut show = feed.into_show(&id);
                    name(&mut show, &address.url);
                    let show = joined(&one.show, show, whole, &begun);
                    let news = new_in(&one.show, &show);
                    let changed = **one.show != show;
                    entry.title.clone_from(&show.title);
                    entry.moved_to(address);
                    entry.marks = marks;
                    entry.heard(now(), FLOOR, trouble);
                    if changed {
                        one.show = Arc::new(show.into());
                        one.unwritten = true;
                    }
                    (Ok(news), changed)
                }
            }
        };
        drop(turn);
        if changed || standing {
            self.keep(&id, standing).await;
        }
        answer
    }

    /// A show, its feed asked for what is new first if that is due.
    async fn open(self: &Arc<Self>, id: &str) -> Result<One> {
        let kept = self.kept().await;
        let find = || {
            let mut state = lock(&kept.state);
            state.touch(id);
            state.find(id).cloned()
        };
        let one = find().ok_or_else(|| not_found(id))?;
        let has_episodes = !one.show.episodes.is_empty();
        if one.entry.is_due(now()) {
            let renewal = tokio::spawn(Arc::clone(self).renew(id.to_owned(), true));
            if has_episodes {
                // What is kept is shown when the server is slow or gone.
                let _ = tokio::time::timeout(self.patience, renewal).await;
            } else if let Ok(Err(error)) = renewal.await {
                return Err(error);
            }
        } else if let Some(trouble) = one.entry.trouble.filter(|_| !has_episodes) {
            return Err(ProviderError::Other(trouble));
        }
        find().ok_or_else(|| not_found(id))
    }
}

/// What a task on another thread came to. One that was not let begin,
/// because azmusic is closing, is waited for until whoever waits is ended
/// as well.
async fn finished<T>(task: JoinHandle<T>) -> T {
    match task.await {
        Ok(done) => done,
        Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        Err(_) => std::future::pending().await,
    }
}

/// Writes the episodes of the followed shows that are not in the folder
/// yet, or those of `only` one. What cannot be written is tried again
/// when anything is written next.
fn write_episodes(kept: &Kept, only: Option<&str>) {
    if kept.store.takes_changes().is_err() {
        return;
    }
    let unwritten: Vec<(String, Arc<Known>)> = lock(&kept.state)
        .followed
        .iter()
        .filter(|one| one.unwritten && only.is_none_or(|id| one.entry.id == id))
        .map(|one| (one.entry.id.clone(), Arc::clone(&one.show)))
        .collect();
    for (id, show) in unwritten {
        if let Err(error) = kept.store.write_show(&id, &show) {
            tracing::warn!(%error, "a podcast's episodes could not be kept");
            continue;
        }
        // Its feed may have been read again meanwhile.
        if let Some(one) = lock(&kept.state).find_mut(&id)
            && Arc::ptr_eq(&one.show, &show)
        {
            one.unwritten = false;
        }
    }
}

/// Writes how the followed feeds stand, after whatever episodes are still
/// to be written. Losing it costs requests, so a failure is only logged.
fn write_standing(kept: &Kept) {
    if kept.store.takes_changes().is_err() {
        return;
    }
    write_episodes(kept, None);
    let entries = lock(&kept.state).entries();
    if let Err(error) = kept.store.write_subscriptions(&entries) {
        tracing::warn!(%error, "the list of podcasts could not be kept");
    }
}

fn write_marks(kept: &Kept) {
    if kept.store.takes_changes().is_err() {
        return;
    }
    let marks = {
        let mut state = lock(&kept.state);
        if !state.marks_changed {
            return;
        }
        state.marks_changed = false;
        state.marks_written = Some(Instant::now());
        state.marks.clone()
    };
    if let Err(error) = kept.store.write_marks(&marks) {
        tracing::warn!(%error, "how far podcasts were heard could not be kept");
        lock(&kept.state).marks_changed = true;
    }
}

/// Asks an address nothing is known of.
async fn fresh(http: &Http, address: &Place) -> std::result::Result<Document, Failure> {
    match http.get(address, &Marks::default()).await? {
        Came::Body(body) => Ok(open(body, false).await),
        Came::Same => Ok(Document::Page(None)),
    }
}

/// Reads what came. It may be many megabytes, so not on a thread that
/// others wait for. Only a page the user asked for is looked through for a
/// feed.
async fn open(body: Box<Body>, typed: bool) -> Document {
    spawn_blocking(move || {
        let document = feed::decode(body.bytes, body.charset.as_deref(), body.cut);
        match feed::read(&document, &body.from.url) {
            Some(feed) => Document::Feed(Box::new(New {
                from: body.from,
                address: body.address,
                marks: body.marks,
                feed,
            })),
            None => Document::Page(
                typed
                    .then(|| page::feed_of(&document, &body.from.url))
                    .flatten()
                    .map(|feed| body.from.leads_to(feed)),
            ),
        }
    })
    .await
    .unwrap_or(Document::Page(None))
}

/// What a show is from now on: what its feed says, with what is kept of
/// it that must not go.
///
/// A feed that was read to its end decides which episodes there are, but
/// for one the listener has `begun`, and but for a feed that suddenly has
/// none. One that was not read to its end says nothing about the rest.
fn joined(before: &Show, mut now: Show, whole: bool, begun: &HashSet<String>) -> Show {
    let there: HashSet<String> = now.episodes.iter().map(|one| one.id.clone()).collect();
    let all = !whole || there.is_empty();
    let missing = before
        .episodes
        .iter()
        .filter(|one| !there.contains(&one.id) && (all || begun.contains(&one.id)));
    now.episodes.extend(missing.cloned());
    feed::newest_first(&mut now.episodes);
    now
}

/// What there is of a show that there was not. The episodes of one that
/// had none are not counted as new: they are all there ever were.
fn new_in(before: &Known, now: &Show) -> News {
    if before.episodes.is_empty() {
        return News {
            episodes: 0,
            first: **before != *now,
        };
    }
    let fresh = now.episodes.iter();
    News {
        episodes: fresh
            .filter(|one| before.episode(&one.id).is_none())
            .count(),
        first: false,
    }
}

/// Gives a show whose feed does not name it the name of its host.
fn name(show: &mut Show, address: &Url) {
    if show.title.is_empty() {
        show.title = address.host_str().unwrap_or("Podcast").to_owned();
    }
}

/// A lock whose holder panicked is taken all the same: every change made
/// under one here is whole at every step.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Seconds since 1970.
fn now() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .and_then(|since| i64::try_from(since.as_secs()).ok())
        .unwrap_or_default()
}

const NO_PODCAST: &str = "There is no podcast at that address.";

/// Added to why an address that was given without a scheme cannot be had,
/// where it was asked with encryption and is not asked without.
const UNENCRYPTED: &str = ". If the podcast is only to be had without encryption, \
                           put http:// in front of its address";

fn no_podcast() -> ProviderError {
    ProviderError::Other(NO_PODCAST.into())
}

fn not_found(id: &(impl std::fmt::Display + ?Sized)) -> ProviderError {
    ProviderError::NotFound(id.to_string())
}

fn refused(words: &str) -> ProviderError {
    ProviderError::Other(words.into())
}

fn unwritten(error: &io::Error) -> ProviderError {
    tracing::warn!(%error, "a change to the podcasts could not be written");
    refused("The change could not be written to disk, so it was not made.")
}

fn artwork(address: Option<&str>) -> Artwork {
    Artwork(
        address
            .map(|url| Thumbnail {
                url: url.to_owned(),
                width: None,
                height: None,
            })
            .into_iter()
            .collect(),
    )
}

impl PodcastsProvider {
    /// A provider that keeps the shows the user follows in `folder`, which
    /// has to be its own: `$XDG_DATA_HOME/azmusic/podcasts`, say. The
    /// folder is made and read when the provider is first asked something,
    /// and nothing is ever written outside it.
    pub fn new(folder: PathBuf) -> Self {
        Self::with(folder, Limits::default(), PATIENCE)
    }

    fn with(folder: PathBuf, limits: Limits, patience: Duration) -> Self {
        let id = ProviderId::new(PROVIDER_ID).expect("static id is valid");
        Self {
            id,
            inner: Arc::new(Inner {
                folder,
                limits,
                patience,
                http: OnceLock::new(),
                kept: OnceCell::new(),
                linked: Mutex::default(),
                turns: Mutex::default(),
                at_once: Semaphore::new(AT_ONCE),
                writing: Arc::default(),
            }),
        }
    }

    /// Follows a show that was found by its address: it is listed, kept
    /// and looked at for new episodes from now on. Following one that is
    /// followed already is no error; one nobody has looked at in this run
    /// is `NotFound`.
    pub async fn subscribe(&self, podcast: &PodcastId) -> Result<()> {
        let id = self.own(podcast.provider(), podcast.raw(), podcast)?;
        let wanted = podcast.to_string();
        self.inner
            .write(move |kept| {
                let (mut one, mut entries) = {
                    let state = lock(&kept.state);
                    if state.follows(&id) {
                        return Ok(());
                    }
                    let one = state.find(&id).cloned().ok_or_else(|| not_found(&wanted))?;
                    (one, state.entries())
                };
                kept.store.takes_changes().map_err(refused)?;
                if entries.len() >= MOST_SHOWS {
                    return Err(too_many());
                }
                entries.push(one.entry.clone());
                kept.store
                    .write_show(&id, &one.show)
                    .and_then(|()| kept.store.write_subscriptions(&entries))
                    .map_err(|error| {
                        kept.store.remove_show(&id);
                        unwritten(&error)
                    })?;
                let mut state = lock(&kept.state);
                state.looked_at.retain(|other| other.entry.id != id);
                one.unwritten = false;
                state.followed.push(one);
                Ok(())
            })
            .await
    }

    /// Stops following a show. Its page stays open for this run, and how
    /// far its episodes were heard is kept for when it is followed again.
    /// One that is not followed is no error.
    pub async fn unsubscribe(&self, podcast: &PodcastId) -> Result<()> {
        let id = self.own(podcast.provider(), podcast.raw(), podcast)?;
        self.inner
            .write(move |kept| {
                let entries = {
                    let state = lock(&kept.state);
                    if !state.follows(&id) {
                        return Ok(());
                    }
                    let mut entries = state.entries();
                    entries.retain(|entry| entry.id != id);
                    entries
                };
                kept.store.takes_changes().map_err(refused)?;
                kept.store
                    .write_subscriptions(&entries)
                    .map_err(|error| unwritten(&error))?;
                kept.store.remove_show(&id);
                let mut state = lock(&kept.state);
                if let Some(at) = state.followed.iter().position(|one| one.entry.id == id) {
                    let one = state.followed.remove(at);
                    state.look_at(one);
                }
                Ok(())
            })
            .await
    }

    /// Whether a show is followed.
    pub async fn is_subscribed(&self, podcast: &PodcastId) -> bool {
        let Ok(id) = self.own(podcast.provider(), podcast.raw(), podcast) else {
            return false;
        };
        lock(&self.inner.kept().await.state).follows(&id)
    }

    /// The shows that are followed, by name, with what is wrong with any.
    pub async fn subscriptions(&self) -> Vec<Subscription> {
        self.by_name()
            .await
            .iter()
            .filter_map(|one| {
                Some(Subscription {
                    podcast: self.podcast_of(one, true)?,
                    episodes: one.show.episodes.len(),
                    trouble: one.entry.trouble.clone(),
                })
            })
            .collect()
    }

    /// Asks the feeds of the shows that are followed for new episodes,
    /// three at a time, passing over those that were asked within the last
    /// half hour. Nothing in the provider calls this: whoever does picks
    /// the moment, and may let go of it at any time.
    pub async fn refresh(&self) -> Refreshed {
        let due: Vec<String> = {
            let state = lock(&self.inner.kept().await.state);
            let due = state.followed.iter().filter(|one| one.entry.is_due(now()));
            due.map(|one| one.entry.id.clone()).collect()
        };
        let mut refreshed = Refreshed {
            asked: due.len(),
            ..Refreshed::default()
        };
        if due.is_empty() {
            return refreshed;
        }
        let mut asking = JoinSet::new();
        for id in due {
            let inner = Arc::clone(&self.inner);
            asking.spawn(async move {
                let _permit = inner.at_once.acquire().await;
                Arc::clone(&inner).renew(id, false).await
            });
        }
        let mut heard = 0;
        while let Some(answer) = asking.join_next().await {
            match answer {
                Ok(Ok(news)) => {
                    refreshed.new_episodes += news.episodes;
                    refreshed.first_heard += usize::from(news.first);
                }
                _ => refreshed.failed += 1,
            }
            heard += 1;
            if heard % BETWEEN_NOTES == 0 {
                self.inner.write(write_standing).await;
            }
        }
        self.inner.write(write_standing).await;
        refreshed
    }

    /// Follows the shows in a list another podcast program wrote (OPML).
    /// Nothing is asked of their servers: that is for
    /// [`Self::refresh`], or for opening one.
    pub async fn import_opml(&self, list: Vec<u8>) -> Result<Imported> {
        self.inner
            .write(move |kept| {
                kept.store.takes_changes().map_err(refused)?;
                let list = feed::decode(list, None, false);
                let list = opml::read(&list)
                    .ok_or_else(|| refused("That file is not a list of podcasts (OPML)."))?;
                let mut imported = Imported {
                    left_out: list.left_out,
                    ..Imported::default()
                };
                let (mut entries, mut added) = {
                    let state = lock(&kept.state);
                    (state.entries(), Vec::new())
                };
                // A show is known by the id it has and by the one its
                // feed's address would give it now, which is another once
                // the feed has moved.
                let mut known: HashSet<String> = entries
                    .iter()
                    .flat_map(|entry| [entry.id.clone(), address::show_id(&entry.address)])
                    .collect();
                for (address, title) in list.feeds {
                    let id = address::show_id(&address);
                    if known.contains(&id) {
                        imported.already += 1;
                    } else if entries.len() >= MOST_SHOWS {
                        imported.left_out += 1;
                    } else {
                        known.insert(id.clone());
                        // The list is the user's own.
                        let entry = Entry::new(id, Place::own(address), title);
                        entries.push(entry.clone());
                        added.push(entry);
                        imported.added += 1;
                    }
                }
                kept.store
                    .write_subscriptions(&entries)
                    .map_err(|error| unwritten(&error))?;
                let mut state = lock(&kept.state);
                for entry in added {
                    state.looked_at.retain(|one| one.entry.id != entry.id);
                    state.followed.push(One {
                        entry,
                        show: Arc::default(),
                        unwritten: false,
                    });
                }
                Ok(imported)
            })
            .await
    }

    /// How far into an episode the listener got. `None` for one they have
    /// not begun, or have played to its end and not begun again.
    pub async fn position(&self, episode: &TrackId) -> Option<Duration> {
        let mark = self.mark(episode).await?;
        mark.is_begun().then(|| Duration::from_secs(mark.seconds))
    }

    /// Notes how far into an episode the listener got. This may be called
    /// as often as every few seconds: it is written to disk twice a minute
    /// at most, and [`Self::keep_positions`] writes what is left. An
    /// episode of no show that is known is `NotFound`.
    pub async fn set_position(&self, episode: &TrackId, position: Duration) -> Result<()> {
        let seconds = position.as_secs();
        self.note(episode, false, move |mark| mark.seconds = seconds)
            .await
    }

    /// Whether an episode was played to its end, or marked so.
    pub async fn is_played(&self, episode: &TrackId) -> bool {
        self.mark(episode).await.is_some_and(|mark| mark.played)
    }

    /// Marks an episode as played, or as not. Either way the next time it
    /// plays from its beginning.
    pub async fn set_played(&self, episode: &TrackId, played: bool) -> Result<()> {
        self.note(episode, true, move |mark| {
            mark.played = played;
            mark.seconds = 0;
        })
        .await
    }

    /// Writes the positions that are not on disk yet: for when playback
    /// pauses or azmusic closes.
    pub async fn keep_positions(&self) {
        self.inner.write(write_marks).await;
    }

    async fn mark(&self, episode: &TrackId) -> Option<Mark> {
        let id = self.own(episode.provider(), episode.raw(), episode).ok()?;
        lock(&self.inner.kept().await.state).marks.get(&id).copied()
    }

    async fn note(
        &self,
        episode: &TrackId,
        at_once: bool,
        change: impl FnOnce(&mut Mark) + Send,
    ) -> Result<()> {
        let id = self.own(episode.provider(), episode.raw(), episode)?;
        let due = {
            let mut state = lock(&self.inner.kept().await.state);
            if state.use_episode(&id).is_none() {
                return Err(not_found(episode));
            }
            state.mark(&id, change);
            let written = state.marks_written;
            at_once || written.is_none_or(|written| written.elapsed() >= BETWEEN_WRITES)
        };
        if due {
            self.keep_positions().await;
        }
        Ok(())
    }

    /// The part of an id after the provider, for one this provider can
    /// have given out.
    fn own(
        &self,
        provider: &ProviderId,
        raw: &str,
        whole: &impl std::fmt::Display,
    ) -> Result<String> {
        if *provider == self.id && text::is_digest(raw) {
            Ok(raw.to_owned())
        } else {
            Err(not_found(whole))
        }
    }

    /// The followed shows, in the order of their names.
    async fn by_name(&self) -> Vec<One> {
        let mut shows = lock(&self.inner.kept().await.state).followed.clone();
        shows.sort_by_cached_key(|one| fold(title_of(one)));
        shows
    }

    fn podcast_of(&self, one: &One, followed: bool) -> Option<Podcast> {
        podcast_of(&self.id, one, followed)
    }

    /// Whether a show, by the part of its id that is its own, is
    /// followed.
    async fn follows(&self, id: &str) -> bool {
        lock(&self.inner.kept().await.state).follows(id)
    }

    /// The newest episodes of the shows that are followed.
    async fn newest(&self, most: usize, with_played: bool) -> Vec<Item> {
        let (shows, played) = {
            let state = lock(&self.inner.kept().await.state);
            let marks = state.marks.iter().filter(|(_, mark)| mark.played);
            let played: HashSet<String> = marks.map(|(id, _)| id.clone()).collect();
            (state.followed.clone(), played)
        };
        let id = self.id.clone();
        // A few hundred shows can have half a million episodes.
        let newest = spawn_blocking(move || {
            let mut episodes: Vec<(&One, &Episode)> = shows
                .iter()
                .flat_map(|one| one.show.episodes.iter().map(move |episode| (one, episode)))
                // Without a date there is no saying how new it is.
                .filter(|(_, episode)| episode.at.is_some())
                .filter(|(_, episode)| with_played || !played.contains(&episode.id))
                .collect();
            episodes.sort_by_key(|(_, episode)| std::cmp::Reverse(episode.at));
            episodes.truncate(most);
            items_of(&id, &episodes)
        });
        newest.await.unwrap_or_default()
    }

    /// The episodes the listener is in the middle of, the last one first.
    async fn begun(&self) -> Vec<Item> {
        let (shows, mut begun) = {
            let state = lock(&self.inner.kept().await.state);
            let marks = state.marks.iter();
            let begun: Vec<(String, i64)> = marks
                .filter(|(_, mark)| mark.is_begun())
                .map(|(id, mark)| (id.clone(), mark.at))
                .collect();
            (state.all().cloned().collect::<Vec<One>>(), begun)
        };
        let id = self.id.clone();
        // Of a show that is gone a mark can be left, which is looked for in
        // every other.
        let begun = spawn_blocking(move || {
            begun.sort_by(|(id, at), (other, then)| (then, id).cmp(&(at, other)));
            let find = |id: &str| {
                shows
                    .iter()
                    .find_map(|one| Some((one, one.show.episode(id)?)))
            };
            let episodes: Vec<(&One, &Episode)> = begun
                .iter()
                .filter_map(|(id, _)| find(id))
                .take(MOST_CONTINUED)
                .collect();
            items_of(&id, &episodes)
        });
        begun.await.unwrap_or_default()
    }

    /// The show at an address the user typed, or its episodes.
    async fn search_address(
        &self,
        addresses: &[Url],
        filter: Option<SearchFilter>,
    ) -> Result<SearchResults> {
        let id = self.inner.find(addresses, true).await?;
        let one = self.inner.open(&id).await?;
        let shelf = if filter == Some(SearchFilter::Episodes) {
            let episodes = one.show.episodes.iter().map(|episode| (&one, episode));
            let episodes: Vec<_> = episodes.take(MOST_FOUND).collect();
            shelf("Episodes", items_of(&self.id, &episodes))
        } else {
            let followed = self.follows(&id).await;
            let podcast = self.podcast_of(&one, followed).map(Item::Podcast);
            shelf("Podcasts", podcast.into_iter().collect())
        };
        Ok(SearchResults {
            top: None,
            shelves: shelf.into_iter().collect(),
        })
    }

    /// The shows that are followed, and their episodes, with every word of
    /// `words` in their names.
    async fn search_words(&self, words: &str, filter: Option<SearchFilter>) -> SearchResults {
        let words: Vec<String> = fold(words).split(' ').map(str::to_owned).collect();
        if words.iter().all(String::is_empty) {
            return SearchResults::default();
        }
        let shows = self.by_name().await;
        let id = self.id.clone();
        // A few hundred shows can have tens of thousands of episodes.
        let shelves = spawn_blocking(move || {
            let holds = |text: &str| words.iter().all(|word| text.contains(word.as_str()));
            let mut podcasts = Vec::new();
            let mut episodes = Vec::new();
            for one in &shows {
                let show = fold(title_of(one));
                let author = fold(one.show.author.as_deref().unwrap_or_default());
                if holds(&format!("{show} {author}")) {
                    // Words are looked for among the followed shows alone.
                    podcasts.extend(podcast_of(&id, one, true).map(Item::Podcast));
                }
                // The show's name helps to find an episode and is not
                // enough to: it would find all of them.
                let found = one.show.episodes.iter().filter(|episode| {
                    let title = fold(&episode.title);
                    words.iter().any(|word| title.contains(word.as_str()))
                        && holds(&format!("{title} {show}"))
                });
                episodes.extend(found.map(|episode| (one, episode)));
            }
            episodes.sort_by_key(|(_, episode)| std::cmp::Reverse(episode.at));
            episodes.truncate(MOST_FOUND);
            podcasts.truncate(MOST_FOUND);
            let mut shelves = Vec::new();
            if filter != Some(SearchFilter::Episodes) {
                shelves.extend(shelf("Podcasts", podcasts));
            }
            if filter != Some(SearchFilter::Podcasts) {
                shelves.extend(shelf("Episodes", items_of(&id, &episodes)));
            }
            shelves
        });
        SearchResults {
            top: None,
            shelves: shelves.await.unwrap_or_default(),
        }
    }
}

fn too_many() -> ProviderError {
    refused("azmusic follows 500 podcasts at most. Stop following one first.")
}

/// A heading with what is under it, if anything is.
fn shelf(title: &str, items: Vec<Item>) -> Option<Shelf> {
    (!items.is_empty()).then(|| Shelf {
        title: title.into(),
        items,
    })
}

/// What a show is called. One that was only imported has the name the
/// list gave it, or else its host's.
fn title_of(one: &One) -> &str {
    [one.show.title.as_str(), one.entry.title.as_str()]
        .into_iter()
        .find(|title| !title.is_empty())
        .or_else(|| one.entry.address.host_str())
        .unwrap_or("Podcast")
}

fn podcast_of(provider: &ProviderId, one: &One, followed: bool) -> Option<Podcast> {
    Some(Podcast {
        id: PodcastId::new(provider.clone(), one.entry.id.as_str()).ok()?,
        title: title_of(one).to_owned(),
        author: one.show.author.clone(),
        description: one.show.about.clone(),
        artwork: artwork(one.show.picture.as_deref()),
        subscribed: followed,
    })
}

fn items_of(provider: &ProviderId, episodes: &[(&One, &Episode)]) -> Vec<Item> {
    let now = now();
    episodes
        .iter()
        .filter_map(|(one, episode)| episode_of(provider, one, episode, now))
        .map(Item::Episode)
        .collect()
}

/// An episode as everyone else knows it: a track by whoever makes the
/// show, on the show.
fn episode_of(
    provider: &ProviderId,
    one: &One,
    episode: &Episode,
    now: i64,
) -> Option<azmusic_model::Episode> {
    let show = title_of(one);
    let track = Track {
        id: TrackId::new(provider.clone(), episode.id.as_str()).ok()?,
        title: episode.title.clone(),
        artists: vec![ArtistRef {
            id: None,
            name: one.show.author.as_deref().unwrap_or(show).to_owned(),
        }],
        album: Some(AlbumRef {
            id: None,
            title: show.to_owned(),
        }),
        duration: episode
            .seconds
            .map(|seconds| Duration::from_secs(seconds.into())),
        artwork: artwork(episode.picture.as_deref().or(one.show.picture.as_deref())),
        explicit: episode.explicit,
        like: LikeStatus::Indifferent,
    };
    let published = episode.at.map(|at| {
        let offset = episode.offset;
        dates::day(Moment { at, offset }, now)
    });
    Some(azmusic_model::Episode {
        track,
        published,
        description: episode.about.clone(),
    })
}

#[async_trait]
impl Provider for PodcastsProvider {
    fn id(&self) -> &ProviderId {
        &self.id
    }

    fn display_name(&self) -> &str {
        "Podcasts"
    }

    fn kind(&self) -> SourceKind {
        SourceKind::Podcasts
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::none()
            .with(Capability::Home)
            .with(Capability::Search)
            .with(Capability::TrackInfo)
            .with(Capability::Library)
            .with(Capability::Podcasts)
            .with(Capability::Subscriptions)
            .with(Capability::Positions)
            .with(Capability::SubscriptionImport)
    }

    /// Takes a link to a feed: one with a scheme only podcast programs
    /// use, or a web address that ends as feeds' do. Nothing is asked until
    /// the show is opened.
    fn link_target(&self, url: &str) -> Option<LinkTarget> {
        let addresses = address::feed_link(url)?;
        let id = address::show_id(addresses.first()?);
        let podcast = PodcastId::new(self.id.clone(), id.as_str()).ok()?;
        let mut linked = lock(&self.inner.linked);
        linked.retain(|(other, _)| *other != id);
        linked.push_front((id, addresses));
        linked.truncate(MOST_LOOKED_AT);
        Some(LinkTarget::Podcast(podcast))
    }

    async fn playback(&self, track: &TrackId, _options: &ResolveOptions) -> Result<Playback> {
        let id = self.own(track.provider(), track.raw(), track)?;
        let mut state = lock(&self.inner.kept().await.state);
        let (_, episode) = state.use_episode(&id).ok_or_else(|| not_found(track))?;
        // Looked at when the feed was read, and again as it may have come
        // from the disk since.
        let audio = address::kept(&episode.audio)
            .ok_or_else(|| ProviderError::Unplayable("its address cannot be opened".into()))?;
        Ok(Playback::Stream(StreamDescriptor {
            // The engine names itself to nobody unless it is told how, and
            // some of these hosts refuse whoever does not.
            headers: BTreeMap::from([("User-Agent".into(), http::USER_AGENT.into())]),
            duration: episode
                .seconds
                .map(|seconds| Duration::from_secs(seconds.into())),
            // On the user's own network it is asked for as its feed is,
            // which only a feed there may name.
            own_server: address::is_close_by(&audio).then_some(OwnServer { direct: true }),
            ..StreamDescriptor::from_url(audio)
        }))
    }

    /// What the listener is in the middle of, what is new, and the shows,
    /// from what is kept: nothing is asked for it.
    async fn home(&self) -> Result<Page> {
        let shows = self.by_name().await;
        let podcasts = shows.iter().filter_map(|one| self.podcast_of(one, true));
        let shelves = [
            shelf("Continue listening", self.begun().await),
            shelf("New episodes", self.newest(MOST_NEW, false).await),
            shelf("Your podcasts", podcasts.map(Item::Podcast).collect()),
        ];
        Ok(Page {
            title: "Home".into(),
            shelves: shelves.into_iter().flatten().collect(),
        })
    }

    /// Finds the show at a feed's address, or at that of a page that names
    /// its feed. Anything else is looked for among the shows the user
    /// follows and their episodes.
    async fn search(&self, query: &SearchQuery) -> Result<SearchResults> {
        let wanted = matches!(
            query.filter,
            None | Some(SearchFilter::Podcasts | SearchFilter::Episodes)
        );
        if !wanted {
            return Ok(SearchResults::default());
        }
        match address::read(&query.text) {
            Typed::Address(addresses) => self.search_address(&addresses, query.filter).await,
            Typed::Refused(why) => Err(refused(why)),
            Typed::Words => Ok(self.search_words(&query.text, query.filter).await),
        }
    }

    async fn track(&self, id: &TrackId) -> Result<Track> {
        let raw = self.own(id.provider(), id.raw(), id)?;
        let mut state = lock(&self.inner.kept().await.state);
        state
            .use_episode(&raw)
            .and_then(|(one, episode)| episode_of(&self.id, one, episode, now()))
            .map(|episode| episode.track)
            .ok_or_else(|| not_found(id))
    }

    /// The shows that are followed and, as the songs, their newest
    /// episodes. There are no albums, artists or playlists, which is an
    /// empty list and not an error: the window offers those parts of every
    /// library.
    async fn library(&self, section: LibrarySection) -> Result<Vec<Item>> {
        let missing = match section {
            LibrarySection::Podcasts => {
                let shows = self.by_name().await;
                let podcasts = shows.iter().filter_map(|one| self.podcast_of(one, true));
                return Ok(podcasts.map(Item::Podcast).collect());
            }
            LibrarySection::Tracks => return Ok(self.newest(MOST_LISTED, true).await),
            LibrarySection::Albums | LibrarySection::Artists | LibrarySection::Playlists => {
                return Ok(Vec::new());
            }
            LibrarySection::Liked => Capability::Rating,
            LibrarySection::History => Capability::History,
            LibrarySection::Uploads => Capability::Uploads,
        };
        Err(ProviderError::Unsupported(missing))
    }

    /// A show and its episodes, from what is kept where that is less than
    /// half an hour old or its server does not answer.
    async fn podcast(&self, id: &PodcastId) -> Result<(Podcast, Vec<azmusic_model::Episode>)> {
        let mut raw = self.own(id.provider(), id.raw(), id)?;
        let known = lock(&self.inner.kept().await.state).find(&raw).is_some();
        if !known {
            let linked = lock(&self.inner.linked)
                .iter()
                .find(|(linked, _)| *linked == raw)
                .map(|(_, addresses)| addresses.clone())
                .ok_or_else(|| not_found(id))?;
            let found = self.inner.find(&linked, false).await?;
            if found != raw {
                // The link led on to a feed at another address. That is
                // where it leads from now on, without asking again.
                let kept = self.inner.kept().await;
                let address = lock(&kept.state)
                    .find(&found)
                    .map(|one| one.entry.address.clone());
                let mut linked = lock(&self.inner.linked);
                if let Some((_, addresses)) = linked.iter_mut().find(|(id, _)| *id == raw) {
                    addresses.splice(.., address);
                }
                raw = found;
            }
        }
        let one = self.inner.open(&raw).await?;
        let now = now();
        let episodes = one.show.episodes.iter();
        let episodes = episodes.filter_map(|episode| episode_of(&self.id, &one, episode, now));
        let followed = self.follows(&raw).await;
        let podcast = self
            .podcast_of(&one, followed)
            .ok_or_else(|| not_found(id))?;
        Ok((podcast, episodes.collect()))
    }

    async fn set_subscribed(&self, podcast: &PodcastId, on: bool) -> Result<()> {
        if on {
            self.subscribe(podcast).await
        } else {
            self.unsubscribe(podcast).await
        }
    }

    async fn resume_at(&self, track: &TrackId) -> Result<Option<Duration>> {
        Ok(self.position(track).await)
    }

    /// While an episode plays its place is written twice a minute at
    /// most; where playback leaves it, and when it has played to its
    /// end, at once.
    async fn note_position(&self, track: &TrackId, heard: Listened) -> Result<()> {
        match heard {
            Listened::SoFar(position) => self.set_position(track, position).await,
            Listened::LeftAt(position) => {
                self.set_position(track, position).await?;
                self.keep_positions().await;
                Ok(())
            }
            Listened::ToTheEnd => self.set_played(track, true).await,
        }
    }

    async fn import_subscriptions(&self, list: &[u8]) -> Result<azmusic_provider::Imported> {
        let imported = self.import_opml(list.to_vec()).await?;
        let count = |shows: usize| u32::try_from(shows).unwrap_or(u32::MAX);
        Ok(azmusic_provider::Imported {
            added: count(imported.added),
            already: count(imported.already),
            left_out: count(imported.left_out),
        })
    }

    /// One part: the shows that are followed. The newest episodes of
    /// them, which [`Self::library`] also answers as the library's
    /// tracks, are on the home page.
    fn library_sections(&self) -> Vec<LibrarySection> {
        vec![LibrarySection::Podcasts]
    }

    fn search_hint(&self) -> Option<String> {
        Some("Search your podcasts, or paste a feed's address".into())
    }
}
