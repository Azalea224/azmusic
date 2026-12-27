// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Looking for media servers: the search half of SSDP, and nothing else
//! of it.
//!
//! Written from the UPnP/1.1 Device Architecture, sections 1.3.2 (the
//! request) and 1.3.3 (the answer).
//!
//! A search is one socket, opened for it and closed when it is over:
//! [`SENDS`] datagrams go out, answers are read for a few seconds, and
//! [`search`] returns. Nothing listens between searches: no socket stays
//! open, nobody's announcements are heard, and there is no thread.
//!
//! Anything on the network can answer, so an answer is believed very
//! little. It only ever yields an address to ask for a description, and
//! that address is taken only if it is `http` or `https` at a number on
//! the user's own network ([`Home`]) **and that number is the one the
//! datagram came from**: a device may name itself and nobody else. An
//! answer to a search of one computer must also come from that computer.
//! A look ends early once it has [`MOST_ANSWERS`] answers, of which no
//! sender gives more than [`MOST_OF_ONE`], so that one device cannot
//! crowd out the others. What is not taken does not count towards that,
//! and no more than [`MOST_DATAGRAMS`] datagrams are read whatever is in
//! them. One longer than [`MOST_DATAGRAM`] bytes is dropped.

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use tokio::net::UdpSocket;
use tokio::time::{Instant, timeout_at};
use url::Url;

use crate::address::{Home, MOST_ADDRESS, plain};

/// The address searches of the whole network go to.
pub(crate) const EVERYONE: SocketAddr =
    SocketAddr::new(IpAddr::V4(Ipv4Addr::new(239, 255, 255, 250)), 1900);

/// The port a search of one computer goes to.
pub(crate) const PORT: u16 = 1900;

/// What a media server is searched for by. A server of a later version
/// answers to the first.
pub(crate) const MEDIA_SERVER: &str = "urn:schemas-upnp-org:device:MediaServer:1";

/// How many times a search is sent. Datagrams get lost; the architecture
/// says to send more than once.
pub(crate) const SENDS: usize = 2;

/// How long after the first the second goes out.
const BETWEEN: Duration = Duration::from_millis(250);

/// How long devices are told they may take to answer a search of the
/// network, in seconds.
const MX: u64 = 2;

/// How long answers to a search of the network are read: the time
/// devices were given, and one second for the way.
pub(crate) const WINDOW: Duration = Duration::from_secs(MX + 1);

/// How many answers are enough: the search is over when it has them.
pub(crate) const MOST_ANSWERS: usize = 64;

/// How many descriptions one sender may name.
const MOST_OF_ONE: usize = 2;

/// The most datagrams read in one search, whatever is in them.
const MOST_DATAGRAMS: usize = 512;

/// The longest datagram that is read. An answer is some three hundred
/// bytes.
pub(crate) const MOST_DATAGRAM: usize = 2048;

/// How far a search of the network travels: the routers it may cross,
/// counting this computer. The architecture's own figure.
const HOPS: u32 = 2;

/// One search.
#[derive(Debug, Clone)]
pub(crate) struct Search {
    /// Where it is sent: [`EVERYONE`].
    pub(crate) to: SocketAddr,
    /// One computer's search port, which is sent the search as well, and
    /// then only that computer's answers count. The architecture has such
    /// a search of one device; a device written for the older one hears
    /// only what is sent to everyone (MiniDLNA 1.3 does), so both go out.
    pub(crate) one: Option<SocketAddr>,
    /// The address of this computer's that the search leaves from, which
    /// is how the system picks the network it goes out on. `None` leaves
    /// that to the system, and is what azmusic itself always passes: only
    /// a try by hand names one.
    pub(crate) from: Option<IpAddr>,
    /// What is searched for: [`MEDIA_SERVER`], or `uuid:` and a device's
    /// own id.
    pub(crate) target: String,
    /// How long answers are read.
    pub(crate) window: Duration,
}

/// What an answer comes to: where a device says its description is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Answer {
    /// The description's address, which is at the number the answer came
    /// from.
    pub(crate) location: Url,
    pub(crate) home: Home,
    /// The device's own id (`uuid:…`), as far as the answer says.
    pub(crate) udn: Option<String>,
}

/// Sends a search and gathers the answers that may be believed, each
/// description once. The socket is gone when this returns, and it returns
/// after `window` at the latest.
pub(crate) async fn search(search: &Search) -> io::Result<Vec<Answer>> {
    let target = plain(search.to.ip());
    let one = search.one.map(|one| plain(one.ip()));
    // Bound to this computer alone when that is all that is searched.
    let from: SocketAddr = match (search.from, target) {
        (Some(from), _) => (from, 0).into(),
        (None, IpAddr::V4(ip)) if ip.is_loopback() => (Ipv4Addr::LOCALHOST, 0).into(),
        (None, IpAddr::V4(_)) => (Ipv4Addr::UNSPECIFIED, 0).into(),
        (None, IpAddr::V6(ip)) if ip.is_loopback() => (Ipv6Addr::LOCALHOST, 0).into(),
        (None, IpAddr::V6(_)) => (Ipv6Addr::UNSPECIFIED, 0).into(),
    };
    let socket = UdpSocket::bind(from).await?;
    if target.is_multicast() && target.is_ipv4() {
        socket.set_multicast_ttl_v4(HOPS)?;
    }
    let message = request(search.to, &search.target);
    let to_one = search.one.map(|one| (one, request(one, &search.target)));
    let begun = Instant::now();
    let end = begun + search.window;
    let mut answers: Vec<Answer> = Vec::new();
    let mut read = 0;
    // One byte more than is taken, to tell a datagram that is too long.
    let mut datagram = vec![0_u8; MOST_DATAGRAM + 1];
    for sent in 0..SENDS {
        let sent_everyone = socket.send_to(message.as_bytes(), search.to).await;
        match &to_one {
            // One of the two ways is enough: a computer on another
            // network may be reached where the group is not, and the
            // other way round.
            Some((one, message)) => {
                let sent_one = socket.send_to(message.as_bytes(), one).await;
                sent_everyone.or(sent_one)?;
            }
            None => {
                sent_everyone?;
            }
        }
        let until = if sent + 1 < SENDS {
            end.min(begun + BETWEEN * (sent as u32 + 1))
        } else {
            end
        };
        while read < MOST_DATAGRAMS && answers.len() < MOST_ANSWERS {
            let Ok(got) = timeout_at(until, socket.recv_from(&mut datagram)).await else {
                break;
            };
            read += 1;
            // What an unreachable port answers with, on some systems.
            let Ok((length, from)) = got else { continue };
            let from = plain(from.ip());
            if length > MOST_DATAGRAM || one.is_some_and(|one| one != from) {
                continue;
            }
            let Some(answer) = answer(&datagram[..length], from, &search.target) else {
                continue;
            };
            let of_one = answers.iter().filter(|known| known.home == answer.home);
            if of_one.count() < MOST_OF_ONE
                && !answers
                    .iter()
                    .any(|known| known.location == answer.location)
            {
                answers.push(answer);
            }
        }
    }
    Ok(answers)
}

/// The search as it goes over the line.
fn request(to: SocketAddr, target: &str) -> String {
    // A search of one computer needs no MX by the architecture; it is
    // sent all the same, for a device that reads every search as one
    // sent to everyone.
    let mx = if to.ip().is_multicast() { MX } else { 1 };
    format!(
        "M-SEARCH * HTTP/1.1\r\n\
         HOST: {to}\r\n\
         MAN: \"ssdp:discover\"\r\n\
         MX: {mx}\r\n\
         ST: {target}\r\n\
         USER-AGENT: {}\r\n\
         \r\n",
        user_agent()
    )
}

/// Who is asking, in the form the architecture gives. Which system this
/// is, and its version, are nobody's business on the network.
pub(crate) fn user_agent() -> String {
    format!("Linux/0 UPnP/1.1 azmusic/{}", env!("CARGO_PKG_VERSION"))
}

/// Reads one answer that came from `from` to a search for `target`.
fn answer(datagram: &[u8], from: IpAddr, target: &str) -> Option<Answer> {
    let text = std::str::from_utf8(datagram).ok()?;
    let mut lines = text.split('\n').map(|line| line.trim_end_matches('\r'));
    let mut status = lines.next()?.split_ascii_whitespace();
    if !status.next()?.starts_with("HTTP/1.") || status.next()? != "200" {
        return None;
    }
    let (mut location, mut st, mut usn) = (None, None, None);
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if value.chars().any(char::is_control) {
            return None;
        }
        let place = match name.trim().to_ascii_uppercase().as_str() {
            "LOCATION" => &mut location,
            "ST" => &mut st,
            "USN" => &mut usn,
            _ => continue,
        };
        // Said twice, it is not known which is meant.
        if place.replace(value).is_some() {
            return None;
        }
    }
    let (st, usn) = (st.unwrap_or_default(), usn.unwrap_or_default());
    // The device's own id comes first in the USN.
    let udn = usn
        .split("::")
        .next()
        .filter(|udn| is_udn(udn))
        .map(str::to_owned);
    let wanted = if target.starts_with("uuid:") {
        udn.as_deref()
            .is_some_and(|udn| udn.eq_ignore_ascii_case(target))
    } else {
        // "…:MediaServer:1" is answered as it was asked, whatever the
        // server's own version.
        st.eq_ignore_ascii_case(target)
    };
    if !wanted {
        return None;
    }
    let location = location.filter(|location| location.len() <= MOST_ADDRESS)?;
    let location = Url::parse(location).ok()?;
    let home = Home::at(from).filter(|home| home.holds(&location))?;
    Some(Answer {
        location,
        home,
        udn,
    })
}

/// Whether text could be a device's own id: `uuid:` and something plain.
/// It goes into a search as it is, so nothing that could end a line or
/// begin another may be in it.
pub(crate) fn is_udn(text: &str) -> bool {
    text.strip_prefix("uuid:").is_some_and(|rest| {
        (1..=128).contains(&rest.len())
            && rest
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const UDN: &str = "uuid:4d696e69-444c-164e-9d41-000000000001";

    fn from() -> IpAddr {
        "192.168.1.20".parse().expect("a number")
    }

    fn reply(location: &str) -> String {
        format!(
            "HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age=1800\r\nDATE: Sat, 26 Dec 2026 10:00:00 GMT\r\n\
             ST: {MEDIA_SERVER}\r\nUSN: {UDN}::{MEDIA_SERVER}\r\nEXT:\r\n\
             SERVER: Linux/6 UPnP/1.0 Made-up/1.0\r\nLOCATION: {location}\r\nContent-Length: 0\r\n\r\n"
        )
    }

    fn read(text: &str) -> Option<Answer> {
        answer(text.as_bytes(), from(), MEDIA_SERVER)
    }

    #[test]
    fn the_search_is_what_the_architecture_gives() {
        let message = request(EVERYONE, MEDIA_SERVER);
        assert_eq!(
            message,
            format!(
                "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\n\
                 MX: 2\r\nST: urn:schemas-upnp-org:device:MediaServer:1\r\n\
                 USER-AGENT: Linux/0 UPnP/1.1 azmusic/{}\r\n\r\n",
                env!("CARGO_PKG_VERSION")
            )
        );
        let one = request("192.168.1.20:1900".parse().expect("one"), UDN);
        assert!(one.contains("HOST: 192.168.1.20:1900\r\n") && one.contains("MX: 1\r\n"));
        assert!(one.contains(&format!("ST: {UDN}\r\n")) && one.ends_with("\r\n\r\n"));
    }

    #[test]
    fn an_answer_gives_the_description_of_the_device_it_came_from() {
        let answer = read(&reply("http://192.168.1.20:8200/rootDesc.xml")).expect("an answer");
        assert_eq!(
            answer.location.as_str(),
            "http://192.168.1.20:8200/rootDesc.xml"
        );
        assert_eq!(answer.home.ip(), from());
        assert_eq!(answer.udn.as_deref(), Some(UDN));
        // Names of headers in any case, and bare line feeds.
        let odd = reply("http://192.168.1.20:8200/rootDesc.xml")
            .replace("LOCATION", "Location")
            .replace("ST:", "st:")
            .replace("\r\n", "\n");
        assert!(read(&odd).is_some());
    }

    #[test]
    fn a_location_that_is_not_the_senders_own_is_dropped() {
        for location in [
            // Another computer on the network, and one off it.
            "http://192.168.1.21:8200/rootDesc.xml",
            "http://8.8.8.8/rootDesc.xml",
            "http://music.example/rootDesc.xml",
            // A name, whatever it would come to.
            "http://nas.local:8200/rootDesc.xml",
            "http://localhost:8200/rootDesc.xml",
            "http://192.168.1.20.example/rootDesc.xml",
            "http://192.168.1.20@8.8.8.8/rootDesc.xml",
            "http://robin:hunter2@192.168.1.20/rootDesc.xml",
            "ftp://192.168.1.20/rootDesc.xml",
            "file:///etc/passwd",
            "/rootDesc.xml",
            "",
        ] {
            assert_eq!(read(&reply(location)), None, "{location}");
        }
        // The sender's own address, when the sender is out on the
        // internet, is no better.
        let far: IpAddr = "8.8.8.8".parse().expect("a number");
        assert_eq!(
            answer(
                reply("http://8.8.8.8/rootDesc.xml").as_bytes(),
                far,
                MEDIA_SERVER
            ),
            None
        );
        let long = format!("http://192.168.1.20/{}", "a".repeat(MOST_ADDRESS));
        assert_eq!(read(&reply(&long)), None);
    }

    #[test]
    fn what_is_no_answer_to_the_search_is_dropped() {
        let good = reply("http://192.168.1.20:8200/rootDesc.xml");
        for bad in [
            good.replace("200 OK", "404 Not Found"),
            good.replace("HTTP/1.1 200 OK", "NOTIFY * HTTP/1.1"),
            good.replace("HTTP/1.1 200 OK", "M-SEARCH * HTTP/1.1"),
            // Something else answering a search it was not sent.
            good.replace(
                &format!("ST: {MEDIA_SERVER}"),
                "ST: urn:schemas-upnp-org:device:InternetGatewayDevice:1",
            ),
            good.replace("LOCATION", "X-LOCATION"),
            // A location given twice.
            good.replace("EXT:", "LOCATION: http://192.168.1.20:8200/other.xml"),
            good.replace("rootDesc.xml", "root\u{0}Desc.xml"),
            String::new(),
            "\r\n\r\n".to_owned(),
        ] {
            assert_eq!(read(&bad), None, "{bad:?}");
        }
        assert_eq!(answer(b"\xff\xfe not text", from(), MEDIA_SERVER), None);
    }

    #[test]
    fn a_search_for_one_device_takes_only_that_devices_answer() {
        let good = reply("http://192.168.1.20:8200/rootDesc.xml");
        assert!(answer(good.as_bytes(), from(), UDN).is_some());
        let upper = UDN.to_ascii_uppercase().replace("UUID:", "uuid:");
        assert!(answer(good.as_bytes(), from(), &upper).is_some());
        let other = "uuid:4d696e69-444c-164e-9d41-000000000002";
        assert_eq!(answer(good.as_bytes(), from(), other), None);
    }

    #[test]
    fn a_devices_id_is_plain() {
        assert!(is_udn(UDN));
        assert!(is_udn("uuid:Upnp-Made_up.1"));
        let long = format!("uuid:{}", "a".repeat(129));
        for not in [
            "",
            "uuid:",
            "4d696e69-444c-164e-9d41-000000000001",
            "uuid:a b",
            "uuid:a\r\nST: ssdp:all",
            "uuid:a::urn:x",
            long.as_str(),
        ] {
            assert!(!is_udn(not), "{not:?}");
        }
    }

    /// Something at this computer that answers every search it is sent
    /// with `replies`, and counts the searches.
    struct Device {
        at: SocketAddr,
        searches: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
        /// Where the last search came from.
        asker: std::sync::Arc<std::sync::Mutex<Option<SocketAddr>>>,
        socket: std::sync::Arc<UdpSocket>,
    }

    impl Device {
        async fn start(replies: impl Fn(SocketAddr) -> Vec<Vec<u8>> + Send + 'static) -> Self {
            let socket = std::sync::Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("a port"));
            let at = socket.local_addr().expect("an address");
            let searches = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let asker = std::sync::Arc::new(std::sync::Mutex::new(None));
            let (heard, seen, serving) = (searches.clone(), asker.clone(), socket.clone());
            tokio::spawn(async move {
                let mut datagram = vec![0_u8; 4096];
                while let Ok((length, from)) = serving.recv_from(&mut datagram).await {
                    let text = String::from_utf8_lossy(&datagram[..length]).into_owned();
                    let first = heard.lock().expect("held by no panic").is_empty();
                    heard.lock().expect("held by no panic").push(text);
                    *seen.lock().expect("held by no panic") = Some(from);
                    // The second sending of a search is answered by nothing
                    // new, as a device may answer each or only one.
                    if first {
                        for reply in replies(at) {
                            let _ = serving.send_to(&reply, from).await;
                        }
                    }
                }
            });
            Self {
                at,
                searches,
                asker,
                socket,
            }
        }

        fn searches(&self) -> Vec<String> {
            self.searches.lock().expect("held by no panic").clone()
        }
    }

    fn of_this_computer(to: SocketAddr) -> Search {
        Search {
            to,
            one: None,
            from: None,
            target: MEDIA_SERVER.into(),
            window: Duration::from_millis(600),
        }
    }

    #[tokio::test]
    async fn a_search_is_two_datagrams_and_then_the_socket_is_gone() {
        let device = Device::start(|at| {
            vec![reply(&format!("http://127.0.0.1:{}/rootDesc.xml", at.port())).into_bytes()]
        })
        .await;
        let found = search(&of_this_computer(device.at))
            .await
            .expect("searched");
        assert_eq!(found.len(), 1);
        assert_eq!(
            found[0].location.as_str(),
            format!("http://127.0.0.1:{}/rootDesc.xml", device.at.port())
        );
        let searches = device.searches();
        assert_eq!(searches.len(), SENDS);
        assert!(searches[0].starts_with("M-SEARCH * HTTP/1.1\r\n"));
        assert!(searches[0].contains(&format!("HOST: {}\r\n", device.at)));

        // Nobody is there to hear a late answer: the port is closed, and
        // the system says so to whoever writes to it.
        let asker = device
            .asker
            .lock()
            .expect("held by no panic")
            .expect("asked");
        device.socket.connect(asker).await.expect("aimed");
        let mut refused = false;
        for _ in 0..20 {
            if device.socket.send(b"late").await.is_err() {
                refused = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(refused, "the search's socket still takes datagrams");
    }

    #[tokio::test]
    async fn a_search_of_one_computer_goes_to_everyone_too_and_takes_only_its_answers() {
        // Everyone is one stand-in here, and the one computer another.
        let own = |at: SocketAddr| {
            vec![reply(&format!("http://127.0.0.1:{}/rootDesc.xml", at.port())).into_bytes()]
        };
        let (everyone, one) = (Device::start(own).await, Device::start(own).await);
        let mut both = of_this_computer(everyone.at);
        both.one = Some(one.at);
        let found = search(&both).await.expect("searched");
        // Both answered from this computer, which is the one that was
        // meant.
        assert_eq!(found.len(), 2);
        assert_eq!(
            (everyone.searches().len(), one.searches().len()),
            (SENDS, SENDS)
        );
        assert!(one.searches()[0].contains(&format!("HOST: {}\r\n", one.at)));

        // Another computer is meant: what this one answers is not taken.
        let elsewhere = Device::start(own).await;
        let mut other = of_this_computer(elsewhere.at);
        other.one = Some("127.0.0.3:9".parse().expect("an address"));
        assert!(search(&other).await.expect("searched").is_empty());
        assert_eq!(elsewhere.searches().len(), SENDS);
    }

    #[tokio::test]
    async fn only_believable_answers_come_out_of_a_search() {
        let device = Device::start(|at| {
            let own = format!("http://127.0.0.1:{}/rootDesc.xml", at.port());
            let mut replies = vec![
                // Another computer, the internet, a name, a file.
                reply("http://192.168.1.21:8200/rootDesc.xml").into_bytes(),
                reply("http://8.8.8.8/rootDesc.xml").into_bytes(),
                reply(&format!("http://localhost:{}/rootDesc.xml", at.port())).into_bytes(),
                reply("file:///etc/passwd").into_bytes(),
                // Longer than is read, with a good location in it.
                format!("{}{}", reply(&own), "x".repeat(MOST_DATAGRAM)).into_bytes(),
                b"\xff\xff\xff".to_vec(),
                reply(&own).into_bytes(),
                // The same once more, as a device with several addresses
                // of its own sends.
                reply(&own).into_bytes(),
            ];
            replies.push(reply(&format!("http://127.0.0.1:{}/other.xml", at.port())).into_bytes());
            replies
        })
        .await;
        let found = search(&of_this_computer(device.at))
            .await
            .expect("searched");
        let locations: Vec<_> = found.iter().map(|answer| answer.location.path()).collect();
        assert_eq!(locations, ["/rootDesc.xml", "/other.xml"]);
    }

    /// Answers one search with what each of `said` is: the last number of
    /// the `127.0.1.x` it comes from, and the datagram.
    async fn crowd(said: Vec<(u8, Vec<u8>)>) -> SocketAddr {
        let socket = UdpSocket::bind("127.0.0.1:0").await.expect("a port");
        let at = socket.local_addr().expect("an address");
        let mut senders = std::collections::HashMap::new();
        for (from, _) in &said {
            if !senders.contains_key(from) {
                let sender = UdpSocket::bind((format!("127.0.1.{from}"), 0));
                senders.insert(*from, sender.await.expect("a port"));
            }
        }
        tokio::spawn(async move {
            let mut datagram = vec![0_u8; 4096];
            let (_, asker) = socket.recv_from(&mut datagram).await.expect("a search");
            for (n, (from, datagram)) in said.iter().enumerate() {
                let _ = senders[from].send_to(datagram, asker).await;
                // The search has to keep up, or the system drops some.
                if n % 16 == 0 {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            }
        });
        at
    }

    fn named(from: u8, n: usize) -> (u8, Vec<u8>) {
        let location = format!("http://127.0.1.{from}:8200/{n}.xml");
        (from, reply(&location).into_bytes())
    }

    #[tokio::test]
    async fn a_search_is_over_once_it_has_enough_answers() {
        let everyone = (1..=50).flat_map(|from| [named(from, 0), named(from, 1)]);
        let mut asked = of_this_computer(crowd(everyone.collect()).await);
        asked.window = Duration::from_secs(20);
        let begun = std::time::Instant::now();
        let found = search(&asked).await.expect("searched");
        assert_eq!(found.len(), MOST_ANSWERS);
        // Having them, it does not wait out its time.
        assert!(begun.elapsed() < Duration::from_secs(10));
    }

    #[tokio::test]
    async fn quick_junk_does_not_end_a_search_before_the_answer_comes() {
        let mut said: Vec<_> = (0..MOST_ANSWERS * 3)
            .map(|_| (1, b"junk".to_vec()))
            .collect();
        said.push(named(2, 0));
        let found = search(&of_this_computer(crowd(said).await))
            .await
            .expect("searched");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].location.as_str(), "http://127.0.1.2:8200/0.xml");
    }

    #[tokio::test]
    async fn junk_is_not_read_without_end() {
        let said = (0..MOST_DATAGRAMS + 100).map(|_| (1, b"junk".to_vec()));
        let mut asked = of_this_computer(crowd(said.collect()).await);
        asked.window = Duration::from_secs(20);
        let begun = std::time::Instant::now();
        assert!(search(&asked).await.expect("searched").is_empty());
        assert!(begun.elapsed() < Duration::from_secs(10));
    }

    #[tokio::test]
    async fn one_sender_does_not_crowd_out_the_others() {
        let mut said: Vec<_> = (0..100).map(|n| named(1, n)).collect();
        said.push(named(2, 0));
        let found = search(&of_this_computer(crowd(said).await))
            .await
            .expect("searched");
        let locations: Vec<_> = found
            .iter()
            .map(|answer| answer.location.as_str())
            .collect();
        assert_eq!(
            locations,
            [
                "http://127.0.1.1:8200/0.xml",
                "http://127.0.1.1:8200/1.xml",
                "http://127.0.1.2:8200/0.xml",
            ]
        );
    }

    #[tokio::test]
    async fn a_search_ends_when_its_time_is_up_with_nobody_there() {
        // A port nothing listens at.
        let nobody = {
            let socket = UdpSocket::bind("127.0.0.1:0").await.expect("a port");
            socket.local_addr().expect("an address")
        };
        let begun = std::time::Instant::now();
        let found = search(&of_this_computer(nobody)).await.expect("searched");
        assert!(found.is_empty());
        let took = begun.elapsed();
        assert!(
            took >= Duration::from_millis(550) && took < Duration::from_secs(3),
            "{took:?}"
        );
    }
}
