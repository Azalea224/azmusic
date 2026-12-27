// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tests of the engine with streams that carry a sign-in.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use azmusic_provider::{OwnServer, StreamDescriptor};

use super::tests::{Dash, Tone, collect_until};
use super::*;
use crate::stand_in::{
    ELSEWHERE, HOME, HUNG_UP, Reply, StandIn, assert_asked_without_sign_in, assert_signed, own,
    relay, signed,
};

/// A tone as a file for a server to hand out.
fn tone(name: &str, seconds: u32) -> Vec<u8> {
    std::fs::read(&Tone::lasting(&format!("relayed-{name}"), seconds).0).unwrap()
}

/// An engine whose relay takes the stand-ins' certificate for good. mpv
/// itself never sees one: it is only ever given addresses of the relay.
fn engine() -> MpvEngine {
    let options = MpvOptions {
        audio_output: Some("null".into()),
        runtime: None,
    };
    MpvEngine::with_relay(&options, Some(relay()))
        .expect("mpv should start with a null audio output")
}

fn playing(event: &AudioEvent) -> bool {
    *event == AudioEvent::State(EngineState::Playing)
}

fn finished(event: &AudioEvent) -> bool {
    *event == AudioEvent::Finished
}

fn failed(event: &AudioEvent) -> bool {
    matches!(event, AudioEvent::Failed(_))
}

/// Plays a stream to its end.
fn play_through(engine: &MpvEngine, stream: &StreamDescriptor) {
    let mut events = engine.subscribe();
    engine.load(stream, true).unwrap();
    let seen = collect_until(&mut events, |e| finished(e) || failed(e));
    assert!(finished(seen.last().unwrap()), "{seen:?}");
}

#[test]
fn a_sign_in_does_not_follow_a_redirect_to_another_host() {
    let song = tone("cross", 1);
    let other = StandIn::http(ELSEWHERE, move |_| Reply::File("audio/wav", song.clone()));
    let to = other.url("/song.wav");
    let home = StandIn::http(HOME, move |_| Reply::To(to.clone()));

    play_through(&engine(), &signed(home.url("/song")));
    assert_signed(&home.seen());
    assert_asked_without_sign_in(&other.seen());
}

#[test]
fn a_redirect_from_https_to_http_is_not_followed() {
    let song = tone("down", 1);
    let plain = StandIn::http(HOME, move |_| Reply::File("audio/wav", song.clone()));
    let to = plain.url("/song.wav");
    let home = StandIn::https(HOME, move |_| Reply::To(to.clone()));

    let engine = engine();
    let mut events = engine.subscribe();
    engine.load(&signed(home.url("/song")), true).unwrap();
    let seen = collect_until(&mut events, |e| finished(e) || failed(e));
    assert_eq!(plain.seen(), [""; 0], "it was asked");
    assert!(failed(seen.last().unwrap()), "{seen:?}");
    assert_signed(&home.seen());
}

#[test]
fn a_redirect_to_https_on_the_same_host_keeps_the_sign_in() {
    let song = tone("up", 1);
    let secure = StandIn::https(HOME, move |asked| {
        assert_eq!(asked.path, "/song.wav");
        Reply::File("audio/wav", song.clone())
    });
    let to = secure.url("/song.wav");
    let home = StandIn::http(HOME, move |_| Reply::To(to.clone()));

    play_through(&engine(), &signed(home.url("/song")));
    assert_signed(&home.seen());
    assert_signed(&secure.seen());
}

/// Once open, a song is asked for again at every seek, and the server may
/// answer that otherwise than it did the first time.
#[test]
fn each_seek_is_judged_by_its_own_answer() {
    let song = tone("flip", 600);
    let whole = song.clone();
    let other = StandIn::http(ELSEWHERE, move |_| Reply::File("audio/wav", whole.clone()));
    let to = other.url("/song.wav");
    let home = StandIn::http(HOME, move |asked| {
        if asked.from.unwrap_or_default() > 2_000_000 {
            Reply::To(to.clone())
        } else {
            Reply::File("audio/wav", song.clone())
        }
    });

    let engine = engine();
    // Or all of it would have been read before the seek.
    engine
        .mpv
        .set_property("demuxer-max-bytes", 1_i64 << 18)
        .unwrap();
    let mut events = engine.subscribe();
    engine.load(&signed(home.url("/song.wav")), true).unwrap();
    collect_until(&mut events, playing);
    engine.seek(Duration::from_secs(500)).unwrap();
    // Played from there, and not only told to.
    collect_until(
        &mut events,
        |e| matches!(e, AudioEvent::Position(at) if at.as_secs() >= 501),
    );
    assert_signed(&home.seen());
    assert_asked_without_sign_in(&other.seen());
}

/// mpv picks up a song that broke off, and tries that a few times over
/// where the connection is lost again. Told that the server is not there,
/// 0.42 took the song for ended.
#[test]
fn a_song_that_breaks_off_goes_on_though_the_server_hangs_up_again() {
    let song = tone("breaks-off", 4);
    let asked = AtomicUsize::new(0);
    let home = StandIn::http(HOME, move |_| match asked.fetch_add(1, Ordering::SeqCst) {
        0 => {
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nAccept-Ranges: bytes\r\n\
                 Content-Length: {}\r\n\r\n",
                song.len()
            );
            Reply::Raw([head.as_bytes(), &song[..song.len() / 2]].concat())
        }
        // The relay asks twice each time.
        1..=4 => Reply::Raw(Vec::new()),
        _ => Reply::File("audio/wav", song.clone()),
    });
    let engine = engine();
    let mut events = engine.subscribe();
    engine.load(&signed(home.url("/song.wav")), true).unwrap();
    let seen = collect_until(&mut events, |e| finished(e) || failed(e));
    let last = |event: &AudioEvent| matches!(event, AudioEvent::Position(at) if at.as_secs() >= 3);
    assert!(seen.iter().any(last), "it ended halfway: {seen:?}");
}

/// A song as HLS: a playlist of playlists, a playlist, and parts of about
/// a second, by their names.
struct Hls {
    folder: PathBuf,
    parts: usize,
}

impl Hls {
    /// `None`, saying so, where there is no ffmpeg to make one.
    fn new(name: &str, seconds: u32) -> Option<Self> {
        let folder =
            std::env::temp_dir().join(format!("azmusic-hls-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let made = Command::new("ffmpeg")
            .current_dir(&folder)
            .args(["-v", "error", "-nostdin", "-f", "lavfi", "-i"])
            .arg(format!("sine=440:r=44100:d={seconds}"))
            .args(["-c:a", "aac", "-f", "hls", "-hls_time", "1"])
            .args(["-hls_list_size", "0", "-hls_playlist_type", "vod"])
            .args(["-hls_segment_filename", "part%d.ts", "list.m3u8"])
            .status();
        match made {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                eprintln!("skipped: ffmpeg is not installed");
                return None;
            }
            made => assert!(made.unwrap().success(), "ffmpeg made no HLS stream"),
        }
        let parts = std::fs::read_dir(&folder).unwrap().count() - 1;
        assert!(parts > 2);
        Some(Self { folder, parts })
    }

    /// The playlist, with every part's name put through `name`.
    fn list(&self, name: impl Fn(usize) -> String) -> Vec<u8> {
        let mut list = std::fs::read_to_string(self.folder.join("list.m3u8")).unwrap();
        for part in (0..self.parts).rev() {
            list = list.replace(&format!("part{part}.ts"), &name(part));
        }
        list.into_bytes()
    }

    /// The part a path ends in the name of.
    fn part(&self, path: &str) -> Reply {
        let name = path.split('?').next().unwrap().rsplit('/').next().unwrap();
        match std::fs::read(self.folder.join(name)) {
            Ok(part) if name.ends_with(".ts") => Reply::File("video/mp2t", part),
            _ => Reply::Missing,
        }
    }
}

impl Drop for Hls {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

const LIST: &str = "application/vnd.apple.mpegurl";

/// A playlist that names one playlist, as Jellyfin and Emby begin.
fn list_of(list: &str) -> Reply {
    let text =
        format!("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=128000,CODECS=\"mp4a.40.2\"\n{list}\n");
    Reply::File(LIST, text.into_bytes())
}

#[test]
fn a_part_of_a_playlist_gets_the_sign_in_only_at_home() {
    let Some(song) = Hls::new("parts", 5) else {
        return;
    };
    let song = Arc::new(song);
    let of_it = Arc::clone(&song);
    let other = StandIn::http(ELSEWHERE, move |asked| of_it.part(&asked.path));
    let (named, redirected) = (other.url("/named/part1.ts"), other.url("/led/part2.ts"));
    let of_it = Arc::clone(&song);
    let base = Arc::new(Mutex::new(String::new()));
    let own_base = Arc::clone(&base);
    // One part relative, one at another host by its name, one led there by
    // a redirect, the others from the root and in full.
    let home = StandIn::http(HOME, move |asked| match asked.path.as_str() {
        "/Audio/1/universal?q=1" => list_of("deep/list.m3u8?x=1"),
        "/Audio/1/deep/list.m3u8?x=1" => Reply::File(
            LIST,
            of_it.list(|part| match part {
                0 => "part0.ts?k=1".into(),
                1 => named.clone(),
                2 => "part2.ts".into(),
                3 => "/rooted/part3.ts".into(),
                part => format!("{}/whole/part{part}.ts", lock(&own_base)),
            }),
        ),
        "/Audio/1/deep/part2.ts" => Reply::To(redirected.clone()),
        path => of_it.part(path),
    });
    *lock(&base) = home.base.clone();

    let engine = engine();
    let mut events = engine.subscribe();
    engine
        .load(&signed(home.url("/Audio/1/universal?q=1")), true)
        .unwrap();
    let seen = collect_until(&mut events, |e| finished(e) || failed(e));
    assert!(finished(seen.last().unwrap()), "{seen:?}");
    assert_signed(&home.seen());
    assert_asked_without_sign_in(&other.seen());
    for (server, path) in [
        (&home, "/Audio/1/deep/part0.ts?k=1"),
        (&other, "/named/part1.ts"),
        (&home, "/Audio/1/deep/part2.ts"),
        (&other, "/led/part2.ts"),
        (&home, "/rooted/part3.ts"),
        (&home, "/whole/part4.ts"),
    ] {
        let line = format!("GET {path} ");
        assert!(
            server.seen().iter().any(|head| head.starts_with(&line)),
            "{path}: {:?}",
            server.seen()
        );
    }
}

/// mpv 0.42 opens the parts of a playlist with the options of that
/// moment, so a stream asked for otherwise may not be put behind one.
#[test]
fn nothing_asked_for_otherwise_is_queued_behind_a_playlist() {
    let Some(song) = Hls::new("behind", 4) else {
        return;
    };
    let next = tone("behind-next", 1);
    let home = StandIn::http(HOME, move |asked| match asked.path.as_str() {
        "/list.m3u8" => Reply::File(LIST, song.list(|part| format!("part{part}.ts"))),
        "/next.wav" => Reply::File("audio/wav", next.clone()),
        path => song.part(path),
    });
    let with = |path: &str, agent: &str| {
        let mut stream = StreamDescriptor::from_url(home.url(path));
        stream.headers.insert("User-Agent".into(), agent.into());
        stream
    };
    let engine = engine();
    let mut events = engine.subscribe();
    engine.load(&with("/list.m3u8", "one"), true).unwrap();
    collect_until(&mut events, playing);
    assert!(engine.queue_next(Some(&with("/next.wav", "two"))).is_err());
    engine
        .queue_next(Some(&with("/next.wav", "one")))
        .expect("one asked for alike");
    // Nor put in its place before mpv has closed all it had, which takes a
    // moment and is left out for one asked for alike.
    let ear = engine.mpv.create_client(Some("ear")).unwrap();
    let was_cleared = || {
        // All it has heard so far. The message is sent within the load.
        std::iter::from_fn(|| ear.wait_event(0.2))
            .any(|event| matches!(event, Ok(Event::ClientMessage(words)) if words == [CLEARING]))
    };
    engine.load(&with("/list.m3u8", "one"), true).unwrap();
    assert!(!was_cleared());
    collect_until(&mut events, playing);
    engine.load(&with("/next.wav", "two"), true).unwrap();
    assert!(was_cleared());
    collect_until(&mut events, finished);
    for head in home.seen() {
        let two = head.contains("user-agent: two");
        assert!(!two || head.starts_with("GET /next.wav "), "{head}");
    }
    engine.queue_next(None).unwrap();
}

/// With the same sign-in there is nothing to keep apart, and the playlist
/// goes over into the song behind it without a gap.
#[test]
fn goes_from_a_playlist_to_a_song_of_the_same_server() {
    let Some(song) = Hls::new("into", 3) else {
        return;
    };
    let next = tone("into-next", 1);
    let home = StandIn::http(HOME, move |asked| match asked.path.as_str() {
        "/list.m3u8" => Reply::File(LIST, song.list(|part| format!("part{part}.ts"))),
        "/next.wav" => Reply::File("audio/wav", next.clone()),
        path => song.part(path),
    });
    let engine = engine();
    let mut events = engine.subscribe();
    engine.load(&signed(home.url("/list.m3u8")), true).unwrap();
    collect_until(&mut events, playing);
    // Not one that mpv would ask for by itself.
    let direct = StreamDescriptor::from_url(home.url("/next.wav"));
    assert!(engine.queue_next(Some(&direct)).is_err());
    let next = signed(home.url("/next.wav"));
    engine.queue_next(Some(&next)).unwrap();
    let seen = collect_until(&mut events, finished);
    assert!(seen.contains(&AudioEvent::Advanced(next.url)), "{seen:?}");
    assert!(!seen.contains(&AudioEvent::State(EngineState::Idle)));
    assert_signed(&home.seen());
}

#[test]
fn goes_straight_on_between_streams_that_carry_a_sign_in_and_others() {
    let song = tone("on", 1);
    let home = StandIn::http(HOME, move |_| Reply::File("audio/wav", song.clone()));
    let song = tone("on-other", 1);
    let other = StandIn::http(ELSEWHERE, move |_| Reply::File("audio/wav", song.clone()));
    let direct = |path: &str| {
        let mut stream = StreamDescriptor::from_url(other.url(path));
        stream.headers.insert("User-Agent".into(), "plain".into());
        stream
    };
    let order = [
        signed(home.url("/1")),
        signed(home.url("/2")),
        direct("/3"),
        direct("/4"),
        signed(home.url("/5")),
    ];

    let engine = engine();
    let mut events = engine.subscribe();
    engine.load(&order[0], true).unwrap();
    for next in &order[1..] {
        collect_until(&mut events, playing);
        engine.queue_next(Some(next)).unwrap();
        // It says where a stream is from, and not where mpv got it.
        let seen = collect_until(&mut events, |e| matches!(e, AudioEvent::Advanced(_)));
        assert_eq!(seen.last(), Some(&AudioEvent::Advanced(next.url.clone())));
        assert!(!seen.contains(&AudioEvent::Finished), "{seen:?}");
    }
    let seen = collect_until(&mut events, finished);
    assert!(!seen.contains(&AudioEvent::State(EngineState::Idle)));
    assert_signed(&home.seen());
    assert_asked_without_sign_in(&other.seen());
    assert!(
        other
            .seen()
            .iter()
            .all(|head| head.contains("user-agent: plain"))
    );
}

/// The core takes the next stream back at every change to the queue, and
/// hands the same one over again when that has settled.
#[test]
fn a_stream_handed_over_again_is_the_one_mpv_reads_already() {
    let songs = [tone("again-first", 3), tone("again-next", 1)];
    let home = StandIn::http(HOME, move |asked| {
        Reply::File(
            "audio/wav",
            songs[usize::from(asked.path == "/next")].clone(),
        )
    });
    let engine = engine();
    let mut events = engine.subscribe();
    engine.load(&signed(home.url("/first")), true).unwrap();
    collect_until(&mut events, playing);
    let next = signed(home.url("/next"));
    let address = || {
        let address = engine.mpv.get_property::<String>("playlist/1/filename");
        address.expect("something is queued")
    };
    let asked = || {
        let seen = home.seen();
        seen.iter().filter(|h| h.starts_with("GET /next ")).count()
    };
    engine.queue_next(Some(&next)).unwrap();
    let first = address();
    home.wait_for("GET /next ");
    // As far as it reads ahead of time by itself.
    std::thread::sleep(Duration::from_millis(300));
    let before = asked();
    for _ in 0..3 {
        engine.queue_next(None).unwrap();
        engine.queue_next(Some(&next)).unwrap();
        assert_eq!(address(), first);
    }
    let seen = collect_until(&mut events, finished);
    assert!(seen.contains(&AudioEvent::Advanced(next.url)), "{seen:?}");
    assert_eq!(asked(), before, "it was fetched again");
}

/// What the core does when the user asks for the next song: it stops the
/// engine, and a moment later loads the stream mpv was reading ahead of
/// time already.
#[test]
fn the_next_song_asked_for_early_is_the_one_mpv_reads_already() {
    let songs = [tone("early-first", 30), tone("early-next", 1)];
    let home = StandIn::http(HOME, move |asked| {
        Reply::File(
            "audio/wav",
            songs[usize::from(asked.path != "/first")].clone(),
        )
    });
    let engine = engine();
    for (path, taken_back, stopped) in [
        ("/queued", false, true),
        ("/taken-back", true, true),
        ("/replaced", false, false),
    ] {
        let mut events = engine.subscribe();
        engine.load(&signed(home.url("/first")), true).unwrap();
        collect_until(&mut events, playing);
        let next = signed(home.url(path));
        engine.queue_next(Some(&next)).unwrap();
        home.wait_for(&format!("GET {path} "));
        // As far as it reads ahead of time by itself.
        std::thread::sleep(Duration::from_millis(300));
        if taken_back {
            engine.queue_next(None).unwrap();
        }
        if stopped {
            engine.stop().unwrap();
            // Longer than the engine's own thread waits between two looks.
            std::thread::sleep(Duration::from_millis(400));
        }
        engine.load(&next, true).unwrap();
        collect_until(&mut events, finished);
        let seen = home.seen();
        let asked = seen.iter().filter(|head| head.contains(path)).count();
        assert_eq!(asked, 1, "{path} was fetched again");
    }
}

#[test]
fn a_sign_in_goes_with_each_piece_and_no_further() {
    let Some(song) = Dash::new("relayed", 3.0) else {
        return;
    };
    let folder = song.folder.clone();
    let file = move |path: &str| {
        let name = path.split('?').next().unwrap().rsplit('/').next().unwrap();
        Reply::File("audio/mp4", std::fs::read(folder.join(name)).unwrap())
    };
    let of_it = file.clone();
    let other = StandIn::http(ELSEWHERE, move |asked| of_it(&asked.path));
    let base = other.base.clone();
    let home = StandIn::http(HOME, move |asked| {
        if asked.path.contains("00002.m4s") {
            Reply::To(format!("{base}{}", asked.path))
        } else {
            file(&asked.path)
        }
    });
    let mut stream = song.stream(&home.base);
    stream.headers = signed(String::new()).headers;
    play_through(&engine(), &stream);
    assert_signed(&home.seen());
    assert!(home.seen().len() > song.parts.len());
    assert_asked_without_sign_in(&other.seen());
}

/// The port of the relay the loaded stream goes by, once mpv is on it: a
/// word of the stream before may still have been on its way.
fn relay_of(engine: &MpvEngine) -> std::net::SocketAddr {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let address = engine.mpv.get_property::<String>("path");
        if let Some(rest) = address
            .ok()
            .as_deref()
            .and_then(|a| a.strip_prefix("http://"))
        {
            return rest.split('/').next().unwrap().parse().unwrap();
        }
        assert!(Instant::now() < deadline, "it goes by no relay");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Waits until nobody listens there any more.
fn wait_until_closed(at: std::net::SocketAddr) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while std::net::TcpStream::connect(at).is_ok() {
        assert!(Instant::now() < deadline, "it still listens");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn nothing_is_listened_on_once_nothing_plays() {
    let song = tone("idle", 1);
    let home = StandIn::http(HOME, move |_| Reply::File("audio/wav", song.clone()));
    let engine = engine();
    let mut events = engine.subscribe();
    let stream = signed(home.url("/song"));
    let mut load = || {
        engine.load(&stream, true).unwrap();
        collect_until(&mut events, playing);
        relay_of(&engine)
    };

    // It was stopped.
    let at = load();
    std::net::TcpStream::connect(at).expect("it listens while the song plays");
    // The engine's thread may look just when a stream was loaded.
    let_tickets_go(&engine.mpv, &engine.told);
    assert!(lock(&engine.told).loaded.is_some(), "it is still playing");
    engine.stop().unwrap();
    wait_until_closed(at);
    // The same with one behind it, which is kept a moment longer.
    let at = load();
    engine.queue_next(Some(&signed(home.url("/next")))).unwrap();
    engine.stop().unwrap();
    wait_until_closed(at);
    // It ended by itself, with one taken back that mpv read already.
    let at = load();
    engine.queue_next(Some(&signed(home.url("/next")))).unwrap();
    engine.queue_next(None).unwrap();
    wait_until_closed(at);
    // Something took its place that does not need it.
    let at = load();
    let file = Tone::lasting("relayed-idle-file", 1);
    engine.load(&file.stream(), false).unwrap();
    wait_until_closed(at);
    // The engine is gone.
    let at = load();
    drop(engine);
    wait_until_closed(at);
}

#[test]
fn a_server_that_says_nothing_holds_nothing_up() {
    let song = tone("after-silence", 1);
    let home = StandIn::http(HOME, move |asked| match asked.path.as_str() {
        "/silent" => Reply::Silence,
        _ => Reply::File("audio/wav", song.clone()),
    });
    let engine = engine();
    let mut events = engine.subscribe();
    let hung_up = |times: usize| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while home.seen().iter().filter(|head| *head == HUNG_UP).count() < times {
            assert!(Instant::now() < deadline, "it is still being asked");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    for (times, stopped) in [(1, true), (2, false)] {
        engine.load(&signed(home.url("/silent")), true).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while home.seen().iter().filter(|h| h.contains("/silent")).count() < times {
            assert!(Instant::now() < deadline, "it was not asked");
            std::thread::sleep(Duration::from_millis(5));
        }
        let start = Instant::now();
        if stopped {
            engine.stop().unwrap();
        } else {
            engine.load(&signed(home.url("/song")), true).unwrap();
        }
        assert!(start.elapsed() < LET_GO_LIMIT, "{:?}", start.elapsed());
        hung_up(times);
    }
    collect_until(&mut events, finished);
}

#[test]
fn a_stream_that_needs_care_is_refused_where_nothing_can_take_it() {
    let song = tone("refused", 1);
    let home = StandIn::http(HOME, move |_| Reply::File("audio/wav", song.clone()));
    let engine = MpvEngine::new(&MpvOptions {
        audio_output: Some("null".into()),
        runtime: None,
    })
    .unwrap();
    let mut events = engine.subscribe();
    let file = Tone::lasting("relayed-refused-file", 1);
    engine.load(&file.stream(), true).unwrap();

    let header = {
        let mut stream = signed(home.url("/header"));
        stream.own_server = None;
        stream
    };
    let address = own(StreamDescriptor::from_url(home.url("/address?t=hunter2")));
    for stream in [&header, &address] {
        for refused in [engine.load(stream, true), engine.queue_next(Some(stream))] {
            let Err(AudioError::Stream(words)) = refused else {
                panic!("it was taken: {refused:?}");
            };
            assert!(!words.contains("127.") && !words.contains("hunter2"));
        }
    }
    // What was loaded is left alone, and what needs no care still plays.
    collect_until(&mut events, finished);
    assert_eq!(home.seen(), [""; 0]);
    play_through(&engine, &StreamDescriptor::from_url(home.url("/plain")));
}

#[test]
fn nothing_secret_is_printed_of_what_is_kept() {
    let mut stream = signed("http://127.0.0.1:9/song?t=hunter2".into());
    stream.headers.insert("Cookie".into(), "hunter2".into());
    let ticket = relay().stand_in(&stream).unwrap();
    let (_, manner) = way_to(&stream, Some(&ticket)).unwrap();
    let queued = Queued {
        url: stream.url,
        id: 7,
        ticket: Some(ticket),
    };
    let printed = format!("{manner:?} {queued:?}");
    assert!(printed.contains("Cookie") && printed.contains('7'));
    for secret in ["hunter2", "127.0.0.1"] {
        assert!(!printed.contains(secret), "{printed}");
    }
}

#[test]
fn only_the_web_is_asked_with_a_sign_in() {
    let engine = engine();
    for address in [
        "ftp://127.0.0.1/song",
        "edl://x",
        "http://robin@127.0.0.1/song",
        "song",
    ] {
        assert!(
            engine.load(&signed(address.into()), true).is_err(),
            "{address}"
        );
    }
}

const CHILD: &str = "mpv::relayed::plays_with_a_system_proxy_set";

/// An address nobody has (RFC 5737), so that only a proxy can answer for
/// it.
const FAR: &str = "http://192.0.2.1";

/// The environment is the whole process's, so this is tried in one of its
/// own.
#[test]
fn a_server_close_by_is_never_asked_through_the_system_s_proxy() {
    let song = tone("proxy", 1);
    let proxy = StandIn::http(HOME, move |_| Reply::File("audio/wav", song.clone()));
    let run = Command::new(std::env::current_exe().unwrap())
        .args([CHILD, "--exact", "--ignored", "--nocapture"])
        .env("http_proxy", &proxy.base)
        .env("https_proxy", &proxy.base)
        .env_remove("no_proxy")
        .env_remove("NO_PROXY")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&run.stdout).into_owned();
    // mpv 0.37 writes the port, which is the one there would be anyway.
    let seen: Vec<String> = proxy
        .seen()
        .iter()
        .map(|head| head.replacen(&format!("{FAR}:80/"), &format!("{FAR}/"), 1))
        .collect();
    let far = format!("GET {FAR}/");
    assert!(seen.iter().all(|head| head.starts_with(&far)), "{seen:?}");
    assert!(run.status.success(), "{said}");
    assert!(said.contains("1 passed"), "{said}");

    // A server that is asked through the proxy still is, sign-in and all,
    // as its provider asks it. Where a redirect led has none of it.
    let of = |path: &str| -> Vec<String> {
        let line = format!("GET {FAR}{path} ");
        let these = seen.iter().filter(|head| head.starts_with(&line));
        these.cloned().collect()
    };
    assert_signed(&of("/signed"));
    assert_asked_without_sign_in(&of("/led"));
    // And so is a stream that needs no care, after one that did.
    assert_asked_without_sign_in(&of("/plain"));
}

#[test]
#[ignore = "run by the test above, in an environment that names a proxy"]
fn plays_with_a_system_proxy_set() {
    let songs = [tone("proxied", 1), tone("proxied-long", 600)];
    let home = StandIn::http(HOME, move |asked| match asked.path.as_str() {
        "/lead" => Reply::To(format!("{FAR}/led")),
        "/long" => Reply::File("audio/wav", songs[1].clone()),
        _ => Reply::File("audio/wav", songs[0].clone()),
    });
    let engine = engine();
    // Lyrion's and Jellyfin's shape, and Subsonic's.
    play_through(&engine, &signed(home.url("/header")));
    let in_the_address = StreamDescriptor::from_url(home.url("/rest/stream.view?t=hunter2"));
    play_through(&engine, &own(in_the_address));
    let seen = home.seen();
    assert!(seen.iter().any(|head| head.starts_with("GET /header ")));
    assert!(seen.iter().any(|head| head.contains("?t=hunter2 ")));

    play_through(&engine, &signed(home.url("/lead")));
    let mut far = signed(format!("{FAR}/signed"));
    far.own_server = Some(OwnServer { direct: false });
    play_through(&engine, &far);

    // With one queued behind it that mpv is to ask the proxy for, a song
    // is still fetched as it was begun.
    engine
        .mpv
        .set_property("demuxer-max-bytes", 1_i64 << 18)
        .unwrap();
    let mut events = engine.subscribe();
    engine.load(&signed(home.url("/long")), true).unwrap();
    collect_until(&mut events, playing);
    let plain = StreamDescriptor::from_url(format!("{FAR}/plain"));
    engine.queue_next(Some(&plain)).unwrap();
    engine.seek(Duration::from_secs(598)).unwrap();
    let seen = collect_until(&mut events, |e| finished(e) || failed(e));
    assert!(finished(seen.last().unwrap()), "{seen:?}");
    assert!(seen.contains(&AudioEvent::Advanced(plain.url)), "{seen:?}");
    let last = home.seen().pop().unwrap();
    assert!(last.starts_with("GET /long ") && !last.contains("range: bytes=0-"));
}
