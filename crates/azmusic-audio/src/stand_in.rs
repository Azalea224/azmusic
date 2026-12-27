// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Servers for the tests of streams that carry a sign-in: stand-ins on
//! 127.0.0.1, the user's own server, and on 127.0.0.2, somebody else's.
//! What counts is what each of them saw, so that is what they remember.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use azmusic_provider::{OwnServer, StreamDescriptor};
use openssl::asn1::Asn1Time;
use openssl::hash::MessageDigest;
use openssl::pkey::{PKey, Private};
use openssl::rsa::Rsa;
use openssl::ssl::{SslAcceptor, SslMethod};
use openssl::x509::extension::{BasicConstraints, SubjectAlternativeName};
use openssl::x509::{X509, X509NameBuilder};
use tokio::runtime::Runtime;

use crate::relay::Relay;

/// What is remembered when whoever asked closed the connection first.
pub(crate) const HUNG_UP: &str = "hung up";

pub(crate) const HOME: &str = "127.0.0.1";
pub(crate) const ELSEWHERE: &str = "127.0.0.2";

/// What the relays of all tests run on, as in the binary on two threads.
pub(crate) static RUNTIME: LazyLock<Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
});

/// The certificate the stand-ins show over https, made for this run and
/// known to nobody else.
pub(crate) static IDENTITY: LazyLock<(PKey<Private>, X509)> = LazyLock::new(|| {
    let key = PKey::from_rsa(Rsa::generate(2048).unwrap()).unwrap();
    let mut name = X509NameBuilder::new().unwrap();
    name.append_entry_by_text("CN", "azmusic test").unwrap();
    let name = name.build();
    let mut made = X509::builder().unwrap();
    made.set_version(2).unwrap();
    made.set_subject_name(&name).unwrap();
    made.set_issuer_name(&name).unwrap();
    made.set_pubkey(&key).unwrap();
    made.set_not_before(&Asn1Time::days_from_now(0).unwrap())
        .unwrap();
    made.set_not_after(&Asn1Time::days_from_now(2).unwrap())
        .unwrap();
    made.append_extension(BasicConstraints::new().critical().ca().build().unwrap())
        .unwrap();
    let names = SubjectAlternativeName::new()
        .ip(HOME)
        .ip(ELSEWHERE)
        .build(&made.x509v3_context(None, None))
        .unwrap();
    made.append_extension(names).unwrap();
    made.sign(&key, MessageDigest::sha256()).unwrap();
    (key, made.build())
});

/// What a stand-in was asked.
pub(crate) struct Asked {
    /// The path and the query.
    pub(crate) path: String,
    /// Where the asked range begins, if one was asked for.
    pub(crate) from: Option<usize>,
}

/// What a stand-in answers.
pub(crate) enum Reply {
    /// A file of this type, or the part of it that was asked for.
    File(&'static str, Vec<u8>),
    /// A redirect.
    To(String),
    /// These bytes as they are, and then the connection is closed.
    Raw(Vec<u8>),
    /// These bytes over and over, for as long as somebody takes them,
    /// counted as they go.
    Endless(Arc<AtomicUsize>),
    /// Nothing, until whoever asked hangs up.
    Silence,
    Missing,
}

/// A server that answers as it is told and remembers what it was asked.
pub(crate) struct StandIn {
    pub(crate) base: String,
    seen: Arc<Mutex<Vec<String>>>,
}

impl StandIn {
    pub(crate) fn http(ip: &str, answer: impl Fn(&Asked) -> Reply + Send + Sync + 'static) -> Self {
        Self::start(ip, None, answer)
    }

    pub(crate) fn https(
        ip: &str,
        answer: impl Fn(&Asked) -> Reply + Send + Sync + 'static,
    ) -> Self {
        let mut acceptor = SslAcceptor::mozilla_intermediate(SslMethod::tls_server()).unwrap();
        acceptor.set_private_key(&IDENTITY.0).unwrap();
        acceptor.set_certificate(&IDENTITY.1).unwrap();
        Self::start(ip, Some(acceptor.build()), answer)
    }

    fn start(
        ip: &str,
        secure: Option<SslAcceptor>,
        answer: impl Fn(&Asked) -> Reply + Send + Sync + 'static,
    ) -> Self {
        let listener = TcpListener::bind((ip, 0)).unwrap();
        let at = listener.local_addr().unwrap();
        let scheme = if secure.is_some() { "https" } else { "http" };
        let seen = Arc::new(Mutex::new(Vec::new()));
        let shared = Arc::new((secure, answer, Arc::clone(&seen)));
        std::thread::spawn(move || {
            for connection in listener.incoming().map_while(Result::ok) {
                let shared = Arc::clone(&shared);
                std::thread::spawn(move || {
                    let (secure, answer, seen) = &*shared;
                    match secure {
                        None => serve_one(connection, answer, seen),
                        Some(secure) => {
                            if let Ok(connection) = secure.accept(connection) {
                                serve_one(connection, answer, seen);
                            }
                        }
                    }
                });
            }
        });
        Self {
            base: format!("{scheme}://{at}"),
            seen,
        }
    }

    /// An address on it.
    pub(crate) fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    /// The heads of all requests so far, the headers in small letters.
    pub(crate) fn seen(&self) -> Vec<String> {
        lock(&self.seen).clone()
    }

    /// Waits until a request like this one has come in.
    pub(crate) fn wait_for(&self, what: &str) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !self.seen().iter().any(|head| head.contains(what)) {
            assert!(Instant::now() < deadline, "no {what}: {:?}", self.seen());
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

fn serve_one(
    mut connection: impl Read + Write,
    answer: &impl Fn(&Asked) -> Reply,
    seen: &Mutex<Vec<String>>,
) {
    let head: Vec<String> = BufReader::with_capacity(1, &mut connection)
        .lines()
        .map_while(Result::ok)
        .take_while(|line| !line.is_empty())
        .collect();
    if head.is_empty() {
        return;
    }
    let head = head_of(&head);
    lock(seen).push(head.clone());
    let asked = Asked {
        path: head.split(' ').nth(1).unwrap_or_default().to_owned(),
        from: head
            .lines()
            .find_map(|line| line.strip_prefix("range: bytes="))
            .and_then(|range| range.split('-').next()?.parse().ok()),
    };
    let head = |status: &str, more: String| {
        format!("HTTP/1.1 {status}\r\n{more}Connection: close\r\n\r\n").into_bytes()
    };
    let bytes = match answer(&asked) {
        Reply::File(kind, body) => {
            let (status, range, body) = match asked.from {
                Some(from) if from >= body.len() => (
                    "416 Range Not Satisfiable",
                    format!("Content-Range: bytes */{}\r\n", body.len()),
                    &[][..],
                ),
                Some(from) => (
                    "206 Partial Content",
                    format!(
                        "Content-Range: bytes {from}-{}/{}\r\n",
                        body.len() - 1,
                        body.len()
                    ),
                    &body[from..],
                ),
                None => ("200 OK", String::new(), &body[..]),
            };
            let about = format!(
                "{range}Content-Type: {kind}\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\n",
                body.len()
            );
            [&head(status, about), body].concat()
        }
        Reply::To(address) => head(
            "302 Found",
            format!("Location: {address}\r\nContent-Length: 0\r\n"),
        ),
        Reply::Raw(bytes) => bytes,
        Reply::Endless(sent) => {
            let about = "Content-Type: audio/wav\r\n".into();
            let _ = connection.write_all(&head("200 OK", about));
            while connection.write_all(&[0; 1 << 16]).is_ok() {
                sent.fetch_add(1 << 16, Ordering::SeqCst);
            }
            lock(seen).push(HUNG_UP.into());
            return;
        }
        Reply::Silence => {
            let _ = connection.read(&mut [0]);
            lock(seen).push(HUNG_UP.into());
            return;
        }
        Reply::Missing => head("404 Not Found", "Content-Length: 0\r\n".into()),
    };
    // Whoever asked may have heard enough.
    let _ = connection.write_all(&bytes);
    let _ = connection.flush();
}

/// A relay that takes the stand-ins' certificate for good.
pub(crate) fn relay() -> Relay {
    let certificate = IDENTITY.1.to_der().unwrap();
    let certificate = reqwest::Certificate::from_der(&certificate).unwrap();
    Relay::trusting(RUNTIME.handle().clone(), vec![certificate])
}

/// A request's head for a test to look at: its first line as it came, the
/// headers lower-cased.
pub(crate) fn head_of(lines: &[String]) -> String {
    let (request, headers) = lines.split_first().expect("a request");
    format!("{request}\n{}", headers.join("\n").to_lowercase())
}

fn lock<T>(guarded: &Mutex<T>) -> MutexGuard<'_, T> {
    guarded
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

const SECRETS: [(&str, &str); 2] = [
    ("Authorization", "Basic hunter2"),
    ("X-Emby-Token", "hunter2"),
];

/// The stream at an address, with both kinds of header a server of the
/// user's own is signed in to with.
pub(crate) fn signed(url: String) -> StreamDescriptor {
    let mut stream = own(StreamDescriptor::from_url(url));
    for (name, value) in SECRETS {
        stream.headers.insert(name.into(), value.into());
    }
    stream
}

pub(crate) fn assert_signed(heads: &[String]) {
    assert!(!heads.is_empty(), "nobody asked");
    for head in heads {
        assert!(head.contains("authorization: basic hunter2"), "{head}");
        assert!(head.contains("x-emby-token: hunter2"), "{head}");
    }
}

pub(crate) fn assert_asked_without_sign_in(heads: &[String]) {
    assert!(!heads.is_empty(), "nobody asked");
    for head in heads {
        assert!(!head.contains("hunter2"), "{head}");
        assert!(!head.contains("referer"), "{head}");
    }
}

/// The stream, said to be from a server of the user's own.
pub(crate) fn own(mut stream: StreamDescriptor) -> StreamDescriptor {
    stream.own_server = Some(OwnServer { direct: true });
    stream
}
