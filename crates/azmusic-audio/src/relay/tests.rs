// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The relay as whoever connects to it sees it. `mpv/relayed.rs` has mpv
//! play by way of it.

use std::io::{Read as _, Write as _};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use azmusic_provider::StreamPiece;

use super::*;
use crate::stand_in::{
    ELSEWHERE, HOME, HUNG_UP, Reply, StandIn, assert_asked_without_sign_in, assert_signed, relay,
    signed,
};

/// What comes back for these bytes, whole.
fn sent(to: SocketAddr, bytes: &str) -> String {
    let mut connection = std::net::TcpStream::connect(to).unwrap();
    connection.write_all(bytes.as_bytes()).unwrap();
    let mut answer = Vec::new();
    connection.read_to_end(&mut answer).unwrap();
    String::from_utf8_lossy(&answer).into_owned()
}

/// What comes back when mpv asks for an address of the relay.
fn asked(ticket: &Ticket, address: &str, more: &str) -> String {
    let path = address.strip_prefix(ticket.proxy()).unwrap();
    let door = ticket.door.at;
    sent(
        door,
        &format!("GET {path} HTTP/1.1\r\nHost: {door}\r\n{more}\r\n"),
    )
}

fn answer_to(ticket: &Ticket, more: &str) -> String {
    asked(ticket, &ticket.stand_in().url, more)
}

/// A connection on which a ticket's stream was asked for.
fn asking(ticket: &Ticket) -> std::net::TcpStream {
    let door = ticket.door.at;
    let mut connection = std::net::TcpStream::connect(door).unwrap();
    let path = ticket.stand_in().url.strip_prefix(ticket.proxy()).unwrap();
    write!(connection, "GET {path} HTTP/1.1\r\nHost: {door}\r\n\r\n").unwrap();
    connection
}

/// A server that answers everything with these bytes.
fn raw(bytes: &'static str) -> StandIn {
    StandIn::http(HOME, move |_| Reply::Raw(bytes.as_bytes().to_vec()))
}

#[test]
fn a_part_of_a_file_is_passed_on_as_one() {
    let home = StandIn::http(HOME, |_| Reply::File("audio/wav", b"0123456789".to_vec()));
    let relay = relay();
    let ticket = relay.stand_in(&signed(home.url("/song.wav"))).unwrap();
    assert!(ticket.stand_in().url.ends_with("/0.wav"));
    assert!(ticket.stand_in().headers.is_empty());

    let whole = answer_to(&ticket, "");
    assert!(whole.starts_with("HTTP/1.1 200 OK\r\n"), "{whole}");
    assert!(whole.contains("\r\ncontent-length: 10\r\n"), "{whole}");
    assert!(whole.contains("\r\naccept-ranges: bytes\r\n"), "{whole}");
    assert!(whole.contains("\r\ncontent-type: audio/wav\r\n"), "{whole}");
    assert!(whole.ends_with("\r\n\r\n0123456789"), "{whole}");

    let part = answer_to(
        &ticket,
        "Range: bytes=7-\r\nIf-Range: \"a\"\r\nX-Other: b\r\nCookie: c\r\n",
    );
    assert!(
        part.starts_with("HTTP/1.1 206 Partial Content\r\n"),
        "{part}"
    );
    assert!(part.contains("\r\ncontent-range: bytes 7-9/10\r\n"));
    assert!(part.ends_with("\r\n\r\n789"), "{part}");
    let head = home.seen().pop().unwrap();
    assert!(head.contains("range: bytes=7-\n") && head.contains("if-range: \"a\""));
    assert!(head.contains("accept-encoding: identity"));
    assert!(!head.contains("x-other") && !head.contains("cookie"));

    let past = answer_to(&ticket, "Range: bytes=10-\r\n");
    assert!(past.starts_with("HTTP/1.1 416 "), "{past}");
    assert!(past.contains("\r\ncontent-range: bytes */10\r\n"), "{past}");
    assert_signed(&home.seen());
}

#[test]
fn what_tells_one_version_of_a_file_from_another_and_how_it_is_packed_is_passed_on() {
    let home = raw(
        "HTTP/1.1 200 OK\r\nETag: \"v1\"\r\nLast-Modified: Sun, 27 Dec 2026 10:00:00 GMT\r\n\
         Content-Encoding: gzip\r\nSet-Cookie: hunter2\r\nServer: x\r\nContent-Length: 1\r\n\r\na",
    );
    let relay = relay();
    let ticket = relay.stand_in(&signed(home.url("/"))).unwrap();
    let answer = answer_to(&ticket, "");
    assert!(answer.contains("\r\netag: \"v1\"\r\n"), "{answer}");
    assert!(answer.contains("\r\nlast-modified: Sun, 27 Dec 2026 10:00:00 GMT\r\n"));
    // It was asked not to, but a server may pack a file all the same.
    assert!(answer.contains("\r\ncontent-encoding: gzip\r\n"));
    // And nothing else is.
    assert!(!answer.contains("hunter2") && !answer.contains("erver"));
}

#[test]
fn a_stream_that_breaks_off_does_not_look_like_one_that_ended() {
    const CHUNKED: &str = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n";
    let relay = relay();
    let answer = |home: &StandIn| {
        let ticket = relay.stand_in(&signed(home.url("/"))).unwrap();
        answer_to(&ticket, "")
    };
    let whole = answer(&raw(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\n\r\n",
    ));
    assert!(whole.contains("\r\nTransfer-Encoding: chunked\r\n"));
    assert!(whole.ends_with("\r\n\r\n3\r\nabc\r\n0\r\n\r\n"), "{whole}");

    let broken = answer(&raw(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n",
    ));
    assert!(broken.ends_with("\r\n\r\n3\r\nabc\r\n"), "{broken}");

    let short = answer(&raw("HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nabc"));
    assert!(short.contains("\r\ncontent-length: 9\r\n"), "{short}");
    assert!(short.ends_with("\r\n\r\nabc"), "{short}");

    // Nothing of it at all, nor of an answer.
    assert_eq!(answer(&raw(CHUNKED)), "");
    assert_eq!(answer(&raw("")), "");
    // And a playlist, which is not passed on before all of it is there.
    let list = answer(&raw(
        "HTTP/1.1 200 OK\r\nContent-Length: 99\r\n\r\n#EXTM3U\n",
    ));
    assert_eq!(list, "");
    // One that ends with its connection has no other end.
    let old = answer(&raw("HTTP/1.0 200 OK\r\n\r\nabc"));
    assert!(old.ends_with("\r\n\r\n3\r\nabc\r\n0\r\n\r\n"), "{old}");
}

#[test]
fn a_refusal_of_the_server_is_passed_on_and_a_circle_is_given_up() {
    let relay = relay();
    let refused = raw("HTTP/1.1 401 No\r\nContent-Length: 0\r\n\r\n");
    let ticket = relay.stand_in(&signed(refused.url("/"))).unwrap();
    assert!(answer_to(&ticket, "").starts_with("HTTP/1.1 401 "));

    let circle = StandIn::http(HOME, |_| Reply::To("/again".into()));
    let ticket = relay.stand_in(&signed(circle.url("/"))).unwrap();
    assert!(answer_to(&ticket, "").starts_with("HTTP/1.1 502 "));
    assert_eq!(circle.seen().len(), 9);
}

#[test]
fn a_playlist_is_told_by_its_first_words_and_never_passed_on_in_part() {
    const LIST: &str = "#EXTM3U\n#EXT-X-TARGETDURATION:3\n#EXTINF:3,\n/a.ts\n";
    for kind in ["application/x-mpegurl", "text/plain"] {
        let home = StandIn::http(HOME, move |asked| match asked.path.as_str() {
            "/list" => Reply::File(kind, LIST.into()),
            _ => Reply::File("video/mp2t", b"part".to_vec()),
        });
        let relay = relay();
        let ticket = relay.stand_in(&signed(home.url("/list"))).unwrap();
        let base = ticket.stand_in().url.strip_suffix("/0").unwrap().to_owned();
        let answer = answer_to(&ticket, "Range: bytes=0-\r\n");
        assert!(answer.starts_with("HTTP/1.1 200 OK\r\n"), "{answer}");
        assert!(!home.seen()[1].contains("range:"), "a part was asked for");
        assert!(answer.contains(&format!("Content-Type: {LIST_TYPE}\r\n")));
        let own = format!("{base}/1.ts");
        assert!(
            answer.ends_with(&format!("#EXTINF:3,\n{own}\n")),
            "{answer}"
        );
        assert!(asked(&ticket, &own, "").ends_with("\r\n\r\npart"));
        // Of one that only its type tells, a part gets all of it as well.
        if playlist::is_its_type(kind) {
            assert_eq!(answer_to(&ticket, "Range: bytes=9-\r\n"), answer);
        }
        assert_signed(&home.seen());
    }
}

#[test]
fn a_playlist_that_never_ends_is_given_up() {
    let begun = format!("#EXTM3U\n{}", "#".repeat(MOST_OF_LIST));
    let home = StandIn::http(HOME, move |_| {
        Reply::File("audio/mpegurl", begun.clone().into_bytes())
    });
    let relay = relay();
    let ticket = relay.stand_in(&signed(home.url("/"))).unwrap();
    assert!(answer_to(&ticket, "").starts_with("HTTP/1.1 502 "));
}

/// The relay unpacks nothing, and cannot replace the addresses in what is
/// packed. Taken for text, a list of songs had mpv load for ever.
#[test]
fn a_packed_playlist_is_refused_and_a_plain_one_is_not() {
    let relay = relay();
    let answer = |how: &str, list: &str| {
        let bytes = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: audio/mpegurl\r\nContent-Encoding: {how}\r\n\
             Content-Length: {}\r\n\r\n{list}",
            list.len()
        );
        let home = StandIn::http(HOME, move |_| Reply::Raw(bytes.clone().into()));
        let ticket = relay.stand_in(&signed(home.url("/"))).unwrap();
        answer_to(&ticket, "")
    };
    for how in ["gzip", "X-GZip", "deflate", "br", "zstd", "identity, gzip"] {
        let packed = answer(how, "\x1f\x08\0packed");
        assert!(packed.starts_with("HTTP/1.1 502 "), "{how:?}: {packed}");
    }
    // Some say what it was asked for as, and some a word that is no way to
    // pack. A list of songs need not begin as one of HLS does.
    for how in ["Identity", "utf-8", "none", ""] {
        for list in ["#EXTM3U\n", "\r\n#EXTM3U\n", "#EXTINF:1,a\n"] {
            let plain = answer(how, list);
            assert!(plain.starts_with("HTTP/1.1 200 "), "{how:?}: {plain}");
            assert!(plain.contains("\r\n\r\n#EXT"), "{how:?}: {plain}");
        }
    }
}

/// Not every server says that a playlist is one, and mpv may know it for one
/// all the same. Taken for a song, it went to mpv with the addresses as they
/// were, which mpv cannot ask for.
#[test]
fn a_playlist_is_known_by_its_first_word_whatever_stands_before_it() {
    let relay = relay();
    let song = "#EXTINF:1,a\nsong.mp3\n";
    for before in ["", "\u{feff}", "\r\n", "\u{feff}\r\n"] {
        let list = format!("{before}#EXTM3U\n{song}");
        let home = StandIn::http(HOME, move |_| {
            Reply::File("text/plain", list.clone().into_bytes())
        });
        let ticket = relay.stand_in(&signed(home.url("/list"))).unwrap();
        let answer = answer_to(&ticket, "");
        assert!(answer.contains("\r\n\r\n#EXTM3U\n"), "{before:?}: {answer}");
        assert!(!answer.contains("song.mp3"), "{before:?}: {answer}");
    }
    // What is no playlist goes on as it is, however it begins.
    for other in [
        "\u{feff}",
        "\u{feff}#EXT",
        "\r\n\r\n",
        "\u{feff}a#EXTM3U\nb\n",
        "",
    ] {
        let home = StandIn::http(HOME, move |_| Reply::File("text/plain", other.into()));
        let ticket = relay.stand_in(&signed(home.url("/song"))).unwrap();
        let answer = answer_to(&ticket, "");
        assert!(answer.ends_with(&format!("\r\n\r\n{other}")), "{answer}");
    }
}

/// Each short name in a playlist means the whole of the address the
/// playlist is at, so a hundred kilobytes of them were a gigabyte.
#[test]
fn a_small_playlist_does_not_become_an_enormous_one() {
    let at = format!("/{}/list", "a".repeat(30_000));
    let different: String = (0..20_000).map(|n| format!("{n:x}\n")).collect();
    for names in [different, "a\n".repeat(20_000)] {
        let (list, to) = (format!("#EXTM3U\n{names}"), at.clone());
        let home = StandIn::http(HOME, move |asked| match asked.path.as_str() {
            "/" => Reply::To(to.clone()),
            _ => Reply::File("audio/mpegurl", list.clone().into()),
        });
        let relay = relay();
        let ticket = relay.stand_in(&signed(home.url("/"))).unwrap();
        let answer = answer_to(&ticket, "");
        let room = Arc::clone(&lock(&ticket.door.rooms)[&ticket.token]);
        let places = lock(&room.places);
        let kept: usize = places.all.iter().map(|at| at.url.as_str().len()).sum();
        assert!(kept <= MOST_OF_PLACES, "{} MB are kept", kept >> 20);
        assert!(
            answer.starts_with("HTTP/1.1 502 "),
            "{} bytes",
            answer.len()
        );
    }
}

/// Ten hours of it, at addresses as long as they get.
#[test]
fn a_long_playlist_is_passed_on_whole() {
    let query = "k".repeat(1_200);
    let names: String = (0..12_000).map(|n| format!("{n}.ts?{query}\n")).collect();
    let home = StandIn::http(HOME, move |_| {
        Reply::File("audio/mpegurl", format!("#EXTM3U\n{names}").into())
    });
    let relay = relay();
    let ticket = relay
        .stand_in(&signed(home.url(&format!("/list?{}", "q".repeat(1_000)))))
        .unwrap();
    let answer = answer_to(&ticket, "");
    assert!(answer.ends_with("/12000.ts\n"), "{} bytes", answer.len());
}

#[test]
fn a_playlist_from_elsewhere_gets_the_sign_in_sent_nowhere() {
    let song = |_: &_| Reply::File("video/mp2t", b"part".to_vec());
    let home = StandIn::http(HOME, song);
    let named = home.url("/named.ts");
    let other = StandIn::http(ELSEWHERE, move |_| {
        Reply::File("audio/mpegurl", format!("#EXTM3U\n{named}\n").into())
    });
    let to = other.url("/list");
    let first = StandIn::http(HOME, move |_| Reply::To(to.clone()));
    let relay = relay();
    let ticket = relay.stand_in(&signed(first.url("/"))).unwrap();
    let answer = answer_to(&ticket, "");
    let part = answer.lines().last().unwrap();
    assert!(asked(&ticket, part, "").ends_with("part"), "{answer}");
    assert_signed(&first.seen());
    assert_asked_without_sign_in(&other.seen());
    assert_asked_without_sign_in(&home.seen());
}

#[test]
fn only_what_mpv_asks_is_answered() {
    let home = StandIn::http(HOME, |_| Reply::File("audio/wav", b"song".to_vec()));
    let relay = relay();
    let ticket = relay.stand_in(&signed(home.url("/"))).unwrap();
    let door = ticket.door.at;
    let url = &ticket.stand_in().url;
    let path = url.strip_prefix(ticket.proxy()).unwrap();
    let token = &ticket.token;
    let host = format!("Host: {door}\r\n");
    // As to a server, and as to a proxy.
    for target in [path, url] {
        let answer = sent(door, &format!("GET {target} HTTP/1.1\r\n{host}\r\n"));
        assert!(answer.ends_with("song"), "{answer}");
    }
    let before = home.seen().len();
    let outside = home.url("/");
    for (status, request) in [
        (405, format!("POST {path} HTTP/1.1\r\n{host}")),
        (405, format!("CONNECT {door} HTTP/1.1\r\n{host}")),
        // By another name, as a web page that has one point here would.
        (
            403,
            format!("GET {path} HTTP/1.1\r\nHost: evil.example\r\n"),
        ),
        (403, format!("GET {path} HTTP/1.1\r\n")),
        (403, format!("GET {path} HTTP/1.1\r\n{host}{host}")),
        // It is no proxy for anything else.
        (403, format!("GET {outside} HTTP/1.1\r\n{host}")),
        (
            403,
            format!("GET http://{door}.evil.example/ HTTP/1.1\r\n{host}"),
        ),
        (404, format!("GET / HTTP/1.1\r\n{host}")),
        (404, format!("GET /{token} HTTP/1.1\r\n{host}")),
        (404, format!("GET /{token}/1 HTTP/1.1\r\n{host}")),
        (404, format!("GET /{token}/refused HTTP/1.1\r\n{host}")),
        (404, format!("GET /{}/0 HTTP/1.1\r\n{host}", "0".repeat(32))),
        (400, format!("GET\r\n{host}")),
    ] {
        let answer = sent(door, &format!("{request}\r\n"));
        assert!(
            answer.starts_with(&format!("HTTP/1.1 {status} ")),
            "{request}: {answer}"
        );
        assert!(!answer.contains("hunter2"));
    }
    assert_eq!(home.seen().len(), before, "the server was asked");
}

const STRANGER: &str = "relay::tests::a_stranger_asks";
const ADDRESS: &str = "AZMUSIC_TEST_RELAY";

/// Even one that has the whole address, as out of a log.
#[test]
fn another_program_gets_nothing() {
    let home = StandIn::http(HOME, |_| Reply::File("audio/wav", b"song".to_vec()));
    let relay = relay();
    let ticket = relay.stand_in(&signed(home.url("/"))).unwrap();
    let run = Command::new(std::env::current_exe().unwrap())
        .args([STRANGER, "--exact", "--ignored", "--nocapture"])
        .env(ADDRESS, &ticket.stand_in().url)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&run.stdout).into_owned();
    assert!(run.status.success() && said.contains("1 passed"), "{said}");
    assert_eq!(home.seen(), [""; 0]);
    // And this one still does.
    assert!(answer_to(&ticket, "").ends_with("song"));
}

#[test]
#[ignore = "run by the test above, as another program"]
fn a_stranger_asks() {
    let address = std::env::var(ADDRESS).unwrap();
    let (door, path) = address["http://".len()..].split_once('/').unwrap();
    let mut connection = std::net::TcpStream::connect(door).unwrap();
    // It may be closed before all of this is written.
    let _ =
        connection.write_all(format!("GET /{path} HTTP/1.1\r\nHost: {door}\r\n\r\n").as_bytes());
    let mut answer = Vec::new();
    let _ = connection.read_to_end(&mut answer);
    assert_eq!(answer, b"");
}

/// Whether anybody listens there, given a moment to stop.
fn is_open(at: SocketAddr) -> bool {
    (0..200).all(|_| {
        std::thread::sleep(Duration::from_millis(10));
        std::net::TcpStream::connect(at).is_ok()
    })
}

#[test]
fn the_same_stream_has_the_same_address_while_somebody_holds_it() {
    let relay = relay();
    let stream = signed("http://127.0.0.1:9/a".into());
    let first = relay.stand_in(&stream).unwrap();
    let again = relay.stand_in(&stream).unwrap();
    assert!(Arc::ptr_eq(&first, &again));
    let mut other = stream.clone();
    other.headers.insert("X-Emby-Token".into(), "other".into());
    let other = relay.stand_in(&other).unwrap();
    assert_ne!(first.token, other.token);
    assert_eq!(first.door.at, other.door.at, "one port for all");
    assert_eq!(first.token.len(), 32);
    assert!(!format!("{first:?}").contains(&first.token));

    // The last of them closes the door.
    let (at, token) = (first.door.at, first.token.clone());
    let others = other.stand_in().url.clone();
    drop((first, other));
    // The address of one that was let go of is nobody's from then on.
    assert!(asked(&again, &others, "").starts_with("HTTP/1.1 404 "));
    drop(again);
    assert!(!is_open(at));
    assert_ne!(relay.stand_in(&stream).unwrap().token, token);
}

/// mpv stops reading when it has enough ahead, for as long as a song is
/// paused.
#[test]
fn no_more_is_fetched_than_is_taken() {
    let sent = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&sent);
    let home = StandIn::http(HOME, move |_| Reply::Endless(Arc::clone(&counted)));
    let relay = relay();
    let ticket = relay.stand_in(&signed(home.url("/"))).unwrap();
    let mut connection = asking(&ticket);
    connection.read_exact(&mut [0; 1024]).unwrap();
    // Until the buffers on the way are full, which takes a busy machine
    // longer.
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let mut begun = 0;
    loop {
        std::thread::sleep(Duration::from_millis(300));
        let now = sent.load(Ordering::SeqCst);
        if now == begun && now > 0 {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "it goes on");
        begun = now;
    }
    // Read again, it goes on, and ends when nobody reads any more.
    let mut read = vec![0; 1 << 20];
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while sent.load(Ordering::SeqCst) == begun {
        assert!(std::time::Instant::now() < deadline);
        connection.read_exact(&mut read).unwrap();
    }
    drop(connection);
    home.wait_for(HUNG_UP);
}

/// As when a song is skipped that has yet to begin.
#[test]
fn a_server_is_let_go_of_when_mpv_hangs_up() {
    let home = StandIn::http(HOME, |_| Reply::Silence);
    let relay = relay();
    let ticket = relay.stand_in(&signed(home.url("/silent"))).unwrap();
    let connection = asking(&ticket);
    home.wait_for("GET /silent ");
    drop(connection);
    home.wait_for(HUNG_UP);
}

#[test]
fn letting_go_of_a_ticket_ends_what_is_under_way() {
    let home = StandIn::http(HOME, |_| Reply::Silence);
    let relay = relay();
    let ticket = relay.stand_in(&signed(home.url("/silent"))).unwrap();
    let mut connection = asking(&ticket);
    home.wait_for("GET /silent ");
    drop(ticket);
    home.wait_for(HUNG_UP);
    let mut answer = Vec::new();
    connection.read_to_end(&mut answer).unwrap();
    assert_eq!(answer, b"");
}

#[test]
fn certificates_are_checked() {
    let home = StandIn::https(HOME, |_| Reply::File("audio/wav", b"song".to_vec()));
    let stream = signed(home.url("/"));
    let trusting = relay();
    let ticket = trusting.stand_in(&stream).unwrap();
    assert!(answer_to(&ticket, "").ends_with("song"));
    let asked = home.seen().len();
    // The one azmusic has does not know the stand-ins'.
    let shipped = Relay::new(crate::stand_in::RUNTIME.handle().clone());
    let ticket = shipped.stand_in(&stream).unwrap();
    assert!(answer_to(&ticket, "").starts_with("HTTP/1.1 502 "));
    assert_eq!(home.seen().len(), asked);
}

#[test]
fn what_cannot_be_sent_safely_is_refused_in_words() {
    let relay = relay();
    let mut bad_header = signed("http://127.0.0.1/a".into());
    bad_header.headers.insert("X-Key".into(), "a\r\nb".into());
    let mut a_part_elsewhere = signed("https://a.example/a".into());
    a_part_elsewhere.pieces = Some(StreamPieces {
        init: "https://a.example/a".into(),
        parts: vec![StreamPiece {
            url: "file:///etc/passwd".into(),
            duration: Duration::from_secs(1),
        }],
    });
    for stream in [
        bad_header,
        a_part_elsewhere,
        signed("ftp://a.example/a".into()),
        signed("http://robin:hunter2@a.example/a".into()),
        signed(String::new()),
    ] {
        let Err(AudioError::Stream(words)) = relay.stand_in(&stream) else {
            panic!("{stream:?} was taken");
        };
        assert!(!words.contains("example") && !words.contains("hunter2"));
    }
}

/// A server closes a connection it keeps when it has had enough of it, and
/// that may be just as it is used again. mpv asks once more then, and so
/// must the relay.
#[test]
fn a_kept_connection_closed_without_a_word_is_not_the_end() {
    let listener = std::net::TcpListener::bind((HOME, 0)).unwrap();
    let home = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut connection in listener.incoming().map_while(Result::ok) {
            std::thread::spawn(move || {
                let mut head = [0; 1024];
                let read = connection.read(&mut head).unwrap_or(0);
                let answer: &[u8] = if head[..read].starts_with(b"GET /lead ") {
                    b"HTTP/1.1 302 Found\r\nLocation: /song\r\nContent-Length: 0\r\n\r\n"
                } else {
                    b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nsong"
                };
                let _ = connection.write_all(answer);
                // It takes the next request by it, and answers none.
                let _ = connection.read(&mut head);
            });
        }
    });
    let relay = relay();
    let ticket = relay.stand_in(&signed(format!("{home}/lead"))).unwrap();
    let answer = answer_to(&ticket, "");
    assert!(answer.ends_with("\r\n\r\nsong"), "{answer}");
}

#[test]
fn a_server_that_only_hangs_up_is_asked_twice_and_no_more() {
    let home = raw("");
    let relay = relay();
    let ticket = relay.stand_in(&signed(home.url("/"))).unwrap();
    assert_eq!(answer_to(&ticket, ""), "");
    assert_eq!(home.seen().len(), 2);
}

/// mpv would try again and again if its connection were closed, for a
/// server that is switched off.
#[test]
fn of_a_server_that_is_not_there_mpv_is_told_so() {
    let relay = relay();
    let nobody = signed(format!("http://{HOME}:1/"));
    let ticket = relay.stand_in(&nobody).unwrap();
    assert!(answer_to(&ticket, "").starts_with("HTTP/1.1 502 "));
}

const PROXIED: &str = "relay::tests::led_about_with_a_system_proxy_set";

/// The sign-in of some servers is in their addresses, and a redirect
/// repeats it.
#[test]
fn another_port_of_a_server_close_by_is_not_asked_through_the_proxy() {
    let proxy = StandIn::http(HOME, |_| Reply::File("audio/wav", b"song".to_vec()));
    let run = Command::new(std::env::current_exe().unwrap())
        .args([PROXIED, "--exact", "--ignored", "--nocapture"])
        .env("http_proxy", &proxy.base)
        .env_remove("no_proxy")
        .env_remove("NO_PROXY")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&run.stdout).into_owned();
    let seen = proxy.seen();
    // Another host still is, close by or not.
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert!(seen[0].starts_with(&format!("GET http://{ELSEWHERE}:1/song ")));
    assert_asked_without_sign_in(&seen);
    assert!(run.status.success() && said.contains("1 passed"), "{said}");
}

#[test]
#[ignore = "run by the test above, in an environment that names a proxy"]
fn led_about_with_a_system_proxy_set() {
    let there = StandIn::http(HOME, |_| Reply::File("audio/wav", b"song".to_vec()));
    let to = there.url("/rest/stream?t=hunter2");
    let home = StandIn::http(HOME, move |asked| match asked.path.as_str() {
        "/away" => Reply::To(format!("http://{ELSEWHERE}:1/song")),
        _ => Reply::To(to.clone()),
    });
    let relay = relay();
    for path in ["/rest/stream?t=hunter2", "/away"] {
        let ticket = relay.stand_in(&signed(home.url(path))).unwrap();
        assert!(answer_to(&ticket, "").ends_with("song"), "{path}");
    }
    // Without the headers still: another port may be another program's.
    let seen = there.seen();
    assert_eq!(seen.len(), 1);
    assert!(!seen[0].contains("authorization") && !seen[0].contains("x-emby-token"));
}
