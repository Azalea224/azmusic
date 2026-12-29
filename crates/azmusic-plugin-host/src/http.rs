// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! HTTPS requests made on a plugin's behalf.
//!
//! A plugin reaches only the hosts its manifest lists, and the user saw
//! that list before switching it on. Everything here exists to keep that
//! promise: HTTPS only, the host matched exactly, no redirects followed
//! (one could lead anywhere), no cookies kept, and a limit on how long a
//! request may take and how much may come back.
//!
//! A name is also only followed to a public address. Whoever wrote a
//! plugin chose the names in its manifest and may own them, and a name of
//! theirs pointed at `127.0.0.1` or at the router would otherwise let the
//! plugin talk to this computer and its network, which no user agreed to
//! by reading "send requests to example.org".

use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use url::{Host, Url};

/// How long a request may take, from sending it to the last of the reply.
pub(crate) const TIMEOUT: Duration = Duration::from_secs(10);
/// The most that may be sent or come back in one body.
pub(crate) const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
/// The most headers a request may carry.
const MAX_HEADERS: usize = 64;

/// What a plugin asked for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Request {
    pub(crate) method: String,
    pub(crate) url: String,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: Option<Vec<u8>>,
}

/// What came back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Response {
    pub(crate) status: u16,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: Vec<u8>,
}

/// Why there is no reply. Mirrors `http-error` in the plugin API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Error {
    /// The plugin may not make this request.
    NotAllowed(String),
    /// It took too long.
    Timeout,
    /// It was tried and did not work.
    Failed(String),
}

/// A request that has been found to be one the plugin may make.
#[derive(Debug)]
pub(crate) struct Checked {
    method: reqwest::Method,
    url: Url,
    headers: reqwest::header::HeaderMap,
    body: Option<Vec<u8>>,
}

/// Decides whether a plugin allowed to reach `allowed` may make `request`.
/// Nothing is sent.
pub(crate) fn check(request: Request, allowed: &[String]) -> Result<Checked, Error> {
    let not_allowed = |why: &str| Error::NotAllowed(why.to_owned());

    let url = Url::parse(&request.url).map_err(|_| not_allowed("the address is not a URL"))?;
    if url.scheme() != "https" {
        return Err(not_allowed("only https addresses may be fetched"));
    }
    // A name, never a bare IP address: a manifest lists names, and the
    // user agreed to names.
    let Some(Host::Domain(host)) = url.host() else {
        return Err(not_allowed("the address must name a host"));
    };
    if !url.username().is_empty() || url.password().is_some() {
        return Err(not_allowed("the address must not carry a user name"));
    }
    if url.port().is_some() {
        return Err(not_allowed("only the standard https port may be used"));
    }
    // `Url` has already lower-cased the host and put it in its ASCII form.
    let host = host.trim_end_matches('.');
    if !allowed.iter().any(|name| name.eq_ignore_ascii_case(host)) {
        return Err(Error::NotAllowed(format!(
            "{host} is not listed under network in plugin.toml"
        )));
    }

    let method = match request.method.to_ascii_uppercase().as_str() {
        "GET" => reqwest::Method::GET,
        "HEAD" => reqwest::Method::HEAD,
        "POST" => reqwest::Method::POST,
        "PUT" => reqwest::Method::PUT,
        "PATCH" => reqwest::Method::PATCH,
        "DELETE" => reqwest::Method::DELETE,
        other => {
            return Err(Error::Failed(format!(
                "{other} is not a method plugins may use"
            )));
        }
    };

    if request.headers.len() > MAX_HEADERS {
        return Err(Error::Failed("too many headers".to_owned()));
    }
    let mut headers = reqwest::header::HeaderMap::new();
    for (name, value) in &request.headers {
        let header = reqwest::header::HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| Error::Failed(format!("{name:?} is not a header name")))?;
        // Naming another site in `Host` would reach it through the allowed
        // one's address; the rest are the connection's own business.
        if [
            reqwest::header::HOST,
            reqwest::header::CONTENT_LENGTH,
            reqwest::header::TRANSFER_ENCODING,
            reqwest::header::CONNECTION,
            reqwest::header::UPGRADE,
        ]
        .contains(&header)
        {
            return Err(Error::NotAllowed(format!(
                "the {header} header may not be set"
            )));
        }
        let value = reqwest::header::HeaderValue::from_str(value)
            .map_err(|_| Error::Failed(format!("the value of {name} is not a header value")))?;
        headers.append(header, value);
    }

    if request
        .body
        .as_ref()
        .is_some_and(|body| body.len() > MAX_BODY_BYTES)
    {
        return Err(Error::Failed("the body is too large".to_owned()));
    }
    Ok(Checked {
        method,
        url,
        headers,
        body: request.body,
    })
}

/// Whether an address is out on the internet: not this computer, not its
/// own network, and not one of the ranges kept for special uses.
///
/// But for 198.18.0.0/15. It is kept for measuring network equipment, so
/// no home uses it, and a VPN program that sorts connections by name
/// (Clash, Mihomo, sing-box) answers every lookup with a stand-in out of
/// it and takes what is sent there to the host that was asked for. Refused,
/// no plugin reached anything behind one. What does answer there still has
/// to have the certificate of the host the plugin named. The stand-ins such
/// a program gives for IPv6 are unique local addresses, as a home's own may
/// be, and stay refused: there is one of these beside them.
fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            !(v4.is_unspecified()
                || v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.is_documentation()
                // Carrier-grade NAT, 100.64.0.0/10.
                || (a == 100 && (b & 0xc0) == 64)
                // Protocol assignments, 192.0.0.0/24, and what is kept for
                // the future, 240/4.
                || (a == 192 && b == 0 && v4.octets()[2] == 0)
                || a >= 240)
        }
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => is_public(IpAddr::V4(v4)),
            None => {
                let first = v6.segments()[0];
                !(v6.is_unspecified()
                    || v6.is_loopback()
                    || v6.is_multicast()
                    // Unique local, fc00::/7, and link local, fe80::/10.
                    || (first & 0xfe00) == 0xfc00
                    || (first & 0xffc0) == 0xfe80
                    // Documentation, 2001:db8::/32.
                    || (first == 0x2001 && v6.segments()[1] == 0x0db8))
            }
        },
    }
}

/// The names of the proxies the environment tells HTTPS requests to go
/// through, lower-cased. An entry without a scheme is taken as reqwest
/// takes it: as `http://`.
fn proxy_names(values: impl IntoIterator<Item = String>) -> Vec<String> {
    values
        .into_iter()
        .filter_map(|value| {
            let value = value.trim();
            let url = Url::parse(value)
                .ok()
                .filter(Url::has_host)
                .or_else(|| Url::parse(&format!("http://{value}")).ok())?;
            match url.host()? {
                Host::Domain(name) => Some(name.trim_end_matches('.').to_ascii_lowercase()),
                // An address is connected to without being looked up.
                Host::Ipv4(_) | Host::Ipv6(_) => None,
            }
        })
        .collect()
}

/// The proxies this process was started with, as reqwest reads them.
fn proxies_in_the_environment() -> Vec<String> {
    proxy_names(
        ["https_proxy", "HTTPS_PROXY", "all_proxy", "ALL_PROXY"]
            .into_iter()
            .filter_map(|name| std::env::var(name).ok()),
    )
}

/// Looks names up, and gives only their public addresses.
///
/// With a proxy in the environment the name looked up is the proxy's, not
/// the one a plugin asked for, and a proxy is very often on this computer
/// or this network. Those names were chosen by the user, not by a plugin,
/// and are let through as they are.
#[derive(Debug)]
struct PublicOnly {
    proxies: Vec<String>,
}

impl reqwest::dns::Resolve for PublicOnly {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_owned();
        let anywhere = self
            .proxies
            .iter()
            .any(|proxy| proxy.eq_ignore_ascii_case(host.trim_end_matches('.')));
        Box::pin(async move {
            let found = tokio::task::spawn_blocking(move || {
                (host.as_str(), 0)
                    .to_socket_addrs()
                    .map(|addresses| addresses.collect::<Vec<SocketAddr>>())
            })
            .await??;
            let public: Vec<SocketAddr> = found
                .into_iter()
                .filter(|address| anywhere || is_public(address.ip()))
                .collect();
            if public.is_empty() {
                return Err("the name does not lead to a public address".into());
            }
            let addresses: reqwest::dns::Addrs = Box::new(public.into_iter());
            Ok(addresses)
        })
    }
}

/// The one client every plugin's requests go through. It follows no
/// redirects, keeps no cookies and uses the system's TLS.
fn client() -> Result<&'static reqwest::Client, Error> {
    static CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(TIMEOUT)
                .https_only(true)
                .dns_resolver(Arc::new(PublicOnly {
                    proxies: proxies_in_the_environment(),
                }))
                .user_agent(concat!("azmusic-plugin/", env!("CARGO_PKG_VERSION")))
                .build()
                .map_err(|error| error.to_string())
        })
        .as_ref()
        .map_err(|error| Error::Failed(error.clone()))
}

/// Checks `request` and, if the plugin may make it, makes it.
pub(crate) async fn fetch(request: Request, allowed: &[String]) -> Result<Response, Error> {
    let checked = check(request, allowed)?;
    let client = client()?;
    // The client has the same limit; this one also covers anything it does
    // not count.
    tokio::time::timeout(TIMEOUT, send(client, checked))
        .await
        .unwrap_or(Err(Error::Timeout))
}

async fn send(client: &reqwest::Client, checked: Checked) -> Result<Response, Error> {
    let mut request = client
        .request(checked.method, checked.url)
        .headers(checked.headers);
    if let Some(body) = checked.body {
        request = request.body(body);
    }
    let mut reply = request.send().await.map_err(failure)?;

    let too_large = || Error::Failed("the reply is too large".to_owned());
    if reply
        .content_length()
        .is_some_and(|length| length > MAX_BODY_BYTES as u64)
    {
        return Err(too_large());
    }
    let status = reply.status().as_u16();
    let headers = reply
        .headers()
        .iter()
        .map(|(name, value)| {
            (
                name.as_str().to_owned(),
                String::from_utf8_lossy(value.as_bytes()).into_owned(),
            )
        })
        .collect();
    let mut body = Vec::new();
    while let Some(chunk) = reply.chunk().await.map_err(failure)? {
        if body.len() + chunk.len() > MAX_BODY_BYTES {
            return Err(too_large());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(Response {
        status,
        headers,
        body,
    })
}

/// A failure in words for a plugin. The address is left out: the plugin
/// knows it, and it may carry a key the log should not.
fn failure(error: reqwest::Error) -> Error {
    if error.is_timeout() {
        Error::Timeout
    } else {
        Error::Failed(error.without_url().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(url: &str) -> Request {
        Request {
            method: "GET".into(),
            url: url.into(),
            ..Request::default()
        }
    }

    fn allowed() -> Vec<String> {
        vec!["lrclib.net".to_owned(), "api.example.org".to_owned()]
    }

    fn refused(url: &str) -> String {
        match check(get(url), &allowed()) {
            Err(Error::NotAllowed(why)) => why,
            other => panic!("{url} should not be allowed, got {other:?}"),
        }
    }

    #[test]
    fn the_names_of_proxies_are_read_as_reqwest_reads_them() {
        let names = proxy_names(
            [
                "http://localhost:7890",
                "Proxy.Corp.Example:3128",
                "socks5h://user:secret@tunnel.example./",
                "http://127.0.0.1:7890",
                "http://[::1]:7890",
                "",
            ]
            .map(str::to_owned),
        );
        assert_eq!(names, ["localhost", "proxy.corp.example", "tunnel.example"]);
    }

    #[test]
    fn allows_listed_hosts_over_https() {
        for url in [
            "https://lrclib.net/api/get?track_name=a",
            "https://LRCLIB.net/",
            "https://lrclib.net./api",
            "https://api.example.org/v1",
        ] {
            assert!(check(get(url), &allowed()).is_ok(), "{url}");
        }
    }

    #[test]
    fn refuses_everything_else() {
        assert!(refused("https://example.com/").contains("example.com is not listed"));
        // A listed host does not cover the names under or around it.
        refused("https://www.lrclib.net/");
        refused("https://example.org/");
        refused("https://lrclib.net.evil.example/");
        refused("https://evil.example/?lrclib.net");
        refused("https://lrclib.net@evil.example/");
        // Nor other ways of reaching it.
        assert!(refused("http://lrclib.net/").contains("https"));
        refused("ftp://lrclib.net/");
        refused("file:///etc/passwd");
        refused("https://user:secret@lrclib.net/");
        refused("https://lrclib.net:8443/");
        refused("not a url");
        refused("https://127.0.0.1/");
        refused("https://[::1]/");
    }

    #[test]
    fn an_address_listed_as_a_number_is_still_refused() {
        // The manifest's own check lets a dotted number through as a name.
        let allowed = vec!["127.0.0.1".to_owned()];
        assert!(matches!(
            check(get("https://127.0.0.1/"), &allowed),
            Err(Error::NotAllowed(_))
        ));
    }

    #[test]
    fn nothing_is_allowed_without_a_list() {
        assert!(matches!(
            check(get("https://lrclib.net/"), &[]),
            Err(Error::NotAllowed(_))
        ));
    }

    #[test]
    fn checks_methods_headers_and_bodies() {
        let with = |change: fn(&mut Request)| {
            let mut request = get("https://lrclib.net/");
            change(&mut request);
            check(request, &allowed())
        };
        assert!(with(|r| r.method = "post".into()).is_ok());
        assert!(matches!(
            with(|r| r.method = "CONNECT".into()),
            Err(Error::Failed(_))
        ));
        assert!(with(|r| r.headers.push(("Accept".into(), "text/plain".into()))).is_ok());
        assert!(matches!(
            with(|r| r.headers.push(("Host".into(), "evil.example".into()))),
            Err(Error::NotAllowed(_))
        ));
        assert!(matches!(
            with(|r| r.headers.push(("bad name".into(), "v".into()))),
            Err(Error::Failed(_))
        ));
        assert!(matches!(
            with(|r| r.headers.push(("X-A".into(), "line\r\nbreak".into()))),
            Err(Error::Failed(_))
        ));
        assert!(matches!(
            with(|r| r.body = Some(vec![0; MAX_BODY_BYTES + 1])),
            Err(Error::Failed(_))
        ));
    }

    #[test]
    fn only_public_addresses_are_followed() {
        for private in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "192.0.0.1",
            "240.0.0.1",
            "255.255.255.255",
            "::1",
            "::",
            "fe80::1",
            "fd00::1",
            "::ffff:127.0.0.1",
            "::ffff:192.168.1.1",
        ] {
            let address: IpAddr = private.parse().expect("an address");
            assert!(!is_public(address), "{private} was taken for public");
        }
        for public in [
            "1.1.1.1",
            "93.184.216.34",
            "2606:4700:4700::1111",
            "::ffff:1.1.1.1",
            // The stand-ins of a VPN program that goes by names.
            "198.18.0.1",
            "198.19.255.255",
            "::ffff:198.18.0.1",
        ] {
            let address: IpAddr = public.parse().expect("an address");
            assert!(is_public(address), "{public} was refused");
        }
    }
}
