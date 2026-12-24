// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Asking the desktop for a file, through the XDG desktop portal.
//!
//! The portal shows the file chooser the desktop is set up to use, which
//! is the one the user knows, with their bookmarks and their way of
//! showing hidden files. Qt would only use it when its platform theme
//! offers a dialog to an application without widgets, and several themes
//! do not; asking the portal directly does not depend on the theme.

use std::collections::HashMap;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use url::Url;
use zbus::proxy::SignalStream;
use zbus::{Connection, Message, OwnedObjectPath, OwnedVariant, Proxy, Variant};

const SERVICE: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const CHOOSER_INTERFACE: &str = "org.freedesktop.portal.FileChooser";
const REQUEST_INTERFACE: &str = "org.freedesktop.portal.Request";

/// How long the portal has to take the request. How long the user then
/// spends choosing is theirs to decide.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(5);

/// One entry of the chooser's list of kinds of file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    /// What the kind is called, as shown to the user.
    pub name: String,
    /// The patterns a file name of this kind matches, such as `*.txt`.
    pub globs: Vec<String>,
}

impl Filter {
    /// A kind of file by its name and the patterns it matches.
    pub fn new(name: &str, globs: &[&str]) -> Self {
        Self {
            name: name.to_owned(),
            globs: globs.iter().map(|glob| (*glob).to_owned()).collect(),
        }
    }
}

/// Why the desktop's file chooser could not be used. The caller can fall
/// back to a chooser of its own.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the desktop's file chooser could not be used: {0}")]
pub struct ChooserError(String);

fn failed(error: &zbus::Error) -> ChooserError {
    ChooserError(error.to_string())
}

/// Counts requests, so each has a token of its own.
static REQUESTS: AtomicU32 = AtomicU32::new(0);

/// The object the portal answers a request on, which is known before the
/// request is made: the caller's bus name, without its colon and with
/// dots as underscores, then the token the caller chose.
fn request_path(unique_name: &str, token: &str) -> String {
    let sender = unique_name.trim_start_matches(':').replace('.', "_");
    format!("{PORTAL_PATH}/request/{sender}/{token}")
}

/// The file a portal's address stands for. Only a local file will do.
fn local_file(uri: &str) -> Option<PathBuf> {
    let url = Url::parse(uri).ok()?;
    if url.scheme() != "file" {
        return None;
    }
    url.to_file_path().ok()
}

async fn next_signal(stream: &mut SignalStream<'_>) -> Option<Message> {
    use zbus::export::futures_core::Stream;
    std::future::poll_fn(|context| Pin::new(&mut *stream).poll_next(context)).await
}

async fn listen<'a>(
    connection: &'a Connection,
    path: &str,
) -> Result<SignalStream<'a>, ChooserError> {
    let proxy = Proxy::new(connection, SERVICE, path.to_owned(), REQUEST_INTERFACE)
        .await
        .map_err(|error| failed(&error))?;
    proxy
        .receive_signal("Response")
        .await
        .map_err(|error| failed(&error))
}

/// Shows the desktop's file chooser and waits for the user.
///
/// `Ok(None)` means the user closed it without choosing. An error means
/// the chooser could not be shown at all: there is no portal on this
/// desktop, or it has nothing to choose files with.
///
/// The chooser is not tied to azmusic's window, because the integrations
/// do not know the window; it opens as a window of its own.
pub async fn choose_file(title: &str, filters: &[Filter]) -> Result<Option<PathBuf>, ChooserError> {
    choose(title, filters, false).await
}

/// Shows the desktop's chooser for a folder and waits for the user, as
/// [`choose_file`] does for a file. The folder is only named: nothing
/// in it is opened here.
pub async fn choose_folder(title: &str) -> Result<Option<PathBuf>, ChooserError> {
    choose(title, &[], true).await
}

async fn choose(
    title: &str,
    filters: &[Filter],
    folder: bool,
) -> Result<Option<PathBuf>, ChooserError> {
    let connection = Connection::session()
        .await
        .map_err(|error| failed(&error))?;
    let unique_name = connection
        .unique_name()
        .ok_or_else(|| ChooserError("the session bus gave no name".into()))?
        .to_string();
    let token = format!(
        "azmusic_{}_{}",
        std::process::id(),
        REQUESTS.fetch_add(1, Ordering::Relaxed)
    );
    let expected = request_path(&unique_name, &token);
    // Listening starts before the request is made, so an answer that
    // comes at once is not missed.
    let mut response = listen(&connection, &expected).await?;

    let mut options: HashMap<&str, Variant<'_>> = HashMap::new();
    options.insert("handle_token", Variant::from(token.as_str()));
    options.insert("modal", Variant::from(true));
    if folder {
        options.insert("directory", Variant::from(true));
    }
    if !filters.is_empty() {
        // Each kind is a name and its patterns; the 0 marks a pattern as
        // a glob rather than a media type.
        let filters: Vec<(String, Vec<(u32, String)>)> = filters
            .iter()
            .map(|filter| {
                let globs = filter.globs.iter().map(|glob| (0, glob.clone())).collect();
                (filter.name.clone(), globs)
            })
            .collect();
        options.insert("filters", Variant::from(filters));
    }
    // The first argument is the window the chooser belongs to.
    let request = ("", title, options);
    let call = connection.call_method(
        Some(SERVICE),
        PORTAL_PATH,
        Some(CHOOSER_INTERFACE),
        "OpenFile",
        &request,
    );
    let reply = match tokio::time::timeout(ANSWER_TIMEOUT, call).await {
        Ok(Ok(reply)) => reply,
        Ok(Err(error)) => return Err(failed(&error)),
        Err(_) => {
            return Err(ChooserError(format!(
                "the desktop did not answer within {} seconds",
                ANSWER_TIMEOUT.as_secs()
            )));
        }
    };
    let handle: OwnedObjectPath = reply.body().deserialize().map_err(|error| failed(&error))?;
    // A portal older than the scheme above answers somewhere else.
    if handle.as_str() != expected {
        response = listen(&connection, handle.as_str()).await?;
    }

    let Some(signal) = next_signal(&mut response).await else {
        return Err(ChooserError(
            "the desktop went away while the file was being chosen".into(),
        ));
    };
    let (outcome, mut results): (u32, HashMap<String, OwnedVariant>) = signal
        .body()
        .deserialize()
        .map_err(|error| failed(&error))?;
    // 0 is a choice; 1 is the user closing the chooser; anything else is
    // the chooser ending some other way.
    match outcome {
        0 => {}
        1 => return Ok(None),
        other => {
            return Err(ChooserError(format!(
                "the file chooser ended without an answer (code {other})"
            )));
        }
    }
    let uris: Vec<String> = results
        .remove("uris")
        .and_then(|uris| Vec::<String>::try_from(uris).ok())
        .unwrap_or_default();
    match uris.first().and_then(|uri| local_file(uri)) {
        Some(file) => Ok(Some(file)),
        None => Err(ChooserError(
            "the file chooser gave something that is not a local file".into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_is_listened_for_where_the_portal_will_give_it() {
        assert_eq!(
            request_path(":1.234", "azmusic_7_0"),
            "/org/freedesktop/portal/desktop/request/1_234/azmusic_7_0"
        );
    }

    #[test]
    fn only_a_local_file_is_taken() {
        assert_eq!(
            local_file("file:///home/nadia/My%20Files/.cookies.txt"),
            Some(PathBuf::from("/home/nadia/My Files/.cookies.txt"))
        );
        assert_eq!(local_file("https://example.com/cookies.txt"), None);
        assert_eq!(local_file("smb://server/share/cookies.txt"), None);
        assert_eq!(local_file("not an address"), None);
    }

    #[test]
    fn a_kind_of_file_is_a_name_and_its_patterns() {
        let filter = Filter::new("Cookies files", &["*.txt"]);
        assert_eq!(filter.name, "Cookies files");
        assert_eq!(filter.globs, ["*.txt"]);
    }
}
