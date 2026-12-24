// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The AppImage updating itself.
//!
//! An AppImage is one file the user downloaded, and nothing on the system
//! updates it. So azmusic looks at its own releases on GitHub, and when the
//! user asks, fetches the newer AppImage and puts it where the old one was.
//! A packaged azmusic is updated by the system's package manager, and this
//! module then says [`UpdateState::Unsupported`] and never does anything.
//!
//! Like every integration this is a client of the App API. It tells the
//! core how far it has got ([`Command::SetUpdateState`]) and does what the
//! core says was asked for: [`Event::UpdateCheckRequested`],
//! [`Event::UpdateInstallRequested`] and [`Event::RestartRequested`].
//!
//! What it promises:
//!
//! - **Nothing is fetched without being asked.** Looking for a version is
//!   one request to GitHub, a little after start-up if the setting allows
//!   and whenever the user asks. The AppImage itself is only downloaded on
//!   [`Event::UpdateInstallRequested`].
//! - **Requests carry nothing personal**: no token, no cookie, and a
//!   `User-Agent` of `azmusic/<version>`.
//! - **Only GitHub is talked to, only over HTTPS**, redirects included.
//! - **The old file is replaced in one step or not at all.** The download
//!   goes to a file beside the AppImage, is checked, and is then renamed
//!   over it. The running azmusic keeps the old file open, so it carries
//!   on until it is restarted.
//!
//! What the check of a download proves, and what it does not: its size is
//! compared with what GitHub's API says and its SHA-256 with the release's
//! `SHA256SUMS` file. Both come from the same release as the AppImage, so
//! they catch a download that was cut short or damaged, and nothing else.
//! Someone able to publish a release could publish matching checksums.
//!
//! So a release is signed as well (decision record 10): `SHA256SUMS.sig`
//! is a signature of `SHA256SUMS` by a key whose public half is built into
//! azmusic ([`signature`]). A build with a key in it installs nothing the
//! key has not signed, and only an AppImage named for the very version the
//! release claims, so that an old signed release cannot be offered again
//! under a newer number. **A build with no key in it** (every build until
//! the project's owner has made the key) asks for no signature and trusts
//! HTTPS to GitHub and the project's account there.
//!
//! Which versions are offered: the newest release that is not marked as a
//! pre-release (GitHub's "latest"), when it is newer than this build by
//! semantic-version order. A build of an alpha or of `main` is therefore
//! offered the next stable release and never another pre-release.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use azmusic_core::{App, Command, Event, UpdateState};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio::runtime::Handle;
use tokio::sync::broadcast::{self, error::RecvError};
use url::Url;

mod signature;

use signature::Keys;

/// Set to anything but `0` or nothing, azmusic does not update itself even
/// when it is an AppImage. For packagers who ship the AppImage some other
/// way, and for tests.
pub const NO_UPDATE_ENV: &str = "AZMUSIC_NO_UPDATE";

/// Where GitHub says which release is the latest.
const LATEST_RELEASE: &str = "https://api.github.com/repos/Azalea224/azmusic/releases/latest";

/// The page that lists the releases, for when a release does not say where
/// its own page is.
const RELEASES_PAGE: &str = "https://github.com/Azalea224/azmusic/releases";

/// The file of checksums every release carries.
const CHECKSUMS: &str = "SHA256SUMS";

/// How long after start-up the automatic look happens, so it never
/// competes with start-up for the network.
const START_DELAY: Duration = Duration::from_secs(30);

/// The largest AppImage that will be downloaded. A real one is around a
/// fifth of this.
const MAX_APPIMAGE: u64 = 500 * 1024 * 1024;

/// The largest answer read into memory: the release's description and the
/// checksum file are both far smaller.
const MAX_ANSWER: usize = 2 * 1024 * 1024;

/// How many redirects a download may go through.
const MAX_REDIRECTS: usize = 5;

/// What every ELF program, an AppImage included, starts with.
const ELF_MAGIC: &[u8] = b"\x7fELF";

/// A handle on the updater, for the binary to ask afterwards whether the
/// application closed in order to start again.
#[derive(Debug, Clone)]
pub struct Updater {
    restart: Arc<AtomicBool>,
    supported: bool,
}

impl Updater {
    /// Whether this azmusic is an AppImage that can update itself.
    pub fn supported(&self) -> bool {
        self.supported
    }

    /// Whether the user asked for a restart. When this is true once the
    /// interface has closed, call [`restart`].
    pub fn restart_requested(&self) -> bool {
        self.restart.load(Ordering::SeqCst)
    }
}

/// Starts the updater on `runtime` and returns at once.
///
/// When this azmusic is not an AppImage it can replace (see
/// [`NO_UPDATE_ENV`] too), nothing is started: the core keeps saying
/// [`UpdateState::Unsupported`] and no request is ever made.
pub fn spawn(runtime: &Handle, app: App) -> Updater {
    let appimage = match running_appimage() {
        Ok(path) => Some(path),
        Err(reason) => {
            tracing::debug!(reason, "this azmusic does not update itself");
            None
        }
    };
    let current = match Version::parse(env!("CARGO_PKG_VERSION")) {
        Ok(version) => version,
        // Cargo refuses a version that is not one, so this cannot happen.
        Err(_) => Version::new(0, 0, 0),
    };
    spawn_with(
        runtime,
        app,
        Setup {
            appimage,
            source: Source::github(),
            current,
            arch: std::env::consts::ARCH.to_owned(),
            start_delay: START_DELAY,
            keys: Keys::built_in(),
        },
    )
}

/// Everything the updater takes from its surroundings, so a test can give
/// it others.
#[derive(Debug)]
struct Setup {
    /// The AppImage to replace, or `None` when there is none.
    appimage: Option<PathBuf>,
    source: Source,
    /// The version that is running.
    current: Version,
    /// The processor, as release assets name it.
    arch: String,
    start_delay: Duration,
    /// The keys a release has to be signed with, if any.
    keys: Keys,
}

fn spawn_with(runtime: &Handle, app: App, setup: Setup) -> Updater {
    let restart = Arc::new(AtomicBool::new(false));
    let updater = Updater {
        restart: restart.clone(),
        supported: setup.appimage.is_some(),
    };
    let Some(appimage) = setup.appimage else {
        return updater;
    };
    let client = match setup.source.client() {
        Ok(client) => client,
        Err(error) => {
            // No TLS on this system, say. Without a client there is
            // nothing to offer.
            tracing::warn!(%error, "the updater could not be set up");
            return Updater {
                restart,
                supported: false,
            };
        }
    };
    // Subscribed here, not in the task, so nothing asked for straight
    // after this returns is missed.
    let events = app.subscribe();
    let task = Task {
        app,
        client,
        source: setup.source,
        current: setup.current,
        arch: setup.arch,
        appimage,
        keys: setup.keys,
        found: None,
        restart,
    };
    runtime.spawn(task.run(events, setup.start_delay));
    updater
}

/// The updater at work.
struct Task {
    app: App,
    client: reqwest::Client,
    source: Source,
    current: Version,
    arch: String,
    appimage: PathBuf,
    keys: Keys,
    /// The newer release the last look found.
    found: Option<Found>,
    restart: Arc<AtomicBool>,
}

impl Task {
    async fn run(mut self, mut events: broadcast::Receiver<Event>, start_delay: Duration) {
        // Nothing of this process's own is being written yet.
        let appimage = self.appimage.clone();
        let _ = tokio::task::spawn_blocking(move || remove_stale_partials(&appimage)).await;
        self.report(UpdateState::Idle { checked: false }).await;
        let first_look = tokio::time::sleep(start_delay);
        tokio::pin!(first_look);
        let mut looked = false;
        loop {
            tokio::select! {
                () = &mut first_look, if !looked => {
                    looked = true;
                    // Read now and not at start-up: the user may have
                    // switched it off in the meantime. And a look the
                    // user asked for already is not repeated.
                    let wanted = self.app.settings().general.check_for_updates;
                    if wanted && self.app.update() == (UpdateState::Idle { checked: false }) {
                        self.check(Asked::Automatically).await;
                    }
                }
                event = events.recv() => match event {
                    Ok(Event::UpdateCheckRequested) => self.check(Asked::ByTheUser).await,
                    Ok(Event::UpdateInstallRequested) => self.install().await,
                    Ok(Event::RestartRequested) => self.restart.store(true, Ordering::SeqCst),
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                },
            }
        }
    }

    async fn report(&self, state: UpdateState) {
        if let Err(error) = self.app.dispatch(Command::SetUpdateState(state)).await {
            tracing::debug!(%error, "could not tell the core about the update");
        }
    }

    /// Looks for a newer release.
    async fn check(&mut self, asked: Asked) {
        // A version already in place stays the news until the restart.
        if matches!(self.app.update(), UpdateState::Ready { .. }) {
            return;
        }
        self.report(UpdateState::Checking).await;
        let looked = look(&self.client, &self.source, &self.current, &self.arch)
            .await
            .and_then(|found| match found {
                // Said now, not when the user presses Update: a release
                // with no signature, or not named for its version, is not
                // one to offer. Whose the signature is can only be said
                // once it is fetched, which is when the user asks.
                Some(found) => signed(found, &self.keys).map(Some),
                None => Ok(None),
            });
        let state = match looked {
            Ok(Some(found)) => {
                tracing::info!(version = %found.version, "a newer azmusic is out");
                let state = UpdateState::Available {
                    version: found.version.clone(),
                    notes_url: found.notes_url.clone(),
                };
                self.found = Some(found);
                state
            }
            Ok(None) => {
                self.found = None;
                UpdateState::Idle { checked: true }
            }
            Err(failure) => {
                self.found = None;
                match asked {
                    Asked::ByTheUser => {
                        tracing::warn!(detail = failure.detail(), "looking for an update failed");
                        UpdateState::Failed(failure.to_string())
                    }
                    // Nobody asked, so nobody is told: being offline at
                    // start-up is not news.
                    Asked::Automatically => {
                        tracing::debug!(
                            detail = failure.detail(),
                            "the look for an update at start-up failed"
                        );
                        UpdateState::Idle { checked: false }
                    }
                }
            }
        };
        self.report(state).await;
    }

    /// Fetches the release the last look found and puts it in place.
    async fn install(&mut self) {
        let found = match (&self.found, self.app.update()) {
            (Some(found), UpdateState::Available { version, .. }) if version == found.version => {
                found.clone()
            }
            _ => {
                tracing::debug!("asked to update with no newer version at hand; ignored");
                return;
            }
        };
        let version = found.version.clone();
        self.report(UpdateState::Downloading {
            version: version.clone(),
            progress: 0.0,
        })
        .await;
        let outcome = download_and_replace(
            &self.client,
            &self.source,
            &found,
            &self.appimage,
            &self.keys,
            Some(&self.app),
        )
        .await;
        match outcome {
            Ok(()) => {
                tracing::info!(%version, "the newer azmusic is in place; it runs from the next start");
                self.found = None;
                self.report(UpdateState::Ready { version }).await;
            }
            Err(failure) => {
                tracing::warn!(detail = failure.detail(), "updating failed");
                self.found = None;
                self.report(UpdateState::Failed(failure.to_string())).await;
            }
        }
    }
}

/// Who wanted a look for a newer version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    /// The user, who is told when it fails.
    ByTheUser,
    /// Nobody: the look at start-up, which fails quietly.
    Automatically,
}

/// Why looking or updating failed. What it prints is for the user, and
/// names no file and no address.
#[derive(Debug, thiserror::Error)]
enum Failure {
    #[error("GitHub could not be reached. Check the connection and try again.")]
    Unreachable(String),
    #[error("GitHub is turning requests from this address away for now. Try again in an hour.")]
    TurnedAway,
    #[error("GitHub answered with an error ({0}). Try again later.")]
    Status(u16),
    #[error("GitHub's answer about the latest release could not be read.")]
    Unreadable(String),
    #[error("Version {version} has no AppImage for this processor ({arch}).")]
    NoAppImage { version: String, arch: String },
    #[error("Version {0} has no list of checksums, so a download of it could not be checked.")]
    NoChecksums(String),
    #[error("The release's list of checksums does not cover its AppImage. Nothing was changed.")]
    NotInChecksums,
    #[error("The release points somewhere azmusic does not download from. Nothing was changed.")]
    Elsewhere,
    #[error("The release's AppImage has an implausible size. Nothing was changed.")]
    Size,
    #[error("The download was incomplete. Nothing was changed; try again.")]
    Incomplete,
    #[error("The download did not match the release's checksum. Nothing was changed; try again.")]
    Checksum,
    #[error("What was downloaded is not an AppImage. Nothing was changed.")]
    NotAnAppImage,
    #[error(
        "Version {0} is not signed, and this azmusic installs only signed releases. Nothing was changed."
    )]
    NoSignature(String),
    #[error("The release's signature is not azmusic's. Nothing was changed.")]
    Signature,
    #[error("The release's AppImage is named for another version. Nothing was changed.")]
    NotThisVersion,
    #[error(
        "The release's list of checksums is not what this version's should be. Nothing was changed."
    )]
    OddList,
    #[error(
        "Version {0} is a pre-release, and this azmusic installs only full releases. Nothing was changed."
    )]
    PreRelease(String),
    #[error("The new version could not be written beside the AppImage ({0}). Nothing was changed.")]
    File(io::ErrorKind),
}

impl Failure {
    /// More than the user is told, for the log.
    fn detail(&self) -> String {
        match self {
            Self::Unreachable(detail) | Self::Unreadable(detail) => detail.clone(),
            other => other.to_string(),
        }
    }
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Self::File(error.kind())
    }
}

/// Where releases are read from. There is one: GitHub. Tests have a
/// second, a listener on this machine, which a release build has no way
/// to choose.
#[derive(Debug, Clone)]
struct Source {
    /// The address that answers with the latest release.
    latest: String,
    #[cfg(test)]
    local: bool,
}

impl Source {
    fn github() -> Self {
        Self {
            latest: LATEST_RELEASE.to_owned(),
            #[cfg(test)]
            local: false,
        }
    }

    /// Whether a request may go to `url`: GitHub, or where GitHub keeps
    /// release files, over HTTPS.
    fn allows(&self, url: &Url) -> bool {
        #[cfg(test)]
        if self.local {
            return url.scheme() == "http" && url.host_str() == Some("127.0.0.1");
        }
        let Some(host) = url.host_str() else {
            return false;
        };
        url.scheme() == "https"
            && (host == "github.com"
                || host == "api.github.com"
                || host.ends_with(".githubusercontent.com"))
    }

    fn client(&self) -> reqwest::Result<reqwest::Client> {
        let source = self.clone();
        let redirects = reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() > MAX_REDIRECTS {
                attempt.error("too many redirects")
            } else if source.allows(attempt.url()) {
                attempt.follow()
            } else {
                attempt.error("redirected somewhere that is not GitHub")
            }
        });
        let builder = reqwest::Client::builder()
            .user_agent(concat!("azmusic/", env!("CARGO_PKG_VERSION")))
            .redirect(redirects)
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(30));
        #[cfg(test)]
        let builder = builder.https_only(!self.local).no_proxy();
        #[cfg(not(test))]
        let builder = builder.https_only(true);
        builder.build()
    }

    /// Asks for `address`, refusing one that is not GitHub's.
    async fn get(
        &self,
        client: &reqwest::Client,
        address: &str,
    ) -> Result<reqwest::Response, Failure> {
        let url = Url::parse(address).map_err(|_| Failure::Elsewhere)?;
        if !self.allows(&url) {
            return Err(Failure::Elsewhere);
        }
        client
            .get(url)
            .header("Accept", "application/vnd.github+json, */*;q=0.5")
            .send()
            .await
            .map_err(|error| Failure::Unreachable(error.to_string()))
    }
}

/// A release, as GitHub's API describes one. Only what is used.
#[derive(Debug, Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    assets: Vec<Asset>,
}

/// A file of a release.
#[derive(Debug, Deserialize)]
struct Asset {
    name: String,
    size: u64,
    browser_download_url: String,
    /// `sha256:<hex>`. Newer releases have it; it is checked as well when
    /// it is there.
    #[serde(default)]
    digest: Option<String>,
}

/// A newer release and where its files are.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Found {
    /// The version, without a leading `v`.
    version: String,
    notes_url: String,
    /// The AppImage's file name, which is how `SHA256SUMS` names it.
    name: String,
    appimage_url: String,
    size: u64,
    /// The SHA-256 GitHub itself gives for the file, when it gives one.
    digest: Option<String>,
    checksums_url: String,
    /// Where the signature of the checksums is, when the release has one.
    signature_url: Option<String>,
    /// Whether the AppImage is called exactly what this version's is.
    /// Only a signed release is held to it: see [`signed`].
    exact_name: bool,
}

/// The version a release's tag names: `v1.2.3` or `1.2.3`.
fn version_of_tag(tag: &str) -> Option<Version> {
    Version::parse(tag.strip_prefix('v').unwrap_or(tag)).ok()
}

/// Whether `offered` should replace `current`. Semantic-version order: a
/// pre-release is older than the release it leads up to, and build
/// metadata does not count.
fn is_newer(offered: &Version, current: &Version) -> bool {
    offered.cmp_precedence(current) == std::cmp::Ordering::Greater
}

/// What a release offers a build of version `current` on `arch`: `None`
/// when it is no newer.
fn offer(release: &Release, current: &Version, arch: &str) -> Result<Option<Found>, Failure> {
    let Some(version) = version_of_tag(&release.tag_name) else {
        return Err(Failure::Unreadable(format!(
            "the latest release's tag is not a version: {:?}",
            release.tag_name
        )));
    };
    if !is_newer(&version, current) {
        return Ok(None);
    }
    let version = version.to_string();
    let ending = format!("-{arch}.AppImage");
    let appimage = release
        .assets
        .iter()
        .find(|asset| asset.name.starts_with("azmusic-") && asset.name.ends_with(&ending))
        .ok_or_else(|| Failure::NoAppImage {
            version: version.clone(),
            arch: arch.to_owned(),
        })?;
    let checksums = release
        .assets
        .iter()
        .find(|asset| asset.name == CHECKSUMS)
        .ok_or_else(|| Failure::NoChecksums(version.clone()))?;
    let signature_url = release
        .assets
        .iter()
        .find(|asset| asset.name == signature::SIGNATURE)
        .map(|asset| asset.browser_download_url.clone());
    let exact_name = appimage.name == format!("azmusic-{version}-{arch}.AppImage");
    // The address is shown to the user and opened in their browser, so
    // one that is not GitHub's is not passed on.
    let notes_url = match Url::parse(&release.html_url) {
        Ok(url) if url.scheme() == "https" && url.host_str() == Some("github.com") => {
            release.html_url.clone()
        }
        _ => RELEASES_PAGE.to_owned(),
    };
    Ok(Some(Found {
        version,
        notes_url,
        name: appimage.name.clone(),
        appimage_url: appimage.browser_download_url.clone(),
        size: appimage.size,
        digest: appimage
            .digest
            .as_deref()
            .and_then(|digest| digest.strip_prefix("sha256:"))
            .map(str::to_ascii_lowercase),
        checksums_url: checksums.browser_download_url.clone(),
        signature_url,
        exact_name,
    }))
}

/// `found`, if this build may install it: with keys built in, only a
/// release that carries a signature and whose AppImage is named for the
/// version the release claims.
///
/// The name matters because the signature covers the list of checksums
/// and nothing else. The list names `azmusic-<version>-<arch>.AppImage`,
/// so a list signed for 1.0.0 can only ever vouch for a file of that
/// name. Without this check an old, signed release could be published
/// again under a newer tag and be taken as an update.
///
/// A pre-release is refused too. GitHub's "latest" leaves them out, so
/// one that arrives here was put there by somebody; and a signature has
/// no end, so every alpha ever signed would otherwise stay something
/// that whoever holds the account could hand to everyone.
fn signed(found: Found, keys: &Keys) -> Result<Found, Failure> {
    if !keys.required() {
        return Ok(found);
    }
    if Version::parse(&found.version).map_or(true, |version| !version.pre.is_empty()) {
        return Err(Failure::PreRelease(found.version));
    }
    if found.signature_url.is_none() {
        return Err(Failure::NoSignature(found.version));
    }
    if !found.exact_name {
        return Err(Failure::NotThisVersion);
    }
    Ok(found)
}

/// The SHA-256 a `SHA256SUMS` file gives for the file called `name`, in
/// lower case.
fn checksum_for(checksums: &str, name: &str) -> Option<String> {
    checksums.lines().find_map(|line| {
        let (sum, file) = line.split_once(char::is_whitespace)?;
        // `sha256sum` puts a `*` before the name of a file read as binary.
        let file = file.trim_start();
        let file = file.strip_prefix('*').unwrap_or(file);
        let is_sum = sum.len() == 64 && sum.bytes().all(|byte| byte.is_ascii_hexdigit());
        (is_sum && file == name).then(|| sum.to_ascii_lowercase())
    })
}

/// Asks GitHub for the latest release and says what it offers.
async fn look(
    client: &reqwest::Client,
    source: &Source,
    current: &Version,
    arch: &str,
) -> Result<Option<Found>, Failure> {
    let response = source.get(client, &source.latest).await?;
    match response.status().as_u16() {
        200 => {}
        // No release has been published, which is also what a private
        // repository answers. Either way there is nothing newer to have.
        404 => {
            tracing::debug!("GitHub lists no release of azmusic");
            return Ok(None);
        }
        403 | 429 => return Err(Failure::TurnedAway),
        other => return Err(Failure::Status(other)),
    }
    let body = read_all(response, MAX_ANSWER).await?;
    let release: Release =
        serde_json::from_slice(&body).map_err(|error| Failure::Unreadable(error.to_string()))?;
    offer(&release, current, arch)
}

/// Reads an answer into memory, giving up past `limit` bytes.
async fn read_all(mut response: reqwest::Response, limit: usize) -> Result<Vec<u8>, Failure> {
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| Failure::Unreachable(error.to_string()))?
    {
        if body.len() + chunk.len() > limit {
            return Err(Failure::Unreadable("the answer is too long".to_owned()));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// A file being written that is removed again unless it is kept.
struct Partial {
    path: PathBuf,
    keep: bool,
}

impl Drop for Partial {
    fn drop(&mut self) {
        if !self.keep {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Where the download is kept until it has been checked: beside the
/// AppImage, so the rename that follows stays on one filesystem and
/// happens in one step.
fn partial_path(appimage: &Path) -> PathBuf {
    let mut name = OsString::from(".");
    name.push(appimage.file_name().unwrap_or(OsStr::new("azmusic")));
    name.push(format!(".{}.part", process::id()));
    appimage.with_file_name(name)
}

/// Removes what an update that never finished left beside the AppImage:
/// a download cut short by quitting, a crash or a power cut is a hidden
/// file of some hundred megabytes that nothing else would ever take away.
/// A file another running azmusic is still writing is left alone.
fn remove_stale_partials(appimage: &Path) {
    let (Some(folder), Some(name)) = (appimage.parent(), appimage.file_name()) else {
        return;
    };
    let mut start = Vec::from(&b"."[..]);
    start.extend_from_slice(name.as_bytes());
    start.push(b'.');
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let file = entry.file_name();
        // `.<name>.<process id>.part`, as `partial_path` names it.
        let writer = file
            .as_bytes()
            .strip_prefix(start.as_slice())
            .and_then(|rest| rest.strip_suffix(b".part"))
            .and_then(|id| std::str::from_utf8(id).ok())
            .and_then(|id| id.parse::<u32>().ok());
        let Some(writer) = writer else {
            continue;
        };
        let still_written =
            writer != process::id() && Path::new("/proc").join(writer.to_string()).exists();
        if still_written || !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        match std::fs::remove_file(entry.path()) {
            Ok(()) => {
                tracing::info!(file = %entry.path().display(), "removed an update that was never finished")
            }
            Err(error) => tracing::debug!(%error, "could not remove an unfinished update"),
        }
    }
}

/// Downloads the AppImage of `found`, checks it and renames it over
/// `appimage`, telling `listener` how far the download has got. On any
/// failure `appimage` is as it was and nothing is left beside it.
async fn download_and_replace(
    client: &reqwest::Client,
    source: &Source,
    found: &Found,
    appimage: &Path,
    keys: &Keys,
    listener: Option<&App>,
) -> Result<(), Failure> {
    if found.size < ELF_MAGIC.len() as u64 || found.size > MAX_APPIMAGE {
        return Err(Failure::Size);
    }

    let response = source.get(client, &found.checksums_url).await?;
    if !response.status().is_success() {
        return Err(Failure::Status(response.status().as_u16()));
    }
    let checksums = read_all(response, MAX_ANSWER).await?;
    if keys.required() {
        // Before a byte of the AppImage is asked for: the list is only
        // believed once the project's key says it is the project's.
        if !found.exact_name {
            return Err(Failure::NotThisVersion);
        }
        let Some(address) = found.signature_url.as_deref() else {
            return Err(Failure::NoSignature(found.version.clone()));
        };
        let response = source.get(client, address).await?;
        if !response.status().is_success() {
            return Err(Failure::Status(response.status().as_u16()));
        }
        let signatures = match read_all(response, signature::MAX_SIGNATURE).await {
            // A signature file too long to be one is not azmusic's.
            Err(Failure::Unreadable(_)) => return Err(Failure::Signature),
            other => other?,
        };
        if !keys.verify(&checksums, &String::from_utf8_lossy(&signatures)) {
            return Err(Failure::Signature);
        }
    }
    let expected = if keys.required() {
        // The bytes the signature was checked over, read the strict way.
        signature::checksum_in_signed(&checksums, &found.name, &found.version)
            .ok_or(Failure::OddList)?
    } else {
        checksum_for(&String::from_utf8_lossy(&checksums), &found.name)
            .ok_or(Failure::NotInChecksums)?
    };
    if found
        .digest
        .as_ref()
        .is_some_and(|digest| *digest != expected)
    {
        // GitHub and the release's own list disagree about the file.
        return Err(Failure::Checksum);
    }

    let mut response = source.get(client, &found.appimage_url).await?;
    if !response.status().is_success() {
        return Err(Failure::Status(response.status().as_u16()));
    }

    let mut partial = Partial {
        path: partial_path(appimage),
        keep: false,
    };
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&partial.path)
        .await?;
    let mut hasher = Sha256::new();
    let mut start = Vec::with_capacity(ELF_MAGIC.len());
    let mut received: u64 = 0;
    let mut reported = 0.0_f32;
    while let Some(chunk) = response.chunk().await.map_err(|error| {
        tracing::debug!(%error, "the download stopped part of the way");
        Failure::Incomplete
    })? {
        received += chunk.len() as u64;
        if received > found.size {
            return Err(Failure::Size);
        }
        if start.len() < ELF_MAGIC.len() {
            let wanted = ELF_MAGIC.len() - start.len();
            start.extend_from_slice(&chunk[..wanted.min(chunk.len())]);
        }
        hasher.update(&chunk);
        file.write_all(&chunk).await?;
        // Every hundredth is often enough for a progress bar.
        let fraction = received as f32 / found.size as f32;
        if fraction - reported >= 0.01 {
            reported = fraction;
            if let Some(app) = listener {
                let state = UpdateState::Downloading {
                    version: found.version.clone(),
                    progress: fraction.min(1.0),
                };
                let _ = app.dispatch(Command::SetUpdateState(state)).await;
            }
        }
    }
    if received != found.size {
        return Err(Failure::Incomplete);
    }
    if hex(&hasher.finalize()) != expected {
        return Err(Failure::Checksum);
    }
    if start != ELF_MAGIC {
        return Err(Failure::NotAnAppImage);
    }
    file.flush().await?;
    file.sync_all().await?;
    drop(file);

    // As the old file was, and runnable whatever it was.
    let old_mode = std::fs::metadata(appimage)?.permissions().mode() & 0o777;
    std::fs::set_permissions(
        &partial.path,
        std::fs::Permissions::from_mode(old_mode | 0o755),
    )?;
    // The running azmusic has the old file open and keeps it; the name
    // now leads to the new one.
    std::fs::rename(&partial.path, appimage)?;
    partial.keep = true;
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        })
}

/// The AppImage this process runs from, when it is one this user can
/// replace. The error says why not, for the log.
fn running_appimage() -> Result<PathBuf, &'static str> {
    let opted_out = std::env::var_os(NO_UPDATE_ENV);
    let exe = std::env::current_exe().ok();
    let appimage = appimage_from(
        opted_out.as_deref(),
        std::env::var_os("APPIMAGE").as_deref(),
        std::env::var_os("APPDIR").as_deref(),
        exe.as_deref(),
    )?;
    if !replaceable(&appimage) {
        return Err("the AppImage or its folder cannot be written by this user");
    }
    Ok(appimage)
}

/// The AppImage the program at `exe` was started from, going by what the
/// AppImage runtime put in the environment.
///
/// `APPIMAGE` alone proves nothing: a program started from inside some
/// other AppImage (a terminal, say) inherits that one's variables. So the
/// running program must also be inside the mounted image, `APPDIR`.
fn appimage_from(
    opted_out: Option<&OsStr>,
    appimage: Option<&OsStr>,
    appdir: Option<&OsStr>,
    exe: Option<&Path>,
) -> Result<PathBuf, &'static str> {
    if opted_out.is_some_and(|value| !value.is_empty() && value != "0") {
        return Err("switched off through the environment");
    }
    let appimage = appimage
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .ok_or("it is not an AppImage")?;
    let appdir = appdir
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .ok_or("it is not an AppImage")?;
    if !appimage.is_absolute() {
        return Err("the AppImage's path is not absolute");
    }
    if !appimage.is_file() {
        return Err("the AppImage it names is not a file");
    }
    let exe = exe.ok_or("the running program's path is not known")?;
    let inside = match (exe.canonicalize(), appdir.canonicalize()) {
        (Ok(exe), Ok(appdir)) => exe.starts_with(appdir),
        _ => false,
    };
    if !inside {
        return Err("the AppImage in the environment is some other program's");
    }
    Ok(appimage)
}

/// Whether this user can put another file in the AppImage's place: the
/// file is theirs and they may write it, and a file can be made in its
/// folder (which is tried, since nothing else answers for every kind of
/// filesystem).
fn replaceable(appimage: &Path) -> bool {
    let (Ok(file), Ok(me)) = (std::fs::metadata(appimage), std::fs::metadata("/proc/self")) else {
        return false;
    };
    if file.uid() != me.uid() || file.permissions().mode() & 0o200 == 0 {
        return false;
    }
    let probe = partial_path(appimage).with_extension("probe");
    let made = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .is_ok();
    if made {
        let _ = std::fs::remove_file(&probe);
    }
    made
}

/// Replaces this process with the AppImage, which by now is the new
/// version. Call it after the interface has closed and the settings are
/// saved. It returns only when the AppImage could not be started, with the
/// reason.
///
/// The process keeps its id, so whatever started azmusic (a launcher, a
/// terminal, a systemd scope) sees one application carry on. Every
/// descriptor azmusic opened is closed by the kernel as the new program
/// starts (Rust and zbus open them close-on-exec), the session-bus
/// connection among them, so the bus has given up this process's names
/// long before the new azmusic has started and asks for them.
///
/// The new program gets this one's environment less what the old
/// AppImage's runtime added (see [`restart_command`]), and this one's
/// switches (`--demo`, `--new-instance`) but not a link it was started
/// with, which would otherwise be opened a second time.
pub fn restart() -> io::Error {
    let exe = std::env::current_exe().ok();
    let appdir = std::env::var_os("APPDIR");
    let appimage = match appimage_from(
        None,
        std::env::var_os("APPIMAGE").as_deref(),
        appdir.as_deref(),
        exe.as_deref(),
    ) {
        Ok(appimage) => appimage,
        Err(reason) => return io::Error::other(reason),
    };
    let appdir = appdir.unwrap_or_default();
    tracing::info!("starting the new version");
    restart_command(
        &appimage,
        &appdir,
        std::env::args_os().skip(1),
        std::env::vars_os(),
    )
    .exec()
}

/// The command that starts `appimage` afresh from a process the AppImage
/// mounted at `appdir` started.
///
/// The environment is this process's, minus what the old AppImage put
/// there, because the old mount goes away:
///
/// - `APPIMAGE`, `APPDIR`, `ARGV0` and `OWD`, which the AppImage runtime
///   sets and the new runtime sets again;
/// - in every other variable, each entry of a `:`-separated list that
///   points into `appdir`, and the variable itself when nothing is left.
///   That covers whatever an `AppRun` script or hook exported
///   (`LD_LIBRARY_PATH`, `QT_PLUGIN_PATH`, `QML2_IMPORT_PATH`, `PATH`
///   and the like) without a list of names that would go stale with the
///   packaging tools.
///
/// Starting from an empty environment was the other choice and was not
/// taken: the display, the session bus, the locale and the user's own
/// switches (`AZMUSIC_*`, `QT_*`) all have to reach the new process.
fn restart_command(
    appimage: &Path,
    appdir: &OsStr,
    args: impl IntoIterator<Item = OsString>,
    env: impl IntoIterator<Item = (OsString, OsString)>,
) -> process::Command {
    let mut command = process::Command::new(appimage);
    command.args(
        args.into_iter()
            .filter(|arg| arg.as_bytes().starts_with(b"-")),
    );
    command.env_clear();
    for (name, value) in env {
        if ["APPIMAGE", "APPDIR", "ARGV0", "OWD"]
            .iter()
            .any(|runtime| name == *runtime)
        {
            continue;
        }
        if let Some(value) = without_entries_under(&value, appdir) {
            command.env(name, value);
        }
    }
    command
}

/// `value` without the entries of its `:`-separated list that are `dir`
/// or lie under it. `None` when it had such entries and nothing else.
fn without_entries_under(value: &OsStr, dir: &OsStr) -> Option<OsString> {
    let dir = dir.as_bytes();
    let dir = dir.strip_suffix(b"/").unwrap_or(dir);
    if dir.is_empty() {
        return Some(value.to_owned());
    }
    let under = |entry: &[u8]| {
        entry
            .strip_prefix(dir)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(b"/"))
    };
    let entries: Vec<&[u8]> = value.as_bytes().split(|byte| *byte == b':').collect();
    if !entries.iter().any(|entry| under(entry)) {
        return Some(value.to_owned());
    }
    let kept: Vec<&[u8]> = entries.into_iter().filter(|entry| !under(entry)).collect();
    if kept.is_empty() {
        None
    } else {
        Some(OsString::from_vec(kept.join(&b':')))
    }
}

#[cfg(test)]
mod tests;
