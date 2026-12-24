// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! A stand-in for TIDAL Hi-Fi on `127.0.0.1`: as much of its interface as
//! azmusic uses, over a page that plays made-up tracks in silence. It was
//! written from the source of version 9.1.0, slowness and all: it says
//! yes at once and tries afterwards, writes down what the page shows
//! every half second, and goes on to a song of its own when a track ends.
//! It has never been compared with the program itself.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use tokio::time::Instant;

/// The song the page goes on to by itself, or that the user picks there.
pub(crate) const OTHER: &str = "90009";

/// The made-up tracks: id, title and length in seconds.
const TRACKS: [(&str, &str, f64); 4] = [
    ("101", "Low Tide", 40.4),
    ("102", "Salt Lines", 5.4),
    ("103", "Harbour Lights", 60.0),
    (OTHER, "Another Song", 200.0),
];

/// What the page has.
#[derive(Debug, Clone)]
struct On {
    id: String,
    length: f64,
    /// Where it was at `since`.
    at: f64,
    since: f64,
    playing: bool,
    /// When it was put on.
    began: f64,
}

impl On {
    fn place(&self, now: f64) -> f64 {
        if self.playing {
            self.at + (now - self.since)
        } else {
            self.at
        }
    }

    fn turn(&mut self, now: f64, playing: bool) {
        self.at = self.place(now);
        self.since = now;
        self.playing = playing;
    }
}

/// How a stand-in behaves, where that is not as it should.
#[derive(Debug, Clone)]
pub(crate) struct Nature {
    pub(crate) version: &'static str,
    /// Whether it plays by id: version 9, with playback control on.
    pub(crate) able: bool,
    /// How long it takes to find a track, and the button to press.
    pub(crate) delay: f64,
    /// Never finds the button: nobody is signed in, say.
    pub(crate) helpless: bool,
    /// Plays half a minute of everything.
    pub(crate) previews: bool,
    /// The page puts no link on the title.
    pub(crate) no_link: bool,
    /// How long nothing is written down once a track has begun, and
    /// before one ends.
    pub(crate) silent: (f64, f64),
    /// How long the page takes to load. It hears nothing until then, and
    /// the program says yes all the same.
    pub(crate) loading: f64,
    /// The volume the page gives every track as it begins.
    pub(crate) own_volume: f64,
}

impl Default for Nature {
    fn default() -> Self {
        Self {
            version: "9.1.0",
            able: true,
            delay: 1.0,
            helpless: false,
            previews: false,
            no_link: false,
            silent: (0.0, 0.0),
            loading: 0.0,
            own_volume: 1.0,
        }
    }
}

/// The page, and what became of it.
pub(crate) struct World {
    nature: Nature,
    began: Instant,
    second: Duration,
    on: Option<On>,
    /// A track that was asked for, and when its button is found.
    wanted: Option<(String, f64)>,
    volume: f64,
    /// What was written down last: the answer to `/current`.
    written: Value,
    /// Every request but `/current` and the volume, in order.
    asked: Vec<String>,
    /// Every request there was.
    pub(crate) requests: usize,
    /// What sounded, how loud and for how long.
    sounded: Vec<(String, f64, f64)>,
    counted: f64,
}

impl World {
    fn now(&self) -> f64 {
        self.began.elapsed().as_secs_f64() / self.second.as_secs_f64()
    }

    /// Adds what has sounded up to `now`.
    fn count(&mut self, now: f64) {
        if let Some(on) = self.on.as_ref().filter(|on| on.playing) {
            let long = now - self.counted.max(on.since);
            match self.sounded.last_mut() {
                Some((id, volume, so_far)) if *id == on.id && *volume == self.volume => {
                    *so_far += long;
                }
                _ => self.sounded.push((on.id.clone(), self.volume, long)),
            }
        }
        self.counted = now;
    }

    fn put_on(&mut self, id: &str, when: f64) {
        let (_, _, length) = *TRACKS
            .iter()
            .find(|(known, ..)| *known == id)
            .expect("a track it has");
        let length = if self.nature.previews && id != OTHER {
            length.min(29.8)
        } else {
            length
        };
        self.volume = self.nature.own_volume;
        self.on = Some(On {
            id: id.to_owned(),
            length,
            at: 0.0,
            since: when,
            playing: true,
            began: when,
        });
    }

    /// Lets everything happen that happens up to now.
    fn advance(&mut self) -> f64 {
        let now = self.now();
        loop {
            let ends = self
                .on
                .as_ref()
                .filter(|on| on.playing)
                .map(|on| on.since + on.length - on.at)
                .filter(|ends| *ends <= now);
            let found = self
                .wanted
                .as_ref()
                .map(|(_, when)| *when)
                .filter(|when| *when <= now);
            match (ends, found) {
                (Some(ends), found) if found.is_none_or(|found| ends <= found) => {
                    self.count(ends);
                    self.put_on(OTHER, ends);
                }
                (_, Some(found)) => {
                    self.count(found);
                    let (id, _) = self.wanted.take().expect("it is wanted");
                    match &mut self.on {
                        // The button of the track it has: on and off.
                        Some(on) if on.id == id => on.turn(found, !on.playing),
                        _ => self.put_on(&id, found),
                    }
                }
                _ => break,
            }
        }
        self.count(now);
        now
    }

    fn write_down(&mut self) {
        let now = self.advance();
        let Some(on) = &self.on else { return };
        let (after, before) = self.nature.silent;
        if on.playing && (now < on.began + after || on.place(now) > on.length - before) {
            return;
        }
        let title = TRACKS
            .iter()
            .find(|(id, ..)| *id == on.id)
            .map_or("", |(_, title, _)| title);
        let playing = if on.playing { "playing" } else { "paused" };
        self.written = json!({
            "title": title, "artists": "Marrow Field", "status": playing,
            // The link leads to the track on its album's page.
            "trackId": if self.nature.no_link {
                "https://tidal.invalid/album/201/track/101".to_owned()
            } else {
                format!("201{}", on.id)
            },
            "currentInSeconds": on.place(now).round(),
            "durationInSeconds": on.length.round(),
            "volume": self.volume,
            "player": { "status": playing, "shuffle": false, "repeat": "off" },
        });
    }

    fn answer(&mut self, method: &str, target: &str) -> (u16, String) {
        self.requests += 1;
        let now = self.advance();
        let ok = (200, "OK".to_owned());
        if (method, target) == ("GET", "/current") {
            return (200, self.written.to_string());
        }
        if target == "/swagger.json" {
            let mut described = json!({
                "openapi": "3.1.0",
                "info": { "title": "TIDAL Hi-Fi API", "version": self.nature.version },
                "paths": { "/player/play": {}, "/current": {} },
            });
            if !self.nature.version.starts_with('8') {
                described["paths"]["/player/play/{type}/{id}"] = json!({ "post": {} });
            }
            return (200, described.to_string());
        }
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let number = || {
            query
                .split_once('=')
                .and_then(|(_, number)| number.parse::<f64>().ok())
                .expect("a number")
        };
        if path == "/player/volume" {
            if self.on.is_some() && now >= self.nature.loading {
                self.volume = number().clamp(0.0, 1.0);
            }
            return ok;
        }
        self.asked.push(format!("{method} {target}"));
        if now < self.nature.loading {
            return ok;
        }
        match (method, path) {
            ("POST", "/player/play" | "/player/pause") => {
                let playing = path == "/player/play";
                if let Some(on) = self.on.as_mut().filter(|on| on.playing != playing) {
                    on.turn(now, playing);
                }
                ok
            }
            ("PUT", "/player/seek/absolute") => {
                let to = number();
                if let Some(on) = &mut self.on {
                    on.at = to.clamp(0.0, on.length.round());
                    on.since = now;
                }
                ok
            }
            ("POST", path) if self.nature.able => {
                match path
                    .strip_prefix("/player/play/")
                    .and_then(|rest| rest.split_once('/'))
                {
                    Some(("track", id)) => {
                        if !self.nature.helpless {
                            self.wanted = Some((id.to_owned(), now + self.nature.delay));
                        }
                        ok
                    }
                    Some(_) => (400, "Invalid media type".to_owned()),
                    None => (404, "Cannot POST".to_owned()),
                }
            }
            _ => (404, "Cannot do that".to_owned()),
        }
    }

    /// The requests that changed what plays, since last asked.
    pub(crate) fn take_asked(&mut self) -> Vec<String> {
        std::mem::take(&mut self.asked)
    }

    /// How long a track has sounded, at any volume.
    pub(crate) fn heard(&mut self, id: &str) -> f64 {
        self.advance();
        let of_it = self.sounded.iter().filter(|(sounded, ..)| sounded == id);
        of_it.map(|(_, _, long)| long).sum()
    }

    /// How long anything has sounded at a volume other than this.
    pub(crate) fn heard_beside(&mut self, volume: f64) -> f64 {
        self.advance();
        let beside = self
            .sounded
            .iter()
            .filter(|(_, at, _)| (at - volume).abs() > 0.001);
        beside.map(|(_, _, long)| long).sum()
    }

    /// What plays: its id, and where it is.
    pub(crate) fn playing(&mut self) -> Option<(String, f64)> {
        let now = self.advance();
        self.on
            .as_ref()
            .filter(|on| on.playing)
            .map(|on| (on.id.clone(), on.place(now)))
    }

    /// The user plays another song in the window itself, or presses next.
    pub(crate) fn user_plays_another(&mut self) {
        let now = self.advance();
        self.put_on(OTHER, now);
    }

    /// The user played a track there up to here, and paused it.
    pub(crate) fn user_left(&mut self, id: &str, at: f64) {
        let now = self.advance();
        self.put_on(id, now - at);
        self.on.as_mut().expect("it is on").turn(now, false);
        self.counted = now;
    }

    /// The user presses play or pause there.
    pub(crate) fn user_turns(&mut self, playing: bool) {
        let now = self.advance();
        self.on.as_mut().expect("something on").turn(now, playing);
    }

    /// The user winds the track there.
    pub(crate) fn user_winds(&mut self, to: f64) {
        let now = self.advance();
        let on = self.on.as_mut().expect("something on");
        on.at = to;
        on.since = now;
    }
}

/// The stand-in, running until it is dropped or closed.
pub(crate) struct Stand {
    port: u16,
    pub(crate) second: Duration,
    world: Arc<Mutex<World>>,
    tasks: Vec<JoinHandle<()>>,
}

impl Stand {
    /// Starts one whose music's seconds take `second`.
    pub(crate) async fn start(second: Duration, nature: Nature) -> Self {
        Self::start_on(0, second, nature).await
    }

    /// The same on this port.
    pub(crate) async fn start_on(port: u16, second: Duration, nature: Nature) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", port))
            .await
            .expect("the port is free");
        let port = listener.local_addr().expect("an address").port();
        let nothing = json!({
            "title": "", "artists": "", "status": "paused", "trackId": "",
            "currentInSeconds": 0, "durationInSeconds": 0, "volume": 1,
        });
        let world = Arc::new(Mutex::new(World {
            volume: nature.own_volume,
            nature,
            began: Instant::now(),
            second,
            on: None,
            wanted: None,
            written: nothing,
            asked: Vec::new(),
            requests: 0,
            sounded: Vec::new(),
            counted: 0.0,
        }));
        let serving = tokio::spawn({
            let world = world.clone();
            async move {
                while let Ok((stream, _)) = listener.accept().await {
                    tokio::spawn(serve(stream, world.clone()));
                }
            }
        });
        let writing = tokio::spawn({
            let world = world.clone();
            async move {
                let mut every = tokio::time::interval(second.mul_f64(0.5));
                loop {
                    every.tick().await;
                    world.lock().expect("lock").write_down();
                }
            }
        });
        Self {
            port,
            second,
            world,
            tasks: vec![serving, writing],
        }
    }

    pub(crate) fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().expect("lock")
    }

    pub(crate) fn address(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// The user closes the window.
    pub(crate) fn close(&self) {
        self.tasks.iter().for_each(JoinHandle::abort);
        self.world().on = None;
    }

    /// Waits for some seconds of the music.
    pub(crate) async fn wait(&self, seconds: f64) {
        tokio::time::sleep(self.second.mul_f64(seconds)).await;
    }
}

impl Drop for Stand {
    fn drop(&mut self) {
        self.tasks.iter().for_each(JoinHandle::abort);
    }
}

async fn serve(mut stream: TcpStream, world: Arc<Mutex<World>>) {
    let mut request = Vec::new();
    let mut buffer = [0u8; 2048];
    while !request.windows(4).any(|window| window == b"\r\n\r\n") {
        match stream.read(&mut buffer).await {
            Ok(0) | Err(_) => return,
            Ok(read) => request.extend_from_slice(&buffer[..read]),
        }
    }
    let head = String::from_utf8_lossy(&request).into_owned();
    assert!(
        !head.to_ascii_lowercase().contains("authorization"),
        "nothing about the account is told to TIDAL Hi-Fi"
    );
    let mut line = head.lines().next().unwrap_or_default().split(' ');
    let method = line.next().unwrap_or_default();
    let target = line.next().unwrap_or("/");
    let (status, body) = world.lock().expect("lock").answer(method, target);
    let answer = format!(
        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(answer.as_bytes()).await;
    let _ = stream.shutdown().await;
}
