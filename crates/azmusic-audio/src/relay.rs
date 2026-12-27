// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Fetches the streams mpv may not fetch by itself.
//!
//! mpv follows a redirect with the headers it was given, wherever it
//! leads, and sends all it asks for through the system's proxy, for which
//! it has no exception. A song from the user's own server has the sign-in
//! in a header or in its address. So of such a song mpv is given an
//! address of this relay, on 127.0.0.1, and nothing else: the relay asks
//! the server and passes on what it answers. `road.rs` has how far a
//! sign-in goes, and decision record 15 why it is done this way.
//!
//! What listens on 127.0.0.1 can be reached by every program on the
//! computer. So it listens only while a stream needs it, takes only
//! connections made by this very process (`ours.rs`), and knows only the
//! addresses it gave out itself. Those are of use to nobody else.
//!
//! Nothing here is logged, and no error names an address.

mod ours;
mod playlist;
mod road;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::fmt;
use std::io::{self, Read};
use std::net::{Ipv4Addr, SocketAddr};
use std::ops::Deref;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use azmusic_provider::{Later, ProviderError, StreamDescriptor, StreamPieces};
use reqwest::header::{
    ACCEPT_ENCODING, ACCEPT_RANGES, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE,
    ETAG, HeaderMap, HeaderName, HeaderValue, IF_RANGE, LAST_MODIFIED, LOCATION, RANGE,
};
use reqwest::{Certificate, Client, RequestBuilder, Response, StatusCode};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::time::{sleep, timeout};
use url::Url;

use self::road::{Place, Road, is_web_address};
use crate::AudioError;

/// How long a server gets to take a connection.
const CONNECT_WAIT: Duration = Duration::from_secs(10);

/// How long a server may say nothing while something is waited for: the
/// beginning of its answer, or the next of it. Time in which mpv has
/// enough and reads no further does not count.
const STALL: Duration = Duration::from_secs(60);

/// How long a connection to a server is kept for the next part of a
/// stream. Servers close theirs after a minute or more, and one must not
/// be closed just as it is used again.
const KEEP: Duration = Duration::from_secs(15);

/// How long mpv has to say what it wants, and in how many bytes.
const ASKING_WAIT: Duration = Duration::from_secs(5);
const MOST_ASKED: usize = 16 * 1024;

/// The most of a playlist that is read. Ten hours in parts of three
/// seconds are about one megabyte, and fifteen where each address has a
/// long signature in it.
const MOST_OF_LIST: usize = 16 * 1024 * 1024;

/// The most addresses one stream may have. A playlist that is added to as
/// it plays names new ones for as long as it does; this is days of it.
const MOST_PLACES: usize = 65_536;

/// The most bytes these may have together, and the most that may be gone
/// through to put addresses of the relay into one playlist. A name of one
/// letter in it means the whole of the address the playlist is at.
const MOST_OF_PLACES: usize = 32 * 1024 * 1024;
const MOST_TO_REWRITE: usize = 64 * 1024 * 1024;

/// What the playlist mpv is handed says it is.
const LIST_TYPE: &str = "application/vnd.apple.mpegurl";

/// What of a server's answer mpv is told, beside the status.
const PASSED_ON: [HeaderName; 7] = [
    CONTENT_TYPE,
    CONTENT_ENCODING,
    CONTENT_LENGTH,
    CONTENT_RANGE,
    ACCEPT_RANGES,
    ETAG,
    LAST_MODIFIED,
];

/// Headers that are about one connection or one request and not about the
/// stream. The HTTP library writes its own.
const NOT_THE_STREAM_S: [&str; 10] = [
    "accept-encoding",
    "connection",
    "content-length",
    "host",
    "if-range",
    "keep-alive",
    "proxy-connection",
    "range",
    "te",
    "transfer-encoding",
];

/// Stands in for the servers of streams that need care.
pub(crate) struct Relay {
    runtime: Handle,
    clients: Clients,
    open: Mutex<Open>,
}

/// What is there while somebody holds a ticket.
#[derive(Default)]
struct Open {
    door: Weak<Door>,
    tickets: Vec<Weak<Ticket>>,
}

/// The HTTP clients, each made when it is first needed: making one reads
/// the system's certificates.
#[derive(Clone)]
struct Clients {
    /// For a server that is asked past every proxy.
    direct: Later<Client>,
    /// For any other, by way of the proxy the system names, if any.
    by_system: Later<Client>,
}

/// The port that is listened on, for as long as this lives.
struct Door {
    at: SocketAddr,
    rooms: Rooms,
    /// Never sent on: the listening ends when it is dropped.
    _open: watch::Sender<()>,
}

/// The streams that are stood in for, by the secret part of their
/// addresses.
type Rooms = Arc<Mutex<HashMap<String, Arc<Room>>>>;

/// One stream that is stood in for.
struct Room {
    /// Sent home and nowhere else.
    headers: HeaderMap,
    /// Whether home, and the rest of its host, is asked past every proxy.
    direct: bool,
    clients: Clients,
    places: Mutex<Places>,
    /// Ends when the stream's ticket is dropped.
    over: watch::Receiver<()>,
}

/// Why there is nothing of a server's to pass on.
enum Nothing {
    /// mpv is told this, and gives up.
    Final(StatusCode),
    /// The connection to the server was lost. mpv's is closed as well:
    /// picking up a song that broke off, it asks again a few times over,
    /// which a status of any kind ends.
    Lost,
}

/// The addresses of a stream, which mpv knows by their number.
#[derive(Default)]
struct Places {
    all: Vec<Place>,
    numbers: HashMap<Place, usize>,
    /// The length of all of them.
    bytes: usize,
}

/// The right to a stream by way of the relay. Whatever is under way for it
/// ends when this is dropped, and the listening with the last of them.
pub(crate) struct Ticket {
    /// The stream it was given out for.
    of: StreamDescriptor,
    /// The same with the relay's addresses, and no headers.
    stand_in: StreamDescriptor,
    proxy: String,
    token: String,
    door: Arc<Door>,
    /// Never sent on: its end is what is waited for.
    _over: watch::Sender<()>,
}

impl From<io::Error> for Nothing {
    /// Of what [`next_of`] answers.
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::TimedOut => Self::Final(StatusCode::GATEWAY_TIMEOUT),
            _ => Self::Lost,
        }
    }
}

impl Nothing {
    /// Ends mpv's request, whose connection is closed next.
    async fn end(self, to: &mut OwnedWriteHalf) -> io::Result<()> {
        match self {
            Self::Final(status) => refuse(to, status).await,
            Self::Lost => Ok(()),
        }
    }
}

impl fmt::Debug for Ticket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ticket").finish_non_exhaustive()
    }
}

impl Ticket {
    /// What mpv is to play in place of the stream.
    pub(crate) fn stand_in(&self) -> &StreamDescriptor {
        &self.stand_in
    }

    /// The relay itself, as the proxy mpv is to ask. mpv would send even a
    /// request to 127.0.0.1 to the one the system names.
    pub(crate) fn proxy(&self) -> &str {
        &self.proxy
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        lock(&self.door.rooms).remove(&self.token);
    }
}

impl Relay {
    /// Nothing is listened on and no client made until a stream needs it.
    /// `runtime` must have both its drivers on, for the network and time.
    pub(crate) fn new(runtime: Handle) -> Self {
        Self::trusting(runtime, Vec::new())
    }

    /// A relay that takes these certificates for good beside the system's.
    /// For tests, whose servers have one of their own making; everything
    /// else goes through [`Self::new`].
    pub(crate) fn trusting(runtime: Handle, certificates: Vec<Certificate>) -> Self {
        Self {
            runtime,
            clients: Clients::trusting(certificates),
            open: Mutex::default(),
        }
    }

    /// A ticket for a stream: the one there is, if somebody still holds
    /// one for the very same stream. mpv may be reading that one ahead of
    /// time, and knows it by its address.
    pub(crate) fn stand_in(&self, stream: &StreamDescriptor) -> Result<Arc<Ticket>, AudioError> {
        let mut open = lock(&self.open);
        open.tickets.retain(|ticket| ticket.strong_count() > 0);
        let known = open.tickets.iter().filter_map(Weak::upgrade);
        if let Some(ticket) = known.into_iter().find(|ticket| ticket.of == *stream) {
            return Ok(ticket);
        }
        let headers = headers_of(stream)?;
        if !ours::can_tell() {
            return Err(refused(
                "it needs a sign-in, and the system does not say which program is asking for it",
            ));
        }
        let door = match open.door.upgrade() {
            Some(door) => door,
            None => {
                let door = Arc::new(self.listen()?);
                open.door = Arc::downgrade(&door);
                door
            }
        };
        let token = random_token()?;
        let proxy = format!("http://{}", door.at);
        let base = format!("{proxy}/{token}");
        let (over, watched) = watch::channel(());
        let room = Room {
            headers,
            direct: stream.own_server.is_some_and(|server| server.direct),
            clients: self.clients.clone(),
            places: Mutex::default(),
            over: watched,
        };
        let stand_in = room.stand_in(stream, &base)?;
        lock(&door.rooms).insert(token.clone(), Arc::new(room));
        let ticket = Arc::new(Ticket {
            of: stream.clone(),
            stand_in,
            proxy,
            token,
            door,
            _over: over,
        });
        open.tickets.push(Arc::downgrade(&ticket));
        Ok(ticket)
    }

    /// Starts to listen, on a port the system picks.
    fn listen(&self) -> Result<Door, AudioError> {
        let failed = |_| refused("azmusic could not listen on this computer for its own player");
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(failed)?;
        listener.set_nonblocking(true).map_err(failed)?;
        let at = listener.local_addr().map_err(failed)?;
        let listener = {
            let _inside = self.runtime.enter();
            TcpListener::from_std(listener).map_err(failed)?
        };
        let rooms = Rooms::default();
        let (open, closed) = watch::channel(());
        self.runtime
            .spawn(answer_all(listener, at, Arc::clone(&rooms), closed));
        Ok(Door {
            at,
            rooms,
            _open: open,
        })
    }
}

impl Clients {
    fn trusting(certificates: Vec<Certificate>) -> Self {
        let client = |proxies: bool| {
            let certificates = certificates.clone();
            Later::new(move || {
                let builder = Client::builder()
                    .user_agent(concat!("azmusic/", env!("CARGO_PKG_VERSION")))
                    // `Road` follows them.
                    .redirect(reqwest::redirect::Policy::none())
                    .referer(false)
                    // Nothing is unpacked on the way. Built as a whole,
                    // azmusic has a crate that asks for it to be.
                    .no_gzip()
                    .no_brotli()
                    .no_zstd()
                    .no_deflate()
                    .http1_only()
                    // mpv, which this stands in for, is as forgiving of
                    // what small media servers write.
                    .http1_ignore_invalid_headers_in_responses(true)
                    .http1_allow_obsolete_multiline_headers_in_responses(true)
                    .http1_allow_spaces_after_header_name_in_responses(true)
                    .pool_idle_timeout(KEEP)
                    .connect_timeout(CONNECT_WAIT)
                    .tls_certs_merge(certificates.clone());
                let builder = if proxies { builder } else { builder.no_proxy() };
                builder.build().map_err(|_| {
                    ProviderError::Other(
                        "the encryption library for the network did not start".into(),
                    )
                })
            })
        };
        Self {
            direct: client(false),
            by_system: client(true),
        }
    }
}

impl Room {
    /// The stream with an address of the relay for each of its own.
    fn stand_in(
        &self,
        stream: &StreamDescriptor,
        base: &str,
    ) -> Result<StreamDescriptor, AudioError> {
        let stand_in = |address: &str| {
            Url::parse(address)
                .ok()
                .filter(is_web_address)
                .and_then(|url| self.address_of(Place { url, home: true }, base))
                .ok_or_else(|| {
                    refused("it needs a sign-in, and is at an address that may not be sent one")
                })
        };
        let mut stood_in = stream.clone();
        stood_in.headers.clear();
        if let Some(StreamPieces { init, parts }) = &mut stood_in.pieces {
            *init = stand_in(init)?;
            for part in parts {
                part.url = stand_in(&part.url)?;
            }
        } else {
            stood_in.url = stand_in(&stream.url)?;
        }
        Ok(stood_in)
    }

    /// The relay's address for a place: its number, and the ending of the
    /// place's own name, by which FFmpeg tells what may be in a playlist.
    /// `None` when there are too many.
    fn address_of(&self, place: Place, base: &str) -> Option<String> {
        let ending = place
            .url
            .path_segments()
            .and_then(Iterator::last)
            .and_then(|name| name.rsplit_once('.'))
            .map(|(_, ending)| ending)
            .filter(|ending| {
                (1..=5).contains(&ending.len())
                    && ending.bytes().all(|byte| byte.is_ascii_alphanumeric())
            })
            .map(|ending| format!(".{ending}"))
            .unwrap_or_default();
        let long = place.url.as_str().len();
        let mut places = lock(&self.places);
        let number = match places.numbers.get(&place) {
            Some(number) => *number,
            None if places.all.len() >= MOST_PLACES || places.bytes + long > MOST_OF_PLACES => {
                return None;
            }
            None => {
                let number = places.all.len();
                places.bytes += long;
                places.all.push(place.clone());
                places.numbers.insert(place, number);
                number
            }
        };
        Some(format!("{base}/{number}{ending}"))
    }

    /// The place a part of the relay's address stands for.
    fn place(&self, name: &str) -> Option<Place> {
        let number: usize = name.split('.').next()?.parse().ok()?;
        lock(&self.places).all.get(number).cloned()
    }

    /// Whether an address is on the host the stream is from.
    fn is_same_host(&self, url: &Url) -> bool {
        let places = lock(&self.places);
        let first = places.all.first();
        first.is_some_and(|first| first.url.host() == url.host())
    }

    /// Asks for what is at a place, and wherever that leads. Every request
    /// begins there afresh: a server may answer the next one otherwise.
    async fn fetch(&self, place: &Place, wanted: &HeaderMap) -> Result<(Response, Road), Nothing> {
        let mut road = Road::from(place);
        loop {
            // Another port of the same host is not home, and gets none of the
            // headers. It is as close by, though, and the address it was
            // named by may hold a sign-in, which is not for a proxy to read.
            let client = if self.direct && (road.is_home() || self.is_same_host(road.at())) {
                self.clients.direct.made()
            } else {
                self.clients.by_system.made()
            };
            let mut request = client
                .map_err(|_| Nothing::Final(StatusCode::BAD_GATEWAY))?
                .get(road.at().clone())
                .headers(wanted.clone())
                // What is passed on is passed on as it is.
                .header(ACCEPT_ENCODING, "identity");
            if road.is_home() {
                request = request.headers(self.headers.clone());
            }
            let response = timeout(STALL, sent(request))
                .await
                .map_err(|_| Nothing::Final(StatusCode::GATEWAY_TIMEOUT))?
                .map_err(|error| {
                    if error.is_connect() || error.is_timeout() {
                        Nothing::Final(StatusCode::BAD_GATEWAY)
                    } else {
                        Nothing::Lost
                    }
                })?;
            if !matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
                return Ok((response, road));
            }
            response
                .headers()
                .get(LOCATION)
                .and_then(|to| to.to_str().ok())
                .and_then(|to| road.follow(to).ok())
                .ok_or(Nothing::Final(StatusCode::BAD_GATEWAY))?;
        }
    }

    /// Answers one request of mpv's with what the server has to say.
    async fn pass_on(
        &self,
        to: &mut OwnedWriteHalf,
        place: &Place,
        wanted: &HeaderMap,
        base: &str,
    ) -> io::Result<()> {
        let (mut response, mut road) = match self.fetch(place, wanted).await {
            Ok(fetched) => fetched,
            Err(nothing) => return nothing.end(to).await,
        };
        let mut body = Vec::new();
        if may_be_a_playlist(&response) {
            // The first of it tells.
            while body.len() < playlist::BEGINS.len() && playlist::BEGINS.starts_with(&body) {
                match next_of(&mut response).await {
                    Ok(Some(bytes)) => body.extend_from_slice(&bytes),
                    Ok(None) => break,
                    Err(error) => return Nothing::from(error).end(to).await,
                }
            }
            if body.starts_with(playlist::BEGINS) || is_typed_as_playlist(&response) {
                if response.status() == StatusCode::PARTIAL_CONTENT {
                    // It gets longer or shorter as it is rewritten, so a
                    // part of it is a part of nothing.
                    body.clear();
                    (response, road) = match self.fetch(place, &HeaderMap::new()).await {
                        Ok(fetched) if fetched.0.status() == StatusCode::OK => fetched,
                        Ok((response, _)) => return refuse(to, response.status()).await,
                        Err(nothing) => return nothing.end(to).await,
                    };
                }
                return self.pass_on_playlist(to, response, body, &road, base).await;
            }
        }
        pass_on_body(to, response, body).await
    }

    /// Passes on a playlist with an address of the relay for each in it.
    /// What it names on its own server is home if it is, and nothing else.
    async fn pass_on_playlist(
        &self,
        to: &mut OwnedWriteHalf,
        mut response: Response,
        mut body: Vec<u8>,
        road: &Road,
        base: &str,
    ) -> io::Result<()> {
        // Of one that is packed nothing can be read, nor replaced.
        if is_packed(&response) {
            return refuse(to, StatusCode::BAD_GATEWAY).await;
        }
        loop {
            if body.len() > MOST_OF_LIST {
                return refuse(to, StatusCode::BAD_GATEWAY).await;
            }
            match next_of(&mut response).await {
                Ok(Some(bytes)) => body.extend_from_slice(&bytes),
                Ok(None) => break,
                Err(error) => return Nothing::from(error).end(to).await,
            }
        }
        let list = String::from_utf8_lossy(&body);
        let list_type = match response.headers().get(CONTENT_TYPE) {
            Some(own) if !playlist::is_hls(&list) => own.to_str().unwrap_or(LIST_TYPE),
            _ => LIST_TYPE,
        };
        let each = road.at().as_str().len() + base.len();
        let mut left = MOST_TO_REWRITE;
        let list = playlist::rewritten(&list, |address| {
            left = left.saturating_sub(each + address.len());
            if left == 0 {
                return None;
            }
            self.address_of(road.lead_to(address)?, base)
        });
        if left == 0 {
            return refuse(to, StatusCode::BAD_GATEWAY).await;
        }
        let answer = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {list_type}\r\nContent-Length: {}\r\n\
             Connection: close\r\n\r\n{list}",
            list.len()
        );
        to.write_all(answer.as_bytes()).await
    }
}

/// Sends a request, and once more if the server took it and hung up with
/// nothing said. It closes a connection it kept whenever it likes, which
/// may be just as that is used again, and the HTTP library does not say
/// whether it was a kept one. One that takes no connection at all is not
/// asked again.
async fn sent(request: RequestBuilder) -> reqwest::Result<Response> {
    let again = request.try_clone();
    match (request.send().await, again) {
        (Err(error), Some(again)) if !error.is_connect() && !error.is_timeout() => {
            again.send().await
        }
        (answered, _) => answered,
    }
}

/// Whether what a server sends could be a playlist, going by all but the
/// first of it: a whole file, or one from its beginning.
fn may_be_a_playlist(response: &Response) -> bool {
    let from_the_beginning = || {
        response
            .headers()
            .get(CONTENT_RANGE)
            .and_then(|range| range.to_str().ok())
            .is_some_and(|range| range.trim_start().starts_with("bytes 0-"))
    };
    match response.status() {
        StatusCode::OK => true,
        StatusCode::PARTIAL_CONTENT => from_the_beginning() || is_typed_as_playlist(response),
        _ => false,
    }
}

fn is_typed_as_playlist(response: &Response) -> bool {
    response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|kind| kind.to_str().ok())
        .is_some_and(playlist::is_its_type)
}

/// Whether a server says that it packed what it sends, which it was asked
/// not to. Some put a word there that is no way to pack, as `utf-8` or
/// `none`, so only the known ways count.
fn is_packed(response: &Response) -> bool {
    let is_a_way = |word: &str| {
        let ways = [
            "gzip",
            "x-gzip",
            "deflate",
            "compress",
            "x-compress",
            "br",
            "zstd",
        ];
        ways.iter().any(|way| word.trim().eq_ignore_ascii_case(way))
    };
    let said = response.headers().get_all(CONTENT_ENCODING).iter();
    said.filter_map(|how| how.to_str().ok())
        .any(|how| how.split(',').any(is_a_way))
}

/// The next of a body, or `None` at its end. One that ends before its
/// time, or keeps silent for too long, is an error.
async fn next_of(response: &mut Response) -> io::Result<Option<impl Deref<Target = [u8]> + use<>>> {
    timeout(STALL, response.chunk())
        .await
        .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))?
        .map_err(|_| io::Error::from(io::ErrorKind::UnexpectedEof))
}

/// Passes on an answer as it comes, `begun` being what was already read of
/// it. The next of it is read once mpv has taken the last, so no more than
/// that is held here however far ahead the server is.
///
/// Without a length it goes out in chunks: a stream that breaks off then
/// lacks the last one, and one with a length lacks what was promised, so
/// neither looks like one that came to its end.
async fn pass_on_body(
    to: &mut OwnedWriteHalf,
    mut response: Response,
    begun: Vec<u8>,
) -> io::Result<()> {
    let status = response.status();
    let mut head = format!(
        "HTTP/1.1 {} {}\r\nConnection: close\r\n",
        status.as_u16(),
        status.canonical_reason().unwrap_or("Unknown")
    );
    for name in PASSED_ON {
        if let Some(value) = response.headers().get(&name).and_then(|v| v.to_str().ok()) {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
    }
    let in_chunks = !response.headers().contains_key(CONTENT_LENGTH)
        && !matches!(
            status,
            StatusCode::NO_CONTENT | StatusCode::NOT_MODIFIED | StatusCode::RESET_CONTENT
        );
    if in_chunks {
        head.push_str("Transfer-Encoding: chunked\r\n");
    }
    head.push_str("\r\n");
    to.write_all(head.as_bytes()).await?;
    write_part(to, &begun, in_chunks).await?;
    while let Some(bytes) = next_of(&mut response).await? {
        write_part(to, &bytes, in_chunks).await?;
    }
    if in_chunks {
        to.write_all(b"0\r\n\r\n").await?;
    }
    Ok(())
}

async fn write_part(to: &mut OwnedWriteHalf, bytes: &[u8], in_chunks: bool) -> io::Result<()> {
    // An empty chunk would be the last.
    if bytes.is_empty() {
        return Ok(());
    }
    if in_chunks {
        to.write_all(format!("{:x}\r\n", bytes.len()).as_bytes())
            .await?;
    }
    to.write_all(bytes).await?;
    if in_chunks {
        to.write_all(b"\r\n").await?;
    }
    Ok(())
}

/// Answers with a status and nothing more.
async fn refuse(to: &mut OwnedWriteHalf, status: StatusCode) -> io::Result<()> {
    let answer = format!(
        "HTTP/1.1 {} {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        status.as_u16(),
        status.canonical_reason().unwrap_or("Unknown")
    );
    to.write_all(answer.as_bytes()).await
}

/// Takes connections until the door is let go of.
async fn answer_all(
    listener: TcpListener,
    door: SocketAddr,
    rooms: Rooms,
    mut closed: watch::Receiver<()>,
) {
    loop {
        let accepted = tokio::select! {
            _ = closed.changed() => return,
            accepted = listener.accept() => accepted,
        };
        match accepted {
            // Anybody else's is closed unread. They are looked at one
            // after the other, so that a program that connects over and
            // over costs no more than that.
            Ok((connection, peer)) if ours::is_ours(peer, door) => {
                tokio::spawn(answer(connection, door, Arc::clone(&rooms)));
            }
            Ok(_) => {}
            // Such as no more files may be open: waiting is all there is
            // to do about it.
            Err(_) => sleep(Duration::from_millis(100)).await,
        }
    }
}

/// Answers one connection of mpv's, which is one request.
async fn answer(connection: TcpStream, door: SocketAddr, rooms: Rooms) {
    // Parts are written as they come, and none is to wait for the next.
    let _ = connection.set_nodelay(true);
    let (mut from, mut to) = connection.into_split();
    let Ok(Ok(head)) = timeout(ASKING_WAIT, read_head(&mut from)).await else {
        return;
    };
    let asked = match Asked::read(&head, door) {
        Ok(asked) => asked,
        Err(status) => {
            let _ = refuse(&mut to, status).await;
            return;
        }
    };
    let room = lock(&rooms).get(asked.token).cloned();
    let place = room.as_ref().and_then(|room| room.place(asked.name));
    let (Some(room), Some(place)) = (room, place) else {
        let _ = refuse(&mut to, StatusCode::NOT_FOUND).await;
        return;
    };
    let base = format!("http://{door}/{}", asked.token);
    let mut over = room.over.clone();
    // Whichever way it ends the connection is closed, and the one to the
    // server with it.
    tokio::select! {
        _ = room.pass_on(&mut to, &place, &asked.wanted, &base) => {}
        _ = over.changed() => {}
        () = hung_up(&mut from) => {}
    }
}

/// Reads up to the blank line that ends a request's head.
async fn read_head(from: &mut OwnedReadHalf) -> io::Result<String> {
    let mut head = Vec::new();
    let mut some = [0; 2048];
    while !head.windows(4).any(|end| end == b"\r\n\r\n") {
        let read = from.read(&mut some).await?;
        if read == 0 || head.len() + read > MOST_ASKED {
            return Err(io::ErrorKind::InvalidData.into());
        }
        head.extend_from_slice(&some[..read]);
    }
    String::from_utf8(head).map_err(|_| io::ErrorKind::InvalidData.into())
}

/// Waits until the other end has closed the connection.
async fn hung_up(from: &mut OwnedReadHalf) {
    let mut some = [0; 256];
    while from.read(&mut some).await.is_ok_and(|read| read > 0) {}
}

/// What mpv asks the relay for.
#[derive(Debug, PartialEq)]
struct Asked<'a> {
    token: &'a str,
    /// What follows it in the address.
    name: &'a str,
    /// Which part of the file, if not all of it.
    wanted: HeaderMap,
}

impl<'a> Asked<'a> {
    /// Reads a request's head: a GET of an address of this relay, written
    /// as to a server or as to a proxy, and sent to it by its own name.
    fn read(head: &'a str, door: SocketAddr) -> Result<Self, StatusCode> {
        let mut lines = head.split("\r\n");
        let mut request = lines.next().unwrap_or_default().split(' ');
        let (Some(method), Some(target)) = (request.next(), request.next()) else {
            return Err(StatusCode::BAD_REQUEST);
        };
        if method != "GET" {
            return Err(StatusCode::METHOD_NOT_ALLOWED);
        }
        let own = door.to_string();
        let mut wanted = HeaderMap::new();
        let mut hosts = Vec::new();
        for (name, value) in lines.filter_map(|line| line.split_once(':')) {
            let value = value.trim();
            for passed in [RANGE, IF_RANGE] {
                if name.eq_ignore_ascii_case(passed.as_str()) {
                    let value =
                        HeaderValue::from_str(value).map_err(|_| StatusCode::BAD_REQUEST)?;
                    wanted.insert(passed, value);
                }
            }
            if name.eq_ignore_ascii_case("host") {
                hosts.push(value);
            }
        }
        if hosts != [own.as_str()] {
            return Err(StatusCode::FORBIDDEN);
        }
        let path = match target.strip_prefix("http://") {
            Some(rest) => rest
                .strip_prefix(own.as_str())
                .filter(|path| path.starts_with('/'))
                .ok_or(StatusCode::FORBIDDEN)?,
            None => target,
        };
        let (token, name) = path
            .strip_prefix('/')
            .and_then(|path| path.split_once('/'))
            .ok_or(StatusCode::NOT_FOUND)?;
        Ok(Self {
            token,
            name,
            wanted,
        })
    }
}

/// The headers a stream's requests carry, marked as secret.
fn headers_of(stream: &StreamDescriptor) -> Result<HeaderMap, AudioError> {
    let mut headers = HeaderMap::new();
    for (name, value) in &stream.headers {
        if NOT_THE_STREAM_S.contains(&name.to_ascii_lowercase().as_str()) {
            continue;
        }
        let (Ok(name), Ok(mut value)) = (
            HeaderName::from_bytes(name.as_bytes()),
            HeaderValue::from_bytes(value.as_bytes()),
        ) else {
            return Err(refused("it needs a header that cannot be sent"));
        };
        value.set_sensitive(true);
        headers.insert(name, value);
    }
    Ok(headers)
}

/// 128 bits nobody can guess, in letters.
fn random_token() -> Result<String, AudioError> {
    let mut bytes = [0_u8; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut source| source.read_exact(&mut bytes))
        .map_err(|_| refused("the system gave no random numbers"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn refused(why: &str) -> AudioError {
    AudioError::Stream(why.to_owned())
}

/// The guarded values are plain data, so a poisoned lock is still usable.
fn lock<T>(guarded: &Mutex<T>) -> MutexGuard<'_, T> {
    guarded
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
