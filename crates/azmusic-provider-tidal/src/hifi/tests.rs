// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Playing in a stand-in for TIDAL Hi-Fi, at ten times the pace.

pub(crate) mod stand;

use azmusic_provider::testkit::check_requirements;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpSocket};

use super::*;
use stand::{Nature, OTHER, Stand};

/// How long a second of the music takes here.
const SECOND: Duration = Duration::from_millis(100);

async fn stand_in(nature: Nature) -> (Stand, Hifi) {
    let stand = Stand::start(SECOND, nature).await;
    let hifi = Hifi::new(&stand.address(), PlayerPlaces::default()).with_second(SECOND);
    (stand, hifi)
}

/// A folder with a menu entry for TIDAL Hi-Fi in it, which starts a
/// script that writes down what it was started with.
struct Menu(std::path::PathBuf);

impl Menu {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("azmusic-hifi-{name}-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("applications")).unwrap();
        let script = "echo \"$APPIMAGE$*\" >> \"$0.started\"\n";
        std::fs::write(dir.join("start"), script).unwrap();
        let entry = format!(
            "[Desktop Entry]\nExec=/bin/sh \"{}\" --no-sandbox %U\n",
            dir.join("start").display()
        );
        std::fs::write(dir.join("applications/tidal-hifi.desktop"), entry).unwrap();
        Self(dir)
    }

    fn places(&self) -> PlayerPlaces {
        PlayerPlaces::only(&self.0, &self.0)
    }

    /// What it was started with, each time.
    fn started(&self) -> Vec<String> {
        let started = std::fs::read_to_string(self.0.join("start.started")).unwrap_or_default();
        started.lines().map(str::to_owned).collect()
    }
}

impl Drop for Menu {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// An address nothing answers at, for as long as the socket is kept: it
/// has the port and does not listen, so no other test is given it.
fn nowhere() -> (TcpSocket, String) {
    let socket = TcpSocket::new_v4().unwrap();
    socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let address = format!("http://{}", socket.local_addr().unwrap());
    (socket, address)
}

/// The next thing a session reports, which must not take for ever.
async fn next(session: &dyn PlayerSession) -> SessionEvent {
    tokio::time::timeout(Duration::from_secs(10), session.next_event())
        .await
        .expect("something is reported")
}

/// Everything a session reports, up to and with the first `last` is true
/// of. In a few letters each, and without the positions.
async fn until(session: &dyn PlayerSession, last: fn(&SessionEvent) -> bool) -> Vec<String> {
    let mut heard = Vec::new();
    loop {
        let event = next(session).await;
        let done = last(&event);
        match event {
            SessionEvent::Buffering => heard.push("buffering".to_owned()),
            SessionEvent::Playing => heard.push("playing".to_owned()),
            SessionEvent::Paused => heard.push("paused".to_owned()),
            SessionEvent::Position(_) => {}
            SessionEvent::Duration(long) => heard.push(format!("{} s long", long.as_secs())),
            SessionEvent::Finished => heard.push("finished".to_owned()),
            SessionEvent::Failed(error) => heard.push(format!("failed: {error}")),
        }
        if done {
            return heard;
        }
    }
}

/// Waits until a session says where in the track it is.
async fn position(session: &dyn PlayerSession) -> f64 {
    loop {
        if let SessionEvent::Position(at) = next(session).await {
            return at.as_secs_f64();
        }
    }
}

/// What a session has reported and nobody has read, once it has had time
/// to notice something.
async fn left_over(session: &dyn PlayerSession, stand: &Stand) -> Vec<SessionEvent> {
    stand.wait(3.0).await;
    let mut events = Vec::new();
    while let Ok(event) = tokio::time::timeout(Duration::ZERO, session.next_event()).await {
        events.push(event);
    }
    events
}

/// Has a session play its track, and waits until it does.
async fn begin(session: &dyn PlayerSession) {
    session
        .command(SessionCommand::SetVolume(1.0))
        .await
        .unwrap();
    session.command(SessionCommand::Play).await.unwrap();
    let heard = until(session, |event| matches!(event, SessionEvent::Playing)).await;
    assert_eq!(heard, ["buffering", "playing"]);
}

#[tokio::test]
async fn a_track_is_asked_for_by_its_id_and_followed() {
    let (stand, hifi) = stand_in(Nature::default()).await;
    let session = hifi.session("101", Some(Duration::from_secs(40)));
    session
        .command(SessionCommand::SetVolume(0.5))
        .await
        .unwrap();
    stand.wait(2.0).await;
    assert_eq!(
        stand.world().requests,
        0,
        "nothing is said before it is to play"
    );

    session.command(SessionCommand::Play).await.unwrap();
    let heard = until(&*session, |event| {
        matches!(event, SessionEvent::Duration(_))
    })
    .await;
    assert_eq!(heard, ["buffering", "playing", "40 s long"]);
    assert_eq!(
        stand.world().take_asked(),
        ["POST /player/play/track/101"],
        "once is enough"
    );
    // And from there on it says where it is.
    let mut at = position(&*session).await;
    for _ in 0..3 {
        let next = position(&*session).await;
        assert!(next > at, "{next} after {at}");
        at = next;
    }
    session.command(SessionCommand::Stop).await.unwrap();
    assert_eq!(stand.world().playing(), None);
    assert_eq!(stand.world().take_asked(), ["POST /player/pause"]);
    // Whatever comes after a stop is ignored.
    session.command(SessionCommand::Play).await.unwrap();
    assert_eq!(stand.world().take_asked(), [""; 0]);
}

#[tokio::test]
async fn it_is_as_loud_as_azmusic_from_the_first_moment() {
    let (stand, hifi) = stand_in(Nature::default()).await;
    let session = hifi.session("101", None);
    session
        .command(SessionCommand::SetVolume(0.5))
        .await
        .unwrap();
    session.command(SessionCommand::Play).await.unwrap();
    until(&*session, |event| matches!(event, SessionEvent::Playing)).await;
    stand.wait(3.0).await;
    {
        let mut world = stand.world();
        // Half of azmusic's volume is an eighth of the amplitude. The page
        // begins every track at its own, here as loud as it goes.
        let loud = world.heard_beside(0.125);
        assert!(world.heard("101") > 2.0);
        assert!(loud < 1.0, "{loud} s too loud");
    }
    session
        .command(SessionCommand::SetVolume(1.0))
        .await
        .unwrap();
    let before = stand.world().heard_beside(1.0);
    stand.wait(2.0).await;
    assert_eq!(stand.world().heard_beside(1.0), before);
}

#[tokio::test]
async fn a_track_ends_before_another_song_sounds() {
    // At a slower pace, so that a busy computer does not spoil it.
    let second = Duration::from_millis(200);
    for silent in [0.0, 1.0, 2.0] {
        let nature = Nature {
            silent: (0.0, silent),
            ..Nature::default()
        };
        let stand = Stand::start(second, nature).await;
        let hifi = Hifi::new(&stand.address(), PlayerPlaces::default()).with_second(second);
        // 5.4 seconds long, which the page calls 5.
        let session = hifi.session("102", None);
        begin(&*session).await;
        let heard = until(&*session, |event| matches!(event, SessionEvent::Finished)).await;
        assert_eq!(heard.last().map(String::as_str), Some("finished"));
        assert_eq!(stand.world().playing(), None);
        assert_eq!(stand.world().heard(OTHER), 0.0);
        let played = stand.world().heard("102");
        assert!((3.0..5.4).contains(&played), "{played} s of it");
        // The core lets go of it, and nothing is left to say.
        stand.world().take_asked();
        session.command(SessionCommand::Stop).await.unwrap();
        assert_eq!(stand.world().take_asked(), [""; 0]);
    }
}

/// What TIDAL Hi-Fi writes down when it does not find the link to the
/// track, or takes its time over a new one.
#[tokio::test]
async fn a_page_that_says_less_is_followed_too() {
    let (stand, hifi) = stand_in(Nature {
        no_link: true,
        silent: (3.0, 1.0),
        ..Nature::default()
    })
    .await;
    for _ in 0..2 {
        let session = hifi.session("101", None);
        begin(&*session).await;
        while position(&*session).await > 10.0 {}
        session
            .command(SessionCommand::Seek(Duration::from_secs(36)))
            .await
            .unwrap();
        until(&*session, |event| matches!(event, SessionEvent::Finished)).await;
        assert_eq!(stand.world().playing(), None);
        session.command(SessionCommand::Stop).await.unwrap();
        stand.wait(1.0).await;
    }
    assert_eq!(stand.world().heard(OTHER), 0.0);
    assert_eq!(
        stand.world().take_asked(),
        [
            "POST /player/play/track/101",
            // It had been playing for three seconds by the time it said
            // so, and is not sent back to the beginning.
            "PUT /player/seek/absolute?seconds=36.000",
            "POST /player/pause",
            // The same track again: asked for by its id it would go on
            // from where it ended, and to another at once.
            "PUT /player/seek/absolute?seconds=0.000",
            "POST /player/play",
            "PUT /player/seek/absolute?seconds=36.000",
            "POST /player/pause",
        ]
    );
}

/// The page has the track, and does not say so for certain.
#[tokio::test]
async fn a_track_the_user_had_left_there_begins_at_the_beginning() {
    let (stand, hifi) = stand_in(Nature {
        no_link: true,
        ..Nature::default()
    })
    .await;
    stand.world().user_left("101", 20.0);
    stand.wait(1.0).await;
    let session = hifi.session("101", None);
    begin(&*session).await;
    stand.wait(1.0).await;
    let (id, at) = stand.world().playing().expect("it plays");
    assert_eq!(id, "101");
    assert!(at < 5.0, "{at}");
    assert_eq!(
        stand.world().take_asked(),
        [
            "POST /player/play/track/101",
            "PUT /player/seek/absolute?seconds=0.000"
        ]
    );
}

#[tokio::test]
async fn it_pauses_goes_on_and_jumps() {
    let (stand, hifi) = stand_in(Nature::default()).await;
    let session = hifi.session("103", None);
    begin(&*session).await;
    stand.world().take_asked();

    session.command(SessionCommand::Pause).await.unwrap();
    until(&*session, |event| matches!(event, SessionEvent::Paused)).await;
    assert_eq!(stand.world().playing(), None);
    session
        .command(SessionCommand::Seek(Duration::from_millis(30_500)))
        .await
        .unwrap();
    // What it wrote down before the jump is not taken for a jump back.
    let said = left_over(&*session, &stand).await;
    assert!(
        said.iter()
            .all(|event| matches!(event, SessionEvent::Position(at) if at.as_secs() >= 30)),
        "{said:?}"
    );
    session.command(SessionCommand::Play).await.unwrap();
    let heard = until(&*session, |event| matches!(event, SessionEvent::Playing)).await;
    assert_eq!(heard, ["playing"]);
    let (_, at) = stand.world().playing().expect("it plays");
    assert!((30.5..32.0).contains(&at), "{at}");
    assert_eq!(
        stand.world().take_asked(),
        [
            "POST /player/pause",
            "PUT /player/seek/absolute?seconds=30.500",
            "POST /player/play"
        ]
    );
    // It is not said to have paused in between.
    let said = left_over(&*session, &stand).await;
    assert!(
        said.iter()
            .all(|event| matches!(event, SessionEvent::Position(_))),
        "{said:?}"
    );
    // Jumping to the very end is the end, and not another song.
    session
        .command(SessionCommand::Seek(Duration::from_secs(60)))
        .await
        .unwrap();
    until(&*session, |event| matches!(event, SessionEvent::Finished)).await;
    assert_eq!(stand.world().heard(OTHER), 0.0);
}

#[tokio::test]
async fn what_is_asked_while_it_begins_is_done_once_it_has() {
    let (stand, hifi) = stand_in(Nature::default()).await;
    let session = hifi.session("103", None);
    session.command(SessionCommand::Play).await.unwrap();
    session.command(SessionCommand::Pause).await.unwrap();
    session
        .command(SessionCommand::Seek(Duration::from_secs(20)))
        .await
        .unwrap();
    let heard = until(&*session, |event| {
        matches!(event, SessionEvent::Position(_))
    })
    .await;
    assert_eq!(heard, ["buffering", "paused"]);
    stand.wait(4.0).await;
    assert_eq!(stand.world().playing(), None, "it was stopped as it began");
    let sounded = stand.world().heard("103");
    assert!(sounded > 0.0 && sounded < 2.0, "{sounded} s of it sounded");

    session.command(SessionCommand::Play).await.unwrap();
    until(&*session, |event| matches!(event, SessionEvent::Playing)).await;
    stand.wait(1.0).await;
    let (id, at) = stand.world().playing().expect("it plays");
    assert_eq!(id, "103");
    assert!((20.0..23.0).contains(&at), "{at}");
}

#[tokio::test]
async fn a_track_stopped_before_it_begins_does_not_sound_on() {
    let (stand, hifi) = stand_in(Nature {
        delay: 3.0,
        ..Nature::default()
    })
    .await;
    let session = hifi.session("103", None);
    session.command(SessionCommand::Play).await.unwrap();
    session.command(SessionCommand::Stop).await.unwrap();
    drop(session);
    stand.wait(6.0).await;
    assert_eq!(stand.world().playing(), None);
    let sounded = stand.world().heard("103");
    assert!(sounded > 0.0 && sounded < 2.0, "{sounded} s of it sounded");
    // Nor does one the core drops without a word.
    let session = hifi.session("101", None);
    begin(&*session).await;
    drop(session);
    stand.wait(1.0).await;
    assert_eq!(stand.world().playing(), None);
}

#[tokio::test]
async fn a_newer_track_is_not_disturbed_by_the_one_before() {
    let (stand, hifi) = stand_in(Nature::default()).await;
    let before = hifi.session("103", None);
    begin(&*before).await;
    // Which has not been stopped, as when that took too long.
    let after = hifi.session("101", None);
    begin(&*after).await;
    stand.world().take_asked();
    before.command(SessionCommand::Pause).await.unwrap();
    before.command(SessionCommand::Stop).await.unwrap();
    stand.wait(2.0).await;
    assert_eq!(stand.world().take_asked(), [""; 0]);
    let (id, _) = stand.world().playing().expect("it plays on");
    assert_eq!(id, "101");
}

#[tokio::test]
async fn a_newer_track_that_waits_does_not_keep_the_one_before_from_being_stopped() {
    let (stand, hifi) = stand_in(Nature {
        delay: 3.0,
        ..Nature::default()
    })
    .await;
    let before = hifi.session("103", None);
    before.command(SessionCommand::Play).await.unwrap();
    before.command(SessionCommand::Stop).await.unwrap();
    // Loaded, and not told to play.
    let _after = hifi.session("101", None);
    stand.wait(6.0).await;
    assert_eq!(stand.world().playing(), None);
}

#[tokio::test]
async fn the_same_track_again_is_wound_back() {
    let (stand, hifi) = stand_in(Nature::default()).await;
    let first = hifi.session("103", None);
    begin(&*first).await;
    stand.wait(6.0).await;
    first.command(SessionCommand::Stop).await.unwrap();
    stand.wait(1.0).await;
    stand.world().take_asked();

    // Asked for by its id it would go on from where it was, or stop.
    let again = hifi.session("103", None);
    begin(&*again).await;
    assert_eq!(
        stand.world().take_asked(),
        [
            "PUT /player/seek/absolute?seconds=0.000",
            "POST /player/play"
        ]
    );
    let (_, at) = stand.world().playing().expect("it plays");
    assert!(at < 3.0, "{at}");
}

#[tokio::test]
async fn what_plays_there_already_makes_way() {
    let (stand, hifi) = stand_in(Nature::default()).await;
    stand.world().user_plays_another();
    stand.wait(1.0).await;
    let session = hifi.session("101", None);
    begin(&*session).await;
    assert_eq!(
        stand.world().take_asked(),
        ["POST /player/pause", "POST /player/play/track/101"]
    );
    let (id, _) = stand.world().playing().expect("it plays");
    assert_eq!(id, "101");
}

#[tokio::test]
async fn the_buttons_in_its_own_window_count() {
    let (stand, hifi) = stand_in(Nature::default()).await;
    let session = hifi.session("103", None);
    begin(&*session).await;
    stand.wait(2.0).await;
    stand.world().take_asked();
    stand.world().user_turns(false);
    until(&*session, |event| matches!(event, SessionEvent::Paused)).await;
    stand.world().user_turns(true);
    until(&*session, |event| matches!(event, SessionEvent::Playing)).await;
    stand.world().user_winds(50.0);
    while position(&*session).await < 50.0 {}
    assert_eq!(stand.world().take_asked(), [""; 0]);

    // Next, pressed there or on a keyboard whose key went there: azmusic
    // says what comes next.
    stand.world().user_plays_another();
    until(&*session, |event| matches!(event, SessionEvent::Finished)).await;
    assert_eq!(stand.world().playing(), None);
}

#[tokio::test]
async fn while_paused_its_window_is_the_users() {
    let (stand, hifi) = stand_in(Nature::default()).await;
    let session = hifi.session("103", None);
    begin(&*session).await;
    stand.wait(4.0).await;
    session.command(SessionCommand::Pause).await.unwrap();
    until(&*session, |event| matches!(event, SessionEvent::Paused)).await;
    stand.wait(1.0).await;
    stand.world().take_asked();

    stand.world().user_plays_another();
    let said = left_over(&*session, &stand).await;
    assert!(
        said.iter()
            .all(|event| matches!(event, SessionEvent::Position(at) if at.as_secs() < 10)),
        "{said:?}"
    );
    let (id, _) = stand.world().playing().expect("the user's song plays on");
    assert_eq!(id, OTHER);
    assert_eq!(stand.world().take_asked(), [""; 0]);

    // Asked to go on, the track comes back where it was.
    session.command(SessionCommand::Play).await.unwrap();
    until(&*session, |event| matches!(event, SessionEvent::Playing)).await;
    stand.wait(1.0).await;
    let (id, at) = stand.world().playing().expect("it plays");
    assert_eq!(id, "103");
    assert!((4.0..9.0).contains(&at), "{at}");
}

#[tokio::test]
async fn a_track_played_over_has_ended() {
    let (stand, hifi) = stand_in(Nature::default()).await;
    let session = hifi.session("103", None);
    begin(&*session).await;
    // Near the end, and then at the beginning: the page is set to repeat
    // the track, and was quicker than expected.
    stand.world().user_winds(57.6);
    while position(&*session).await < 57.0 {}
    stand.world().user_winds(0.0);
    until(&*session, |event| matches!(event, SessionEvent::Finished)).await;
    assert_eq!(stand.world().playing(), None);
}

#[tokio::test]
async fn a_track_that_does_not_begin_is_given_up_on() {
    let (stand, hifi) = stand_in(Nature {
        helpless: true,
        ..Nature::default()
    })
    .await;
    let session = hifi.session("101", None);
    session.command(SessionCommand::Play).await.unwrap();
    let heard = until(&*session, |event| matches!(event, SessionEvent::Failed(_))).await;
    assert_eq!(heard, ["buffering", &format!("failed: {NOT_BEGUN}")]);
    assert!(NOT_BEGUN.contains("signed in"));
    assert_eq!(stand.world().playing(), None);
}

#[tokio::test]
async fn a_preview_is_not_played_for_the_track() {
    let nature = Nature {
        previews: true,
        ..Nature::default()
    };
    let (stand, hifi) = stand_in(nature).await;
    let session = hifi.session("103", Some(Duration::from_secs(60)));
    begin(&*session).await;
    let heard = until(&*session, |event| matches!(event, SessionEvent::Failed(_))).await;
    assert_eq!(
        heard,
        [format!(
            "failed: this track cannot be played: {ONLY_PREVIEW}"
        )]
    );
    assert_eq!(stand.world().playing(), None);
    // A track that is no longer than that is not a preview.
    let short = hifi.session("102", Some(Duration::from_secs(5)));
    begin(&*short).await;
    let heard = until(&*short, |event| matches!(event, SessionEvent::Duration(_))).await;
    assert_eq!(heard, ["5 s long"]);
}

#[tokio::test]
async fn it_says_when_it_is_closed() {
    let (stand, hifi) = stand_in(Nature::default()).await;
    let session = hifi.session("103", None);
    begin(&*session).await;
    stand.close();
    let heard = until(&*session, |event| matches!(event, SessionEvent::Failed(_))).await;
    assert_eq!(
        heard.last().map(String::as_str),
        Some(&*format!("failed: {CLOSED}"))
    );
    session.command(SessionCommand::Stop).await.unwrap();
}

#[tokio::test]
async fn one_that_is_not_installed_is_missing() {
    let (_kept, address) = nowhere();
    let hifi = Hifi::new(
        address.trim_start_matches("http://"),
        PlayerPlaces::default(),
    );
    let needed = hifi.requirement().await;
    check_requirements(std::slice::from_ref(&needed));
    assert_eq!(needed.state, RequirementState::Missing);
    assert_eq!(needed.advice, GET_IT);
    let session = hifi.session("101", None);
    let error = session.command(SessionCommand::Play).await.unwrap_err();
    assert!(error.to_string().ends_with(GET_IT), "{error}");

    // One on another computer is not started on this one, and installing
    // it here is no help.
    let menu = Menu::new("elsewhere");
    let elsewhere = Hifi::new("http://192.0.2.7:47836", menu.places());
    assert_eq!(elsewhere.installed(), None);
    let (state, advice) = elsewhere.absent();
    assert_eq!(state, RequirementState::Broken);
    assert!(advice.contains("http://192.0.2.7:47836"), "{advice}");
    let here = Hifi::new(PLAYER_ADDRESS, menu.places());
    assert!(here.installed().is_some());
}

#[tokio::test]
async fn a_page_that_is_still_loading_is_asked_once_more() {
    let nature = Nature {
        loading: 4.0,
        ..Nature::default()
    };
    let (stand, hifi) = stand_in(nature).await;
    let session = hifi.session("101", None);
    begin(&*session).await;
    let asked = stand.world().take_asked();
    assert_eq!(asked, ["POST /player/play/track/101"; 2]);
}

#[tokio::test]
async fn it_is_started_when_there_is_something_to_play() {
    let menu = Menu::new("started");
    let (kept, address) = nowhere();
    let hifi = Hifi::new(&address, menu.places()).with_second(SECOND);
    // Not running is nothing to complain of.
    let needed = hifi.requirement().await;
    check_requirements(std::slice::from_ref(&needed));
    assert!(needed.is_met());
    assert_eq!(
        needed.location,
        Some(menu.0.join("applications/tidal-hifi.desktop"))
    );
    assert!(needed.note.is_some_and(|note| note.contains("not running")));
    assert_eq!(menu.started(), [""; 0], "asking does not start it");

    let first = hifi.session("103", None);
    first.command(SessionCommand::Play).await.unwrap();
    assert!(matches!(next(&*first).await, SessionEvent::Buffering));
    first.command(SessionCommand::Stop).await.unwrap();
    // The user has moved on before it was there. It is not started again.
    let session = hifi.session("101", None);
    session.command(SessionCommand::Play).await.unwrap();
    // Nobody is there to hear of it yet, which is no fault.
    let quieter = SessionCommand::SetVolume(0.5);
    session.command(quieter).await.unwrap();
    tokio::time::sleep(SECOND * 5).await;
    assert_eq!(menu.started(), ["--no-sandbox"]);

    let port = kept.local_addr().unwrap().port();
    drop(kept);
    let stand = Stand::start_on(
        port,
        SECOND,
        Nature {
            loading: 4.0,
            ..Nature::default()
        },
    )
    .await;
    let heard = until(&*session, |event| matches!(event, SessionEvent::Playing)).await;
    assert_eq!(heard, ["buffering", "playing"]);
    let (id, _) = stand.world().playing().expect("it plays");
    assert_eq!(id, "101");
    let asked = stand.world().take_asked();
    assert_eq!(asked, ["POST /player/play/track/101"; 2], "once unheard");
    stand.wait(3.0).await;
    let louder = stand.world().heard_beside(0.125);
    assert!(louder < 1.0, "{louder} s at another volume");
    session.command(SessionCommand::Stop).await.unwrap();

    // Running, it is not started again; closed, it is.
    let again = hifi.session("102", None);
    begin(&*again).await;
    assert_eq!(menu.started().len(), 1);
    again.command(SessionCommand::Stop).await.unwrap();
    stand.close();
    stand.wait(1.0).await;
    let last = hifi.session("102", None);
    last.command(SessionCommand::Play).await.unwrap();
    tokio::time::sleep(SECOND * 5).await;
    assert_eq!(menu.started().len(), 2);
}

#[tokio::test]
async fn one_that_never_answers_is_given_up_on() {
    let menu = Menu::new("silent");
    let (_kept, address) = nowhere();
    let hifi = Hifi::new(&address, menu.places()).with_second(SECOND / 5);
    let session = hifi.session("101", None);
    session.command(SessionCommand::Play).await.unwrap();
    let heard = until(&*session, |event| matches!(event, SessionEvent::Failed(_))).await;
    assert_eq!(heard, ["buffering", &format!("failed: {NOT_ANSWERING}")]);
}

#[tokio::test]
async fn closing_it_while_paused_is_no_failure_until_it_is_to_play() {
    let (stand, hifi) = stand_in(Nature::default()).await;
    let session = hifi.session("103", None);
    begin(&*session).await;
    session.command(SessionCommand::Pause).await.unwrap();
    until(&*session, |event| matches!(event, SessionEvent::Paused)).await;
    stand.close();
    stand.wait(4.0).await;
    let said = left_over(&*session, &stand).await;
    assert!(
        said.iter()
            .all(|event| matches!(event, SessionEvent::Position(_))),
        "{said:?}"
    );
    // Nor is it started by itself: this one is not installed.
    let error = session.command(SessionCommand::Play).await.unwrap_err();
    assert!(error.to_string().ends_with(GET_IT), "{error}");
}

#[tokio::test]
async fn one_that_cannot_be_told_what_to_play_says_so() {
    let (_stand, hifi) = stand_in(Nature {
        version: "8.1.3",
        able: false,
        ..Nature::default()
    })
    .await;
    let session = hifi.session("101", None);
    let error = session.command(SessionCommand::Play).await.unwrap_err();
    assert_eq!(error.to_string(), NOT_ABLE);
}

#[tokio::test]
async fn what_it_needs_is_told_apart() {
    let of = |nature: Nature| async move {
        let (stand, hifi) = stand_in(nature).await;
        let requirement = hifi.requirement().await;
        check_requirements(std::slice::from_ref(&requirement));
        assert_eq!(stand.world().playing(), None, "asking plays nothing");
        requirement
    };
    let fine = of(Nature::default()).await;
    assert_eq!(fine.state, RequirementState::Ok);
    assert_eq!(fine.version.as_deref(), Some("9.1.0"));

    let old = of(Nature {
        version: "8.1.3",
        able: false,
        ..Nature::default()
    })
    .await;
    assert_eq!(old.state, RequirementState::TooOld);
    assert_eq!(old.version.as_deref(), Some("8.1.3"));

    let switched_off = of(Nature {
        able: false,
        ..Nature::default()
    })
    .await;
    assert_eq!(switched_off.state, RequirementState::Broken);
    assert!(switched_off.advice.contains("Playback control"));

    // Something else has its port, or nothing has.
    let stranger = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", stranger.local_addr().unwrap());
    let answering = tokio::spawn(async move {
        let (mut stream, _) = stranger.accept().await.unwrap();
        let mut request = [0u8; 1024];
        let read = stream.read(&mut request).await.unwrap();
        let answer = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";
        stream.write_all(answer).await.unwrap();
        String::from_utf8_lossy(&request[..read]).into_owned()
    });
    let hifi = Hifi::new(&address, PlayerPlaces::default());
    let taken = hifi.requirement().await;
    check_requirements(std::slice::from_ref(&taken));
    assert_eq!(taken.state, RequirementState::Broken);
    assert!(taken.advice.contains("Something else answers"));
    let asked = answering.await.unwrap();
    assert!(asked.starts_with("GET /swagger.json "), "{asked}");
    let absent = hifi.requirement().await;
    check_requirements(std::slice::from_ref(&absent));
    assert_eq!(absent.state, RequirementState::Missing);
}

#[test]
fn a_page_is_read_as_far_as_it_goes() {
    let read = |text: &str| Page::read(text.as_bytes());
    assert_eq!(read("not json"), None);
    assert_eq!(read("{}"), None);
    let bare = read(r#"{"status":"paused","trackId":null,"durationInSeconds":null}"#).unwrap();
    assert_eq!(bare, Page::default());
    assert!(!bare.has("101"));

    let on = |track: &str| Page {
        track: track.to_owned(),
        ..Page::default()
    };
    // The digits of a link to the track, or to the track on its album.
    assert!(on("101").has("101") && on("101").surely_has("101"));
    assert!(on("201101").surely_has("101"));
    assert!(!on("201102").has("101"));
    // An address says what page is open and no more.
    for address in [
        "https://tidal.invalid/track/101",
        "https://tidal.invalid/album/201/track/101?u",
        "https://tidal.invalid/track/101/",
    ] {
        assert!(on(address).has("101") && !on(address).surely_has("101"));
    }
    assert!(!on("https://tidal.invalid/track/102?from=101").has("101"));
}

/// What the page says is worked back to when the track really ends, over
/// every way its rounding and its half seconds can fall.
#[test]
fn the_end_is_never_put_too_late_and_seldom_far_too_soon() {
    let mut cut = Vec::new();
    for tenths in 0..10 {
        // Between 20 and 21 seconds long.
        let length = 20.0 + f64::from(tenths) / 10.0;
        for phase in 0..10 {
            for start in 0..5 {
                // The page writes itself down at `written`, `written` +
                // 0.5 and so on; the track began at `begun`.
                let begun = 3.0 + f64::from(start) * 0.07;
                let written = f64::from(phase) * 0.05;
                let shown = |at: f64| {
                    let last = written + ((at - written) / 0.5).floor() * 0.5;
                    (last - begun).max(0.0).round()
                };
                let mut clock = Clock::default();
                let mut at = begun + 1.0;
                let end = loop {
                    if let Some(end) = clock.end(length.round())
                        && end <= at + 0.25
                    {
                        break end;
                    }
                    at += 0.25;
                    clock.seen(at, shown(at), length.round());
                };
                let real = begun + length;
                assert!(end <= real, "{} s too late", end - real);
                cut.push(real - end);
            }
        }
    }
    let most = cut.iter().copied().fold(0.0, f64::max);
    let mean = cut.iter().sum::<f64>() / cut.len() as f64;
    assert!(most < 1.9, "at most {most} s are lost");
    assert!(mean < 1.0, "{mean} s are lost on the average");
}

#[test]
fn a_clock_follows_a_track_that_stands_still_or_jumps() {
    let mut clock = Clock::default();
    assert_eq!(clock.end(10.0), None);
    // From the beginning, looked at four times a second.
    let look = |clock: &mut Clock, from: f64, to: f64, begun: f64, length: f64| {
        let mut at = from;
        while at < to {
            clock.seen(at, (at - begun).floor(), length);
            at += 0.25;
        }
    };
    look(&mut clock, 0.0, 5.0, 0.0, 9.0);
    assert_eq!(clock.end(9.0), None, "it is far from its end");
    // It stood still for four seconds, and is that much later.
    look(&mut clock, 9.0, 12.0, 4.0, 9.0);
    let late = clock.end(9.0).unwrap();
    assert!((11.0..13.0).contains(&late), "{late}");
    // Nothing new is written down at the end, which is not put off.
    for at in [12.0, 13.0, 14.0] {
        clock.seen(at, 7.0, 9.0);
    }
    assert_eq!(clock.end(9.0), Some(late));
    // Someone moved it ahead by twenty.
    look(&mut clock, 14.0, 17.0, -14.0, 32.0);
    let ahead = clock.end(32.0).unwrap();
    assert!((16.0..18.0).contains(&ahead), "{ahead}");
}
