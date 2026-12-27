// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Requests to a media server, and the envelope an action travels in.
//!
//! Written from the UPnP/1.1 Device Architecture, section 3.2 (control).
//!
//! Every request made here has a time limit and a limit on what is read
//! of the answer, follows no redirect, and goes past any proxy the
//! system names: it is for one number on the user's own network, and
//! whoever calls has made sure of that number ([`crate::address::Home`]).
//! A redirect is an answer like any other that is not the one hoped for;
//! where it points is not looked at.
//!
//! No error made here holds an address or repeats the HTTP library's
//! words or a device's. A device's own error is told by its number.

use std::time::Duration;

use azmusic_provider::{Later, ProviderError, Result};
use reqwest::StatusCode;
use reqwest::header::{CONTENT_TYPE, HeaderValue, USER_AGENT};
use url::Url;

use crate::ssdp::user_agent;
use crate::xml::{self, Limits, escaped};

/// The service all of this is about, in the version every media server
/// has.
pub(crate) const CONTENT_DIRECTORY: &str = "urn:schemas-upnp-org:service:ContentDirectory:1";

/// The element a device's refusal is in.
pub(crate) const REFUSAL: &str = "UPnPError";

/// How long a device gets to take a connection, and to answer in full.
const CONNECT_WAIT: Duration = Duration::from_secs(5);
const WAIT: Duration = Duration::from_secs(20);

/// The most of an action's answer that is read. Two hundred tracks with
/// all that is said of them are some three hundred kilobytes.
pub(crate) const MOST_OF_ANSWER: usize = 4 * 1024 * 1024;

/// The most of a description that is read. One is a few kilobytes.
pub(crate) const MOST_OF_DESCRIPTION: usize = 256 * 1024;

/// The most of a cover that is read.
pub(crate) const MOST_OF_PICTURE: usize = 4 * 1024 * 1024;

/// How long a whole list may take, however many parts it is read in.
const LIST_WAIT: Duration = Duration::from_secs(30);

/// How long the system gets to look up a name.
const LOOKUP_WAIT: Duration = Duration::from_secs(5);

/// How an envelope is read: it is flat, and what it carries is one long
/// text.
const ENVELOPE: Limits = Limits {
    depth: 8,
    elements: 64,
    text: MOST_OF_ANSWER,
};

/// How long requests may take, and what is made of several.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Waits {
    pub(crate) connect: Duration,
    pub(crate) whole: Duration,
    /// All the parts of one list together.
    pub(crate) list: Duration,
    /// Looking up the name of a computer.
    pub(crate) lookup: Duration,
    /// Between two looks for a chosen server that was not found.
    pub(crate) hold_off: Duration,
}

impl Default for Waits {
    fn default() -> Self {
        Self {
            connect: CONNECT_WAIT,
            whole: WAIT,
            list: LIST_WAIT,
            lookup: LOOKUP_WAIT,
            hold_off: crate::HOLD_OFF,
        }
    }
}

/// What came back for a plain request.
pub(crate) struct Got {
    pub(crate) status: StatusCode,
    pub(crate) body: Vec<u8>,
}

/// What an action answered: its out arguments, by name.
#[derive(Debug)]
pub(crate) struct Answered(Vec<(String, String)>);

impl Answered {
    /// One out argument, as it stood.
    pub(crate) fn get(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(known, _)| known == name)
            .map(|(_, value)| value.as_str())
    }

    /// One out argument that is a count.
    pub(crate) fn count(&self, name: &str) -> Option<usize> {
        self.get(name)?.trim().parse().ok()
    }
}

/// The HTTP client.
#[derive(Debug, Clone)]
pub(crate) struct Http(
    /// Made at the first request: making one reads the system's
    /// certificates, and a provider is made whether its source is on or
    /// not.
    Later<reqwest::Client>,
);

impl Http {
    pub(crate) fn new(waits: Waits) -> Result<Self> {
        Ok(Self(Later::new(move || {
            reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                // A proxy would be another machine asked in the device's
                // place, and none stands between this computer and one on
                // its own network.
                .no_proxy()
                .connect_timeout(waits.connect)
                .timeout(waits.whole)
                .build()
                .map_err(|_| {
                    ProviderError::Other(
                        "the encryption library for the network did not start".into(),
                    )
                })
        })))
    }

    /// Asks for what is at an address and reads at most `most` bytes of
    /// it. More than that is an error, not a part.
    pub(crate) async fn get(&self, url: Url, most: usize) -> Result<Got> {
        let request = self.0.made()?.get(url).header(USER_AGENT, agent());
        read(request, most).await
    }

    /// Invokes an action of the ContentDirectory service at `control`
    /// and gives its out arguments.
    pub(crate) async fn act(
        &self,
        control: &Url,
        action: &str,
        arguments: &[(&str, &str)],
    ) -> Result<Answered> {
        let request = self
            .0
            .made()?
            .post(control.clone())
            .header(USER_AGENT, agent())
            .header(CONTENT_TYPE, "text/xml; charset=\"utf-8\"")
            .header("SOAPACTION", format!("\"{CONTENT_DIRECTORY}#{action}\""))
            .body(envelope(action, arguments));
        let got = read(request, MOST_OF_ANSWER).await?;
        let text = String::from_utf8_lossy(&got.body);
        match got.status.as_u16() {
            200 => answered(&text, action).ok_or_else(unreadable),
            // How a device says an action failed.
            500 => Err(match fault(&text) {
                Some(701) => ProviderError::NotFound("the media server no longer has it".into()),
                Some(708 | 710) => ProviderError::Other(
                    "The media server cannot search the way azmusic asked it to.".into(),
                ),
                Some(code) => ProviderError::Incompatible(format!(
                    "the media server refused with error {code}"
                )),
                None => unreadable(),
            }),
            503 => Err(ProviderError::Network(
                "the media server is not ready yet".into(),
            )),
            code => Err(ProviderError::Incompatible(format!(
                "the media server answered with {code}"
            ))),
        }
    }
}

fn agent() -> HeaderValue {
    HeaderValue::from_str(&user_agent()).unwrap_or(HeaderValue::from_static("azmusic"))
}

/// Sends a request and reads its answer up to a limit.
async fn read(request: reqwest::RequestBuilder, most: usize) -> Result<Got> {
    let mut response = request.send().await.map_err(|error| unreachable(&error))?;
    let status = response.status();
    if response
        .content_length()
        .is_some_and(|length| length > most as u64)
    {
        return Err(too_long());
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| unreachable(&error))?
    {
        if body.len() + chunk.len() > most {
            return Err(too_long());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(Got { status, body })
}

/// The envelope of an action, as the architecture writes it.
fn envelope(action: &str, arguments: &[(&str, &str)]) -> String {
    let mut body = format!(
        "<?xml version=\"1.0\"?>\n\
         <s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
         s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\">\
         <s:Body><u:{action} xmlns:u=\"{CONTENT_DIRECTORY}\">"
    );
    for (name, value) in arguments {
        body.push_str(&format!("<{name}>{}</{name}>", escaped(value)));
    }
    body.push_str(&format!("</u:{action}></s:Body></s:Envelope>"));
    body
}

/// The out arguments in the answer to an action.
fn answered(text: &str, action: &str) -> Option<Answered> {
    let root = xml::read(text, ENVELOPE).root?;
    let response = root
        .child("Body")?
        .child(&format!("{action}Response"))
        .filter(|response| response.sound())?;
    Some(Answered(
        response
            .children
            .iter()
            .map(|argument| (argument.name.clone(), argument.text.clone()))
            .collect(),
    ))
}

/// The number of the error in a device's refusal.
fn fault(text: &str) -> Option<u32> {
    let root = xml::read(text, ENVELOPE).root?;
    root.child("Body")?
        .child("Fault")?
        .child("detail")?
        .child(REFUSAL)?
        .text_of("errorCode")?
        .parse()
        .ok()
}

fn too_long() -> ProviderError {
    ProviderError::Incompatible("the media server's answer is too long".into())
}

pub(crate) fn unreadable() -> ProviderError {
    ProviderError::Incompatible("the media server's answer could not be read".into())
}

const TOO_SLOW: &str = "the media server took too long to answer";

pub(crate) fn too_slow() -> ProviderError {
    ProviderError::Network(TOO_SLOW.into())
}

/// Why a device could not be reached, in words of azmusic's own.
fn unreachable(error: &reqwest::Error) -> ProviderError {
    let words = if error.is_timeout() {
        TOO_SLOW
    } else if error.is_connect() {
        "the media server could not be reached"
    } else {
        "the connection to the media server broke off"
    };
    ProviderError::Network(words.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_envelope_is_what_the_architecture_gives() {
        let body = envelope(
            "Browse",
            &[
                ("ObjectID", "64$1 <&> \"x\""),
                ("BrowseFlag", "BrowseMetadata"),
            ],
        );
        assert_eq!(
            body,
            "<?xml version=\"1.0\"?>\n<s:Envelope \
             xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
             s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body>\
             <u:Browse xmlns:u=\"urn:schemas-upnp-org:service:ContentDirectory:1\">\
             <ObjectID>64$1 &lt;&amp;&gt; &quot;x&quot;</ObjectID>\
             <BrowseFlag>BrowseMetadata</BrowseFlag></u:Browse></s:Body></s:Envelope>"
        );
        // And it reads back as what went in.
        let root = xml::read(&body, ENVELOPE).root.expect("a root");
        let sent = root
            .child("Body")
            .and_then(|body| body.child("Browse"))
            .expect("the action");
        assert_eq!(sent.text_of("ObjectID"), Some("64$1 <&> \"x\""));
    }

    #[test]
    fn an_answers_arguments_are_read_whatever_its_prefixes() {
        let text = r#"<?xml version="1.0" encoding="utf-8"?>
            <SOAP-ENV:Envelope xmlns:SOAP-ENV="http://schemas.xmlsoap.org/soap/envelope/">
            <SOAP-ENV:Body><m:BrowseResponse xmlns:m="urn:schemas-upnp-org:service:ContentDirectory:1">
            <Result>&lt;DIDL-Lite&gt;&lt;item id=&quot;1&quot;/&gt;&lt;/DIDL-Lite&gt;</Result>
            <NumberReturned> 1 </NumberReturned><TotalMatches>12</TotalMatches><UpdateID>3</UpdateID>
            </m:BrowseResponse></SOAP-ENV:Body></SOAP-ENV:Envelope>"#;
        let answer = answered(text, "Browse").expect("an answer");
        assert_eq!(
            answer.get("Result"),
            Some("<DIDL-Lite><item id=\"1\"/></DIDL-Lite>")
        );
        assert_eq!(answer.count("NumberReturned"), Some(1));
        assert_eq!(answer.count("TotalMatches"), Some(12));
        assert_eq!(answer.count("Result"), None);
        assert_eq!(answer.get("Missing"), None);
        // The answer to another action is not this one's.
        assert!(answered(text, "Search").is_none());
        // Nor is one that broke off.
        assert!(answered(&text[..text.len() - 60], "Browse").is_none());
    }

    #[test]
    fn a_refusal_is_told_by_its_number() {
        let text = r#"<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/">
            <s:Body><s:Fault><faultcode>s:Client</faultcode><faultstring>UPnPError</faultstring>
            <detail><UPnPError xmlns="urn:schemas-upnp-org:control-1-0"><errorCode>701</errorCode>
            <errorDescription>mind the gap</errorDescription></UPnPError></detail></s:Fault>
            </s:Body></s:Envelope>"#;
        assert_eq!(fault(text), Some(701));
        assert_eq!(fault(&text.replace("701", "seven")), None);
        assert_eq!(fault("<html>Internal Server Error</html>"), None);
    }
}
