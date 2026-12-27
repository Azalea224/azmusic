// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Looks for new episodes of the podcasts that are followed.
//!
//! The provider asks a feed only when someone opens its show, or when
//! it is told to look ([`PodcastsProvider::refresh`]); this task picks
//! the moments for the second:
//!
//! - when the source comes on show, which is also when azmusic starts
//!   with it on show;
//! - then [`BETWEEN_LOOKS`] after each look has ended, for as long as it
//!   stays there;
//! - when a list of shows was handed to it while it is on show, since
//!   a show that was only named in a list has nothing but an address. One
//!   that is handed over during a look has another follow that look.
//!
//! Never for a source that is off, and never while another source is on
//! show: nothing keeps time then. A look that is under way when the
//! source leaves the window is let go of.
//!
//! A feed that could not be asked is the source's note in the settings,
//! not a failure the window puts up: the look was nobody's request. The
//! note is counted from what the provider keeps, with nothing asked of
//! anyone: after every look, one that found nothing due included, since
//! the trouble may be from the run before; and when a show is followed or
//! let go of, so that it does not go on about a show that is no longer
//! there.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use azmusic_core::{App, Command, Event, Heard, Listener};
use azmusic_model::ProviderId;
use azmusic_provider::Provider;
use azmusic_provider_podcasts::{LEFT_ALONE, PodcastsProvider, Refreshed};
use tokio::time::Instant;

/// The time from the end of one look to the next while the source stays
/// on show. The provider passes over a feed that answered less than
/// [`LEFT_ALONE`] ago, so this is a little more than that: were it the
/// same, or counted from the look's beginning, the feeds that took a
/// moment to answer would be passed over every other time.
const BETWEEN_LOOKS: Duration = LEFT_ALONE.saturating_add(Duration::from_secs(60));

/// What the task asks of the source.
trait Shows {
    /// Asks the feeds that are due for new episodes.
    async fn look(&self) -> Refreshed;

    /// How many of the shows followed could not be asked when they last
    /// were. Asks nothing of anyone.
    async fn troubled(&self) -> usize;
}

impl Shows for PodcastsProvider {
    async fn look(&self) -> Refreshed {
        self.refresh().await
    }

    async fn troubled(&self) -> usize {
        let shows = self.subscriptions().await;
        shows.iter().filter(|show| show.trouble.is_some()).count()
    }
}

/// What the settings say about the source. Nothing while every show
/// could be asked.
fn note(troubled: usize) -> String {
    match troubled {
        0 => String::new(),
        1 => "1 of your podcasts could not be asked for new episodes.".to_owned(),
        shows => format!("{shows} of your podcasts could not be asked for new episodes."),
    }
}

/// Runs for as long as the application does.
pub(crate) async fn run(app: App, podcasts: Arc<PodcastsProvider>) {
    let source = podcasts.id().clone();
    keep_looking(app, source, BETWEEN_LOOKS, podcasts).await;
}

/// Whether the source is the one the window shows.
fn on_show(app: &App, source: &ProviderId) -> bool {
    app.source().as_ref() == Some(source)
}

/// What a look was ended by.
enum Ended {
    /// It was done.
    Done(Refreshed),
    /// The source left the window first.
    LetGo,
    /// The application is closing.
    Closed,
}

/// Looks, unless the source leaves the window meanwhile. `again` is set
/// when shows were handed over that this look may know nothing of.
async fn look_once(
    app: &App,
    source: &ProviderId,
    events: &mut Listener,
    again: &mut bool,
    look: impl Future<Output = Refreshed>,
) -> Ended {
    tokio::pin!(look);
    loop {
        tokio::select! {
            looked = &mut look => return Ended::Done(looked),
            heard = events.recv() => match heard {
                Some(Heard::Event(Event::SourceChanged)) if !on_show(app, source) => {
                    return Ended::LetGo;
                }
                Some(Heard::Event(Event::SubscriptionsImported { provider, .. }))
                    if provider == *source =>
                {
                    *again = true;
                }
                Some(Heard::Event(_)) => {}
                Some(Heard::Missed) => {
                    if !on_show(app, source) {
                        return Ended::LetGo;
                    }
                    *again = true;
                }
                None => return Ended::Closed,
            },
        }
    }
}

/// The task, with the shows and the time between two looks as
/// parameters.
async fn keep_looking<S: Shows>(app: App, source: ProviderId, between: Duration, shows: Arc<S>) {
    // Listening first, so that no change falls between the two.
    let mut events = app.listen();
    // When the next look is due while the source stays on show. `None`
    // while it is not on show, and until the first look has ended.
    let mut due: Option<Instant> = None;
    let mut shown = false;
    let mut look_now = false;
    loop {
        let showing = on_show(&app, &source);
        if showing && (!shown || look_now) {
            look_now = false;
            shown = true;
            let look = shows.look();
            let ended = look_once(&app, &source, &mut events, &mut look_now, look).await;
            due = Some(Instant::now() + between);
            match ended {
                Ended::Done(refreshed) => {
                    let troubled = shows.troubled().await;
                    if !told(&app, &source, refreshed, troubled).await {
                        return;
                    }
                }
                Ended::LetGo => {}
                Ended::Closed => return,
            }
            continue;
        }
        shown = showing;
        if !showing {
            due = None;
            look_now = false;
        }
        let next = async {
            match due {
                Some(due) => tokio::time::sleep_until(due).await,
                // Nothing keeps time while another source is on show.
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            heard = events.recv() => match heard {
                Some(Heard::Event(Event::SubscriptionsImported { provider, .. }))
                    if provider == source =>
                {
                    look_now = true;
                }
                Some(Heard::Event(Event::SubscriptionChanged { podcast, .. }))
                    if podcast.provider() == &source =>
                {
                    // The show let go of may be the one in trouble.
                    if !said(&app, &source, shows.troubled().await).await {
                        return;
                    }
                }
                // Whether it is on show is read again at the top.
                Some(Heard::Event(_)) => {}
                // What is said once is still told after this. Should an
                // import be gone even so, a look makes up for it, and one
                // that was not needed finds hardly a feed that is due.
                Some(Heard::Missed) => look_now = true,
                None => return,
            },
            () = next => look_now = true,
        }
    }
}

/// Tells the core how many shows are in trouble, as the source's note.
/// `false` once the core has gone.
async fn said(app: &App, source: &ProviderId, troubled: usize) -> bool {
    let said = Command::SetSourceNote {
        provider: source.clone(),
        note: note(troubled),
    };
    app.dispatch(said).await.is_ok()
}

/// Tells the core how a look went. `false` once the core has gone.
async fn told(app: &App, source: &ProviderId, refreshed: Refreshed, troubled: usize) -> bool {
    let Refreshed {
        asked,
        new_episodes,
        first_heard,
        failed,
    } = refreshed;
    if asked > 0 {
        tracing::debug!(
            asked,
            new_episodes,
            first_heard,
            failed,
            "looked for new episodes"
        );
    }
    if !said(app, source, troubled).await {
        return false;
    }
    if new_episodes == 0 && first_heard == 0 {
        return true;
    }
    // What the source lists is out of date: pages of it fetched before
    // this are read again.
    let refreshed = Command::NoteSourceRefreshed(source.clone());
    app.dispatch(refreshed).await.is_ok()
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use azmusic_audio::NullEngine;
    use azmusic_core::{LibrarySection, Settings};
    use azmusic_model::Item;
    use azmusic_provider::testkit::FakeProvider;

    use super::*;

    /// The time between two looks in these tests, on a clock that only
    /// moves when everything waits.
    const BETWEEN: Duration = Duration::from_secs(60);

    /// A folder of a test's own, gone when the test is.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            static MADE: AtomicUsize = AtomicUsize::new(0);
            let made = MADE.fetch_add(1, Ordering::Relaxed);
            let name = format!("azmusic-podcasts-task-{}-{made}", std::process::id());
            let folder = std::env::temp_dir().join(name);
            std::fs::create_dir_all(&folder).expect("a folder");
            Self(folder)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A core with the made-up service and the podcasts, which keep
    /// their shows in a folder nothing here makes.
    fn app(on_show: &str) -> (App, ProviderId) {
        let folder = std::env::temp_dir().join("azmusic-no-such-folder-of-podcasts");
        app_in(on_show, folder)
    }

    /// The same, with the shows kept in `folder`.
    fn app_in(on_show: &str, folder: PathBuf) -> (App, ProviderId) {
        app_of(on_show, Arc::new(PodcastsProvider::new(folder)))
    }

    /// The same with the podcasts themselves.
    fn app_of(on_show: &str, podcasts: Arc<PodcastsProvider>) -> (App, ProviderId) {
        let source = podcasts.id().clone();
        let fake = Arc::new(FakeProvider::new());
        let providers: [Arc<dyn Provider>; 2] = [fake, podcasts];
        let app = App::new(providers, Arc::new(NullEngine::new()));
        let mut settings = Settings::default();
        settings.sources.enabled = vec!["fake".into(), source.as_str().to_owned()];
        on_show.clone_into(&mut settings.sources.current);
        app.restore(settings);
        (app, source)
    }

    /// Shows whose every look says that one had a new episode and one
    /// could not be asked, and that count the looks.
    #[derive(Default)]
    struct Counted {
        looks: AtomicUsize,
        /// How long a look takes.
        takes: Duration,
        /// Whether no feed is ever due.
        none_due: bool,
        /// How many are in trouble.
        troubled: AtomicUsize,
    }

    impl Shows for Counted {
        async fn look(&self) -> Refreshed {
            self.looks.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(self.takes).await;
            if self.none_due {
                return Refreshed::default();
            }
            self.troubled.store(1, Ordering::SeqCst);
            Refreshed {
                asked: 2,
                new_episodes: 1,
                failed: 1,
                ..Refreshed::default()
            }
        }

        async fn troubled(&self) -> usize {
            self.troubled.load(Ordering::SeqCst)
        }
    }

    impl Counted {
        fn looks(&self) -> usize {
            self.looks.load(Ordering::SeqCst)
        }
    }

    /// Starts the task with such shows.
    fn started(app: &App, source: &ProviderId) -> Arc<Counted> {
        started_with(app, source, Counted::default())
    }

    fn started_with(app: &App, source: &ProviderId, shows: Counted) -> Arc<Counted> {
        let shows = Arc::new(shows);
        let task = keep_looking(app.clone(), source.clone(), BETWEEN, shows.clone());
        tokio::spawn(task);
        shows
    }

    /// Hands a list with one show over, whose feed is at `address`.
    async fn import(app: &App, source: &ProviderId, scratch: &Scratch, address: &str) {
        let file = scratch.0.join("list.opml");
        let list = format!("<opml><body><outline xmlUrl='{address}'/></body></opml>");
        std::fs::write(&file, list).expect("it is written");
        let provider = source.clone();
        let handed = Command::ImportSubscriptions { provider, file };
        app.dispatch(handed).await.expect("the list is taken");
    }

    /// A server on this computer that has one feed, whatever it is asked
    /// for. Answers the feed's address.
    fn feed(title: &str) -> String {
        let feed = format!(
            "<rss><channel><title>{title}</title><item><title>Night 1</title>\
             <enclosure url='/1.mp3' type='audio/mpeg'/></item></channel></rss>"
        );
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let address = listener.local_addr().expect("an address");
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut lines = BufReader::new(&stream).lines();
                while lines
                    .next()
                    .is_some_and(|line| line.is_ok_and(|line| !line.is_empty()))
                {}
                let length = feed.len();
                let _ = write!(
                    &stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{feed}"
                );
            }
        });
        format!("http://{address}/feed")
    }

    fn note_of(app: &App, source: &ProviderId) -> String {
        let listed = app.sources();
        let row = listed.iter().find(|row| &row.id == source).expect("listed");
        row.note.clone()
    }

    async fn show(app: &App, id: &ProviderId) {
        let shown = Command::SetCurrentSource(id.clone());
        app.dispatch(shown).await.expect("it is on");
    }

    async fn a_moment() {
        tokio::time::sleep(BETWEEN / 4).await;
    }

    /// Waits, on the real clock, until something is so.
    async fn until(so: impl Fn() -> bool) {
        for _ in 0..500 {
            if so() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("waited five seconds for it");
    }

    #[tokio::test(start_paused = true)]
    async fn new_episodes_are_looked_for_while_the_source_is_on_show() {
        let (app, source) = app("podcasts");
        let mut events = app.subscribe();
        let looks = started(&app, &source);
        a_moment().await;
        assert_eq!(looks.looks(), 1, "as azmusic starts");
        // How it went is the source's note, and its pages are read
        // again; nothing is put up as a failure.
        let heard: Vec<Event> = std::iter::from_fn(|| events.try_recv().ok()).collect();
        let refreshed = Event::SourceRefreshed(source.clone());
        assert_eq!(heard, [Event::SourceNoteChanged, refreshed]);
        assert_eq!(
            note_of(&app, &source),
            "1 of your podcasts could not be asked for new episodes."
        );

        // And again each time that long has passed.
        tokio::time::sleep(BETWEEN).await;
        assert_eq!(looks.looks(), 2);
        tokio::time::sleep(BETWEEN).await;
        assert_eq!(looks.looks(), 3);
    }

    #[tokio::test(start_paused = true)]
    async fn nothing_is_looked_for_while_another_source_is_on_show() {
        let (app, source) = app("fake");
        let fake = ProviderId::new("fake").expect("an id");
        let looks = started(&app, &source);
        tokio::time::sleep(BETWEEN * 3).await;
        assert_eq!(looks.looks(), 0);

        // It comes on show: a look, at once.
        show(&app, &source).await;
        a_moment().await;
        assert_eq!(looks.looks(), 1);
        // Gone again, nothing keeps time for it.
        show(&app, &fake).await;
        tokio::time::sleep(BETWEEN * 3).await;
        assert_eq!(looks.looks(), 1);
        show(&app, &source).await;
        a_moment().await;
        assert_eq!(looks.looks(), 2);

        // Switched off, it is not on show either.
        let off = Command::SetSourceEnabled {
            provider: source.clone(),
            on: false,
        };
        app.dispatch(off).await.expect("the other one is on");
        tokio::time::sleep(BETWEEN * 3).await;
        assert_eq!(looks.looks(), 2);
    }

    #[tokio::test]
    async fn a_list_of_shows_is_looked_at_once_it_was_handed_over() {
        let scratch = Scratch::new();
        let (app, source) = app_in("podcasts", scratch.0.join("kept"));
        let looks = started(&app, &source);
        until(|| looks.looks() == 1).await;

        // A file that is no list is said in words and hands nothing
        // over, so nothing is looked for.
        let import = |name: &str, list: &str| {
            let file = scratch.0.join(name);
            std::fs::write(&file, list).expect("it is written");
            let provider = source.clone();
            Command::ImportSubscriptions { provider, file }
        };
        let _ = app.dispatch(import("no-list", "<html></html>")).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(looks.looks(), 1);

        // Following the shows of a list asks none of them anything:
        // that is what the look after it is for.
        let list = "<opml><body><outline xmlUrl='https://feeds.invalid/a'/></body></opml>";
        let handed = app.dispatch(import("list.opml", list)).await;
        handed.expect("the list is taken");
        until(|| looks.looks() == 2 && !note_of(&app, &source).is_empty()).await;

        // A show let go of is no longer counted among those in trouble,
        // and nothing is asked to learn that.
        looks.troubled.store(0, Ordering::SeqCst);
        let followed = app.library(&source, LibrarySection::Podcasts).await;
        let Some(Item::Podcast(show)) = followed.expect("a list").into_iter().next() else {
            panic!("the show of the list is followed");
        };
        let let_go = Command::SetSubscribed {
            podcast: show.id,
            on: false,
        };
        app.dispatch(let_go).await.expect("it is let go of");
        until(|| note_of(&app, &source).is_empty()).await;
        assert_eq!(looks.looks(), 2);
    }

    #[tokio::test]
    async fn what_was_heard_of_imported_shows_is_told_to_the_window() {
        let scratch = Scratch::new();
        let podcasts = Arc::new(PodcastsProvider::new(scratch.0.join("kept")));
        let (app, source) = app_of("podcasts", podcasts.clone());
        let mut events = app.subscribe();
        tokio::spawn(run(app.clone(), podcasts));

        import(&app, &source, &scratch, &feed("The Lamp")).await;
        let refreshed = async {
            loop {
                let event = events.recv().await.expect("the core is there");
                if event == Event::SourceRefreshed(source.clone()) {
                    return;
                }
            }
        };
        let refreshed = tokio::time::timeout(Duration::from_secs(10), refreshed).await;
        refreshed.expect("the pages are to be read again");
        let listed = app.library(&source, LibrarySection::Podcasts).await;
        let listed = listed.expect("a list");
        assert!(matches!(&listed[..], [Item::Podcast(show)] if show.title == "The Lamp"));
    }

    #[tokio::test(start_paused = true)]
    async fn the_time_to_the_next_look_begins_when_one_has_ended() {
        let (app, source) = app("podcasts");
        let takes = BETWEEN / 2;
        let slow = Counted {
            takes,
            ..Counted::default()
        };
        let looks = started_with(&app, &source, slow);
        a_moment().await;
        assert_eq!(looks.looks(), 1);
        tokio::time::sleep(BETWEEN).await;
        assert_eq!(looks.looks(), 1, "its feeds have just answered");
        tokio::time::sleep(takes).await;
        assert_eq!(looks.looks(), 2);
        assert!(BETWEEN_LOOKS > LEFT_ALONE);
    }

    #[tokio::test]
    async fn a_list_that_comes_during_a_look_has_another_follow_it() {
        let scratch = Scratch::new();
        let (app, source) = app_in("podcasts", scratch.0.join("kept"));
        let slow = Counted {
            takes: Duration::from_millis(500),
            ..Counted::default()
        };
        let looks = started_with(&app, &source, slow);
        until(|| looks.looks() == 1).await;
        import(&app, &source, &scratch, "https://feeds.invalid/a").await;
        assert_eq!(looks.looks(), 1, "the first is still under way");
        until(|| looks.looks() == 2).await;
        tokio::time::sleep(Duration::from_millis(700)).await;
        assert_eq!(looks.looks(), 2, "and that is all");
    }

    #[tokio::test]
    async fn a_list_is_looked_at_though_the_task_fell_behind_the_events() {
        let scratch = Scratch::new();
        let (app, source) = app_in("podcasts", scratch.0.join("kept"));
        let looks = started(&app, &source);
        until(|| looks.looks() == 1 && !note_of(&app, &source).is_empty()).await;
        import(&app, &source, &scratch, "https://feeds.invalid/a").await;
        // More than the channel holds, and the task gets no turn between
        // them: nothing here waits for anything.
        let fake = ProviderId::new("fake").expect("an id");
        for number in 0..600 {
            let said = Command::SetSourceNote {
                provider: fake.clone(),
                note: number.to_string(),
            };
            app.dispatch(said).await.expect("it is noted");
        }
        assert_eq!(looks.looks(), 1, "it had no turn");
        until(|| looks.looks() >= 2).await;
    }

    #[tokio::test(start_paused = true)]
    async fn trouble_from_before_is_said_though_nothing_is_due() {
        let (app, source) = app("podcasts");
        let mut events = app.subscribe();
        let kept = Counted {
            none_due: true,
            troubled: AtomicUsize::new(2),
            ..Counted::default()
        };
        started_with(&app, &source, kept);
        a_moment().await;
        assert_eq!(note_of(&app, &source), note(2));
        let heard: Vec<Event> = std::iter::from_fn(|| events.try_recv().ok()).collect();
        assert_eq!(heard, [Event::SourceNoteChanged], "no page is read again");
    }

    #[test]
    fn shows_in_trouble_are_counted_in_a_sentence() {
        assert_eq!(note(0), "");
        assert!(note(1).starts_with("1 of your podcasts could not"));
        assert!(note(3).starts_with("3 of your podcasts could not"));
    }
}
