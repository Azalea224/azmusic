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
mod tests {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use azmusic_audio::NullEngine;
    use azmusic_core::Settings;
    use azmusic_provider::Provider;
    use azmusic_provider::testkit::FakeProvider;
    use tokio::io::AsyncReadExt;
    use tokio::net::TcpListener;

    use super::signature::testing::TestKey;
    use super::*;

    /// A release as GitHub's API gives it, cut down to a few fields more
    /// than are read. `{base}` stands for where its files are.
    const RELEASE: &str = r#"{
        "url": "https://api.github.com/repos/Azalea224/azmusic/releases/1",
        "html_url": "https://github.com/Azalea224/azmusic/releases/tag/v0.2.0",
        "id": 1,
        "tag_name": "v0.2.0",
        "name": "azmusic 0.2.0",
        "draft": false,
        "prerelease": false,
        "published_at": "2027-01-10T12:00:00Z",
        "assets": [
            {
                "name": "SHA256SUMS",
                "content_type": "application/octet-stream",
                "state": "uploaded",
                "size": 300,
                "digest": "sha256:0000000000000000000000000000000000000000000000000000000000000000",
                "browser_download_url": "{base}/SHA256SUMS"
            },
            {
                "name": "azmusic-0.2.0-aarch64.AppImage",
                "content_type": "application/octet-stream",
                "state": "uploaded",
                "size": {size},
                "digest": null,
                "browser_download_url": "{base}/azmusic-0.2.0-aarch64.AppImage"
            },
            {
                "name": "azmusic-0.2.0-x86_64.AppImage",
                "content_type": "application/octet-stream",
                "state": "uploaded",
                "size": {size},
                "browser_download_url": "{base}/azmusic-0.2.0-x86_64.AppImage"
            },
            {
                "name": "azmusic-0.2.0-x86_64.AppImage.zsync",
                "size": 1200,
                "browser_download_url": "{base}/azmusic-0.2.0-x86_64.AppImage.zsync"
            },
            {
                "name": "azmusic-0.2.0.cdx.json",
                "size": 5000,
                "browser_download_url": "{base}/azmusic-0.2.0.cdx.json"
            }
        ],
        "body": "What changed."
    }"#;

    const GITHUB_FILES: &str = "https://github.com/Azalea224/azmusic/releases/download/v0.2.0";

    fn release(base: &str, size: usize) -> Release {
        serde_json::from_str(&release_json(base, size)).expect("the fixture is a release")
    }

    fn release_json(base: &str, size: usize) -> String {
        RELEASE
            .replace("{base}", base)
            .replace("{size}", &size.to_string())
    }

    /// The same release with a signature among its files.
    fn signed_release_json(base: &str, size: usize) -> String {
        let signature = format!(
            r#""assets": [
            {{
                "name": "SHA256SUMS.sig",
                "size": 89,
                "browser_download_url": "{base}/SHA256SUMS.sig"
            }},"#
        );
        let json = release_json(base, size);
        assert!(json.contains(r#""assets": ["#));
        json.replacen(r#""assets": ["#, &signature, 1)
    }

    fn version(text: &str) -> Version {
        Version::parse(text).expect("a version")
    }

    /// Something that passes for an AppImage: the ELF magic and filler.
    fn new_appimage() -> Vec<u8> {
        let mut bytes = ELF_MAGIC.to_vec();
        bytes.extend((0..200_000u32).map(|n| (n % 251) as u8));
        bytes
    }

    fn sha256(bytes: &[u8]) -> String {
        hex(&Sha256::digest(bytes))
    }

    fn checksums(appimage: &[u8]) -> String {
        format!(
            "{}  azmusic-0.2.0-aarch64.AppImage\n{}  azmusic-0.2.0-x86_64.AppImage\n{}  azmusic-0.2.0.cdx.json\n",
            "1".repeat(64),
            sha256(appimage),
            "2".repeat(64),
        )
    }

    #[test]
    fn versions_are_compared_as_semantic_versions() {
        let newer = |offered: &str, current: &str| is_newer(&version(offered), &version(current));
        assert!(newer("0.2.0", "0.1.9"));
        assert!(newer("0.10.0", "0.9.0"));
        assert!(newer("1.0.0", "0.99.99"));
        assert!(!newer("0.2.0", "0.2.0"));
        assert!(!newer("0.1.0", "0.2.0"));
        // A pre-release comes before the release it leads up to.
        assert!(newer("0.1.0", "0.1.0-alpha.0"));
        assert!(newer("0.1.0-alpha.1", "0.1.0-alpha.0"));
        assert!(newer("0.1.0-beta.1", "0.1.0-alpha.9"));
        assert!(newer("0.1.0-alpha.10", "0.1.0-alpha.9"));
        assert!(!newer("0.1.0-alpha.0", "0.1.0"));
        assert!(!newer("0.2.0-alpha.0", "0.2.0"));
        // Build metadata says nothing about which is newer.
        assert!(!newer("0.2.0+build.5", "0.2.0"));
        assert!(!newer("0.2.0", "0.2.0+build.5"));
    }

    #[test]
    fn a_tag_is_read_with_or_without_its_v() {
        assert_eq!(version_of_tag("v0.2.0"), Some(version("0.2.0")));
        assert_eq!(version_of_tag("0.2.0"), Some(version("0.2.0")));
        assert_eq!(version_of_tag("v1.0.0-rc.1"), Some(version("1.0.0-rc.1")));
        assert_eq!(version_of_tag("nightly"), None);
        assert_eq!(version_of_tag(""), None);
    }

    #[test]
    fn a_release_offers_the_appimage_for_this_processor() {
        let release = release(GITHUB_FILES, 1234);
        let found = offer(&release, &version("0.1.0-alpha.0"), "x86_64")
            .expect("readable")
            .expect("newer");
        assert_eq!(found.version, "0.2.0");
        assert_eq!(found.name, "azmusic-0.2.0-x86_64.AppImage");
        assert_eq!(
            found.appimage_url,
            format!("{GITHUB_FILES}/azmusic-0.2.0-x86_64.AppImage")
        );
        assert_eq!(found.size, 1234);
        assert_eq!(found.digest, None);
        assert_eq!(found.checksums_url, format!("{GITHUB_FILES}/SHA256SUMS"));
        assert_eq!(
            found.notes_url,
            "https://github.com/Azalea224/azmusic/releases/tag/v0.2.0"
        );

        let found = offer(&release, &version("0.1.0"), "aarch64")
            .expect("readable")
            .expect("newer");
        assert_eq!(found.name, "azmusic-0.2.0-aarch64.AppImage");
    }

    #[test]
    fn a_release_that_is_no_newer_offers_nothing() {
        let release = release(GITHUB_FILES, 1234);
        for current in ["0.2.0", "0.2.1", "0.3.0-alpha.0", "1.0.0"] {
            let offered = offer(&release, &version(current), "x86_64").expect("readable");
            assert_eq!(offered, None, "to {current}");
        }
    }

    #[test]
    fn a_release_missing_what_is_needed_says_so() {
        let current = version("0.1.0");

        let failure =
            offer(&release(GITHUB_FILES, 1), &current, "riscv64").expect_err("no such AppImage");
        assert!(matches!(failure, Failure::NoAppImage { .. }));
        assert_eq!(
            failure.to_string(),
            "Version 0.2.0 has no AppImage for this processor (riscv64)."
        );

        let mut without_sums = release(GITHUB_FILES, 1);
        without_sums.assets.retain(|asset| asset.name != CHECKSUMS);
        let failure = offer(&without_sums, &current, "x86_64").expect_err("no checksums");
        assert!(matches!(failure, Failure::NoChecksums(_)));

        let mut odd_tag = release(GITHUB_FILES, 1);
        odd_tag.tag_name = "nightly".to_owned();
        let failure = offer(&odd_tag, &current, "x86_64").expect_err("not a version");
        assert!(matches!(failure, Failure::Unreadable(_)));
    }

    #[test]
    fn a_notes_page_that_is_not_githubs_is_not_passed_on() {
        let mut release = release(GITHUB_FILES, 1);
        release.html_url = "https://example.org/get-it-here".to_owned();
        let found = offer(&release, &version("0.1.0"), "x86_64")
            .expect("readable")
            .expect("newer");
        assert_eq!(found.notes_url, RELEASES_PAGE);
    }

    #[test]
    fn the_checksum_of_a_file_is_found_by_its_name() {
        let sums = format!(
            "{a}  azmusic-0.2.0-aarch64.AppImage\n{b} *azmusic-0.2.0-x86_64.AppImage\n{c}  azmusic-0.2.0-x86_64.AppImage.zsync\nnot a line\n",
            a = "a".repeat(64),
            b = "B".repeat(64),
            c = "c".repeat(64),
        );
        assert_eq!(
            checksum_for(&sums, "azmusic-0.2.0-aarch64.AppImage"),
            Some("a".repeat(64))
        );
        // The binary marker is not part of the name, and case does not
        // matter in the sum.
        assert_eq!(
            checksum_for(&sums, "azmusic-0.2.0-x86_64.AppImage"),
            Some("b".repeat(64))
        );
        assert_eq!(checksum_for(&sums, "azmusic-0.2.0-riscv64.AppImage"), None);
        // Something too short to be a SHA-256 is not taken for one.
        assert_eq!(
            checksum_for(
                "abc123  azmusic-0.2.0-x86_64.AppImage\n",
                "azmusic-0.2.0-x86_64.AppImage"
            ),
            None
        );
    }

    #[test]
    fn only_github_over_https_is_asked() {
        let source = Source::github();
        let allows = |address: &str| source.allows(&Url::parse(address).expect("an address"));
        assert!(allows(LATEST_RELEASE));
        assert!(allows(
            "https://github.com/Azalea224/azmusic/releases/download/v0.2.0/SHA256SUMS"
        ));
        assert!(allows("https://objects.githubusercontent.com/some/file"));
        assert!(allows(
            "https://release-assets.githubusercontent.com/some/file"
        ));
        assert!(!allows(
            "http://github.com/Azalea224/azmusic/releases/download/v0.2.0/SHA256SUMS"
        ));
        assert!(!allows("https://example.org/azmusic.AppImage"));
        assert!(!allows("https://github.com.example.org/azmusic.AppImage"));
        assert!(!allows("https://notgithubusercontent.com/azmusic.AppImage"));
        assert!(!allows("http://127.0.0.1:8000/azmusic.AppImage"));
        assert!(!allows("file:///tmp/azmusic.AppImage"));
    }

    #[test]
    fn what_an_unfinished_update_left_is_removed() {
        let scratch = Scratch::new("stale");
        let appimage = scratch.old_appimage(0o755);
        let beside = |name: &str| {
            let path = scratch.0.join(name);
            std::fs::write(&path, b"part of a download").expect("written");
        };
        // No process has an id this high, and process 1 is always there.
        beside(".azmusic-0.1.0-x86_64.AppImage.4294967294.part");
        beside(&format!(
            ".azmusic-0.1.0-x86_64.AppImage.{}.part",
            process::id()
        ));
        beside(".azmusic-0.1.0-x86_64.AppImage.1.part");
        // Not this AppImage's, or not named as a download is.
        beside(".another.AppImage.4294967294.part");
        beside(".azmusic-0.1.0-x86_64.AppImage.notes.part");

        remove_stale_partials(&appimage);
        assert_eq!(
            scratch.files(),
            [
                ".another.AppImage.4294967294.part",
                ".azmusic-0.1.0-x86_64.AppImage.1.part",
                ".azmusic-0.1.0-x86_64.AppImage.notes.part",
                "azmusic-0.1.0-x86_64.AppImage",
            ]
        );
    }

    /// A folder for one test, removed when the test ends.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("azmusic-updater-{name}-{}", process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("a scratch folder");
            Self(dir)
        }

        /// Puts a file standing in for the installed AppImage there.
        fn old_appimage(&self, mode: u32) -> PathBuf {
            let path = self.0.join("azmusic-0.1.0-x86_64.AppImage");
            std::fs::write(&path, b"\x7fELF the old version").expect("written");
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode))
                .expect("mode set");
            path
        }

        fn files(&self) -> Vec<String> {
            let mut names: Vec<String> = std::fs::read_dir(&self.0)
                .expect("readable")
                .map(|entry| {
                    entry
                        .expect("an entry")
                        .file_name()
                        .to_string_lossy()
                        .into_owned()
                })
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn what_is_not_an_appimage_does_not_update_itself() {
        let scratch = Scratch::new("detect");
        let appimage = scratch.old_appimage(0o755);
        let appdir = scratch.0.join("mount");
        std::fs::create_dir_all(appdir.join("usr/bin")).expect("made");
        let exe = appdir.join("usr/bin/azmusic");
        std::fs::write(&exe, b"").expect("written");
        let elsewhere = scratch.0.join("azmusic");
        std::fs::write(&elsewhere, b"").expect("written");

        let from =
            |opted_out: Option<&str>, appimage: Option<&Path>, appdir: Option<&Path>, exe| {
                appimage_from(
                    opted_out.map(OsStr::new),
                    appimage.map(Path::as_os_str),
                    appdir.map(Path::as_os_str),
                    Some(exe),
                )
            };

        // The real thing: started from the mounted image.
        assert_eq!(
            from(None, Some(&appimage), Some(&appdir), &exe),
            Ok(appimage.clone())
        );
        assert_eq!(
            from(Some("0"), Some(&appimage), Some(&appdir), &exe),
            Ok(appimage.clone())
        );
        assert_eq!(
            from(Some(""), Some(&appimage), Some(&appdir), &exe),
            Ok(appimage.clone())
        );
        // A package, or a build run from the source tree.
        assert!(from(None, None, None, &elsewhere).is_err());
        // Started from inside some other AppImage, a terminal say.
        assert!(from(None, Some(&appimage), Some(&appdir), &elsewhere).is_err());
        assert!(from(None, Some(&appimage), None, &exe).is_err());
        // The file it names has gone, or is a folder.
        let gone = scratch.0.join("gone.AppImage");
        assert!(from(None, Some(&gone), Some(&appdir), &exe).is_err());
        assert!(from(None, Some(&scratch.0), Some(&appdir), &exe).is_err());
        assert!(
            from(
                None,
                Some(Path::new("azmusic.AppImage")),
                Some(&appdir),
                &exe
            )
            .is_err()
        );
        // Switched off.
        assert!(from(Some("1"), Some(&appimage), Some(&appdir), &exe).is_err());
        assert!(from(Some("yes"), Some(&appimage), Some(&appdir), &exe).is_err());
    }

    #[test]
    fn an_appimage_that_cannot_be_written_is_left_alone() {
        let scratch = Scratch::new("replaceable");
        let appimage = scratch.old_appimage(0o755);
        assert!(replaceable(&appimage));
        // Trying leaves nothing behind.
        assert_eq!(scratch.files(), ["azmusic-0.1.0-x86_64.AppImage"]);

        let read_only = scratch.old_appimage(0o555);
        assert!(!replaceable(&read_only));
        assert!(!replaceable(&scratch.0.join("gone.AppImage")));
    }

    #[test]
    fn a_restart_drops_what_the_old_appimage_put_in_the_environment() {
        let appdir = OsStr::new("/tmp/.mount_azmusiAbCdEf");
        let env = [
            ("APPIMAGE", "/home/someone/Applications/azmusic.AppImage"),
            ("APPDIR", "/tmp/.mount_azmusiAbCdEf"),
            ("ARGV0", "./azmusic.AppImage"),
            ("OWD", "/home/someone"),
            (
                "LD_LIBRARY_PATH",
                "/tmp/.mount_azmusiAbCdEf/usr/lib:/opt/lib",
            ),
            ("QT_PLUGIN_PATH", "/tmp/.mount_azmusiAbCdEf/usr/plugins"),
            (
                "QML2_IMPORT_PATH",
                "/tmp/.mount_azmusiAbCdEf/usr/qml:/tmp/.mount_azmusiAbCdEf",
            ),
            (
                "PATH",
                "/tmp/.mount_azmusiAbCdEf/usr/bin:/usr/local/bin:/usr/bin",
            ),
            // Looks alike, but is another folder.
            ("OTHER", "/tmp/.mount_azmusiAbCdEfgh/usr/lib"),
            ("WAYLAND_DISPLAY", "wayland-1"),
            ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/run/user/1000/bus"),
            ("AZMUSIC_LOG", "debug"),
            ("EMPTY", ""),
        ]
        .map(|(name, value)| (OsString::from(name), OsString::from(value)));
        let args = [
            "--demo",
            "https://music.youtube.com/watch?v=dQw4w9WgXcQ",
            "--new-instance",
            "azmusic://open?url=x",
        ]
        .map(OsString::from);

        let command = restart_command(
            Path::new("/home/someone/Applications/azmusic.AppImage"),
            appdir,
            args,
            env,
        );
        assert_eq!(
            command.get_program(),
            "/home/someone/Applications/azmusic.AppImage"
        );
        // Switches stay; a link is not opened a second time.
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            ["--demo", "--new-instance"]
        );
        let env: HashMap<String, String> = command
            .get_envs()
            .filter_map(|(name, value)| {
                Some((
                    name.to_string_lossy().into_owned(),
                    value?.to_string_lossy().into_owned(),
                ))
            })
            .collect();
        let mut names: Vec<&str> = env.keys().map(String::as_str).collect();
        names.sort_unstable();
        assert_eq!(
            names,
            [
                "AZMUSIC_LOG",
                "DBUS_SESSION_BUS_ADDRESS",
                "EMPTY",
                "LD_LIBRARY_PATH",
                "OTHER",
                "PATH",
                "WAYLAND_DISPLAY"
            ]
        );
        assert_eq!(env["LD_LIBRARY_PATH"], "/opt/lib");
        assert_eq!(env["PATH"], "/usr/local/bin:/usr/bin");
        assert_eq!(env["OTHER"], "/tmp/.mount_azmusiAbCdEfgh/usr/lib");
        assert_eq!(env["WAYLAND_DISPLAY"], "wayland-1");
    }

    /// What the stand-in for GitHub answers a path with.
    #[derive(Clone)]
    struct Answer {
        status: u16,
        body: Vec<u8>,
        /// Say the body is this long and send less, as a connection that
        /// drops does.
        cut_short: bool,
    }

    impl Answer {
        fn ok(body: impl Into<Vec<u8>>) -> Self {
            Self {
                status: 200,
                body: body.into(),
                cut_short: false,
            }
        }

        fn status(status: u16) -> Self {
            Self {
                status,
                body: b"{\"message\":\"Not Found\"}".to_vec(),
                cut_short: false,
            }
        }
    }

    /// A listener on this machine standing in for GitHub.
    struct Stand {
        base: String,
        answers: Arc<Mutex<HashMap<String, Answer>>>,
        /// The paths asked for, in order.
        asked: Arc<Mutex<Vec<String>>>,
        /// The keys the azmusic that asks has built in: none, unless
        /// [`Stand::trusting`] gave it one.
        keys: Keys,
    }

    impl Stand {
        async fn start() -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
            let port = listener.local_addr().expect("an address").port();
            let answers: Arc<Mutex<HashMap<String, Answer>>> = Arc::default();
            let asked: Arc<Mutex<Vec<String>>> = Arc::default();
            tokio::spawn({
                let answers = answers.clone();
                let asked = asked.clone();
                async move {
                    while let Ok((mut stream, _)) = listener.accept().await {
                        let answers = answers.clone();
                        let asked = asked.clone();
                        tokio::spawn(async move {
                            let mut request = Vec::new();
                            let mut buffer = [0u8; 1024];
                            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                                match stream.read(&mut buffer).await {
                                    Ok(0) | Err(_) => return,
                                    Ok(read) => request.extend_from_slice(&buffer[..read]),
                                }
                            }
                            let request = String::from_utf8_lossy(&request).into_owned();
                            let path = request.split(' ').nth(1).unwrap_or("/").to_owned();
                            asked.lock().expect("lock").push(path.clone());
                            let answer = answers
                                .lock()
                                .expect("lock")
                                .get(&path)
                                .cloned()
                                .unwrap_or_else(|| Answer::status(404));
                            let head = format!(
                                "HTTP/1.1 {} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                answer.status,
                                answer.body.len()
                            );
                            let body = if answer.cut_short {
                                &answer.body[..answer.body.len() / 2]
                            } else {
                                &answer.body[..]
                            };
                            let _ = stream.write_all(head.as_bytes()).await;
                            let _ = stream.write_all(body).await;
                            let _ = stream.shutdown().await;
                        });
                    }
                }
            });
            Self {
                base: format!("http://127.0.0.1:{port}"),
                answers,
                asked,
                keys: Keys::from_base64(&[]),
            }
        }

        /// The same stand, asked by an azmusic with `key` built in.
        fn trusting(mut self, key: &TestKey) -> Self {
            self.keys = key.keys();
            self
        }

        /// Publishes version 0.2.0 as [`Stand::publish`] does, with
        /// `signatures` as its `SHA256SUMS.sig`.
        fn publish_signed(&self, appimage: &[u8], checksums: &str, signatures: &str) {
            self.publish(appimage, checksums);
            self.answer(
                "/latest",
                Answer::ok(signed_release_json(&self.base, appimage.len())),
            );
            self.answer("/SHA256SUMS.sig", Answer::ok(signatures));
        }

        fn answer(&self, path: &str, answer: Answer) {
            self.answers
                .lock()
                .expect("lock")
                .insert(path.to_owned(), answer);
        }

        /// Publishes version 0.2.0 with `appimage` as its x86_64 file and
        /// `checksums` as its `SHA256SUMS`.
        fn publish(&self, appimage: &[u8], checksums: &str) {
            self.answer(
                "/latest",
                Answer::ok(release_json(&self.base, appimage.len())),
            );
            self.answer("/SHA256SUMS", Answer::ok(checksums));
            self.answer("/azmusic-0.2.0-x86_64.AppImage", Answer::ok(appimage));
        }

        fn source(&self) -> Source {
            Source {
                latest: format!("{}/latest", self.base),
                local: true,
            }
        }

        fn asked(&self) -> Vec<String> {
            self.asked.lock().expect("lock").clone()
        }

        /// What a look at this stand finds for a build of 0.1.0.
        async fn found(&self) -> Found {
            let source = self.source();
            let client = source.client().expect("a client");
            look(&client, &source, &version("0.1.0"), "x86_64")
                .await
                .expect("answered")
                .expect("newer")
        }

        /// What an azmusic with this stand's keys makes of that look.
        async fn offered(&self) -> Result<Found, Failure> {
            signed(self.found().await, &self.keys)
        }

        async fn install(&self, found: &Found, appimage: &Path) -> Result<(), Failure> {
            let source = self.source();
            let client = source.client().expect("a client");
            download_and_replace(&client, &source, found, appimage, &self.keys, None).await
        }
    }

    #[tokio::test]
    async fn a_good_download_replaces_the_appimage_and_stays_runnable() {
        let stand = Stand::start().await;
        let new = new_appimage();
        stand.publish(&new, &checksums(&new));
        let scratch = Scratch::new("good");
        // Not runnable by others before; at least 0755 after.
        let appimage = scratch.old_appimage(0o700);

        let found = stand.found().await;
        assert_eq!(found.version, "0.2.0");
        stand.install(&found, &appimage).await.expect("updated");

        assert_eq!(std::fs::read(&appimage).expect("readable"), new);
        let mode = std::fs::metadata(&appimage)
            .expect("there")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o755);
        assert_eq!(scratch.files(), ["azmusic-0.1.0-x86_64.AppImage"]);
    }

    #[tokio::test]
    async fn a_wider_mode_on_the_old_file_is_kept() {
        let stand = Stand::start().await;
        let new = new_appimage();
        stand.publish(&new, &checksums(&new));
        let scratch = Scratch::new("mode");
        let appimage = scratch.old_appimage(0o775);
        stand
            .install(&stand.found().await, &appimage)
            .await
            .expect("updated");
        let mode = std::fs::metadata(&appimage)
            .expect("there")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o775);
    }

    /// Runs an update that must fail and checks nothing changed.
    async fn fails_and_changes_nothing(name: &str, stand: &Stand, found: Found) -> Failure {
        let scratch = Scratch::new(name);
        let appimage = scratch.old_appimage(0o755);
        let failure = stand
            .install(&found, &appimage)
            .await
            .expect_err("must fail");
        assert_eq!(
            std::fs::read(&appimage).expect("readable"),
            b"\x7fELF the old version"
        );
        assert_eq!(scratch.files(), ["azmusic-0.1.0-x86_64.AppImage"]);
        assert!(
            failure.to_string().contains("Nothing was changed"),
            "{failure}"
        );
        failure
    }

    #[tokio::test]
    async fn a_download_that_does_not_match_its_checksum_changes_nothing() {
        let stand = Stand::start().await;
        let new = new_appimage();
        let mut damaged = new.clone();
        damaged[1000] ^= 0xff;
        // The checksums are of the file as it should have been.
        stand.publish(&damaged, &checksums(&new));
        let found = stand.found().await;
        let failure = fails_and_changes_nothing("checksum", &stand, found).await;
        assert!(matches!(failure, Failure::Checksum));
    }

    #[tokio::test]
    async fn a_download_cut_short_changes_nothing() {
        let stand = Stand::start().await;
        let new = new_appimage();
        stand.publish(&new, &checksums(&new));
        let found = stand.found().await;
        stand.answer(
            "/azmusic-0.2.0-x86_64.AppImage",
            Answer {
                status: 200,
                body: new.clone(),
                cut_short: true,
            },
        );
        let failure = fails_and_changes_nothing("short", &stand, found).await;
        assert!(matches!(
            failure,
            Failure::Incomplete | Failure::Unreachable(_)
        ));
    }

    #[tokio::test]
    async fn a_download_of_the_wrong_size_changes_nothing() {
        let stand = Stand::start().await;
        let new = new_appimage();
        stand.publish(&new, &checksums(&new));

        // Shorter than the release says.
        let mut found = stand.found().await;
        found.size += 1;
        let failure = fails_and_changes_nothing("smaller", &stand, found).await;
        assert!(matches!(failure, Failure::Incomplete));

        // Longer: given up on as soon as it is.
        let mut found = stand.found().await;
        found.size -= 1;
        let failure = fails_and_changes_nothing("larger", &stand, found).await;
        assert!(matches!(failure, Failure::Size));

        // Larger than any AppImage is: not even asked for.
        let mut found = stand.found().await;
        found.size = MAX_APPIMAGE + 1;
        let before = stand.asked().len();
        let failure = fails_and_changes_nothing("huge", &stand, found).await;
        assert!(matches!(failure, Failure::Size));
        assert_eq!(stand.asked().len(), before);
    }

    #[tokio::test]
    async fn something_that_is_not_an_appimage_changes_nothing() {
        let stand = Stand::start().await;
        let page = b"<html>Sign in to continue</html>".repeat(100);
        // Even with checksums that match it.
        stand.publish(&page, &checksums(&page));
        let found = stand.found().await;
        let failure = fails_and_changes_nothing("html", &stand, found).await;
        assert!(matches!(failure, Failure::NotAnAppImage));
    }

    #[tokio::test]
    async fn checksums_that_do_not_cover_the_appimage_change_nothing() {
        let stand = Stand::start().await;
        let new = new_appimage();
        stand.publish(
            &new,
            &format!("{}  azmusic-0.2.0-aarch64.AppImage\n", "1".repeat(64)),
        );
        let found = stand.found().await;
        let failure = fails_and_changes_nothing("uncovered", &stand, found).await;
        assert!(matches!(failure, Failure::NotInChecksums));
        // The AppImage was not even asked for.
        assert!(
            !stand
                .asked()
                .contains(&"/azmusic-0.2.0-x86_64.AppImage".to_owned())
        );

        // And when GitHub's own digest disagrees with the list.
        stand.publish(&new, &checksums(&new));
        let mut found = stand.found().await;
        found.digest = Some("3".repeat(64));
        let failure = fails_and_changes_nothing("digest", &stand, found).await;
        assert!(matches!(failure, Failure::Checksum));
    }

    #[tokio::test]
    async fn a_file_kept_somewhere_else_is_not_fetched() {
        let stand = Stand::start().await;
        let new = new_appimage();
        stand.publish(&new, &checksums(&new));
        let mut found = stand.found().await;
        found.appimage_url = "http://localhost:1/azmusic-0.2.0-x86_64.AppImage".to_owned();
        let failure = fails_and_changes_nothing("elsewhere", &stand, found).await;
        assert!(matches!(failure, Failure::Elsewhere));
    }

    #[tokio::test]
    async fn the_real_source_refuses_plain_http() {
        let stand = Stand::start().await;
        let new = new_appimage();
        stand.publish(&new, &checksums(&new));
        let found = stand.found().await;
        // The source a release build has, given addresses that are not
        // GitHub's: nothing is asked of them.
        let source = Source::github();
        let client = source.client().expect("a client");
        let scratch = Scratch::new("plain-http");
        let appimage = scratch.old_appimage(0o755);
        let before = stand.asked().len();
        let failure = download_and_replace(
            &client,
            &source,
            &found,
            &appimage,
            &Keys::from_base64(&[]),
            None,
        )
        .await
        .expect_err("refused");
        assert!(matches!(failure, Failure::Elsewhere));
        assert_eq!(stand.asked().len(), before);
        assert_eq!(scratch.files(), ["azmusic-0.1.0-x86_64.AppImage"]);
    }

    #[tokio::test]
    async fn no_release_at_all_is_nothing_newer() {
        let stand = Stand::start().await;
        // Nothing published: every path answers 404, as GitHub does for a
        // repository with no release and for a private one.
        let source = stand.source();
        let client = source.client().expect("a client");
        let found = look(&client, &source, &version("0.1.0"), "x86_64")
            .await
            .expect("not a failure");
        assert_eq!(found, None);
    }

    #[tokio::test]
    async fn being_turned_away_is_a_failure_with_words_for_the_user() {
        let stand = Stand::start().await;
        let source = stand.source();
        let client = source.client().expect("a client");
        for (status, wanted) in [(403, "for now"), (429, "for now"), (500, "(500)")] {
            stand.answer("/latest", Answer::status(status));
            let failure = look(&client, &source, &version("0.1.0"), "x86_64")
                .await
                .expect_err("a failure");
            assert!(failure.to_string().contains(wanted), "{failure}");
        }
        stand.answer("/latest", Answer::ok("<html>not json</html>"));
        let failure = look(&client, &source, &version("0.1.0"), "x86_64")
            .await
            .expect_err("a failure");
        assert!(matches!(failure, Failure::Unreadable(_)));
    }

    #[tokio::test]
    async fn a_signed_release_is_installed_by_a_build_with_the_key() {
        let key = TestKey::new();
        let stand = Stand::start().await.trusting(&key);
        let new = new_appimage();
        let list = checksums(&new);
        stand.publish_signed(&new, &list, &key.sign(list.as_bytes()));
        let scratch = Scratch::new("signed");
        let appimage = scratch.old_appimage(0o755);
        let found = stand.offered().await.expect("offered");
        stand.install(&found, &appimage).await.expect("installed");
        assert_eq!(std::fs::read(&appimage).expect("readable"), new);
        // The signature is asked for after the list and before the file.
        assert_eq!(
            stand.asked(),
            [
                "/latest",
                "/SHA256SUMS",
                "/SHA256SUMS.sig",
                "/azmusic-0.2.0-x86_64.AppImage"
            ]
        );
    }

    #[tokio::test]
    async fn a_build_with_no_key_asks_for_no_signature() {
        let stand = Stand::start().await;
        let new = new_appimage();
        let list = checksums(&new);
        // Signed by somebody, which a build with no key cannot judge.
        stand.publish_signed(&new, &list, &TestKey::new().sign(list.as_bytes()));
        let scratch = Scratch::new("no-key");
        let appimage = scratch.old_appimage(0o755);
        let found = stand.offered().await.expect("offered");
        stand.install(&found, &appimage).await.expect("installed");
        assert!(!stand.asked().contains(&"/SHA256SUMS.sig".to_owned()));
    }

    #[tokio::test]
    async fn an_unsigned_release_is_not_offered_to_a_build_with_a_key() {
        let key = TestKey::new();
        let stand = Stand::start().await.trusting(&key);
        let new = new_appimage();
        stand.publish(&new, &checksums(&new));
        let failure = stand.offered().await.expect_err("refused");
        assert!(matches!(&failure, Failure::NoSignature(version) if version == "0.2.0"));
        assert!(failure.to_string().contains("Nothing was changed"));
        // And were it asked for all the same, nothing would be fetched
        // past the list.
        let found = stand.found().await;
        let failure = fails_and_changes_nothing("unsigned", &stand, found).await;
        assert!(matches!(failure, Failure::NoSignature(_)));
        assert!(!stand.asked().iter().any(|path| path.ends_with(".AppImage")));
    }

    #[tokio::test]
    async fn a_release_signed_by_someone_else_changes_nothing() {
        let key = TestKey::new();
        let stand = Stand::start().await.trusting(&key);
        let new = new_appimage();
        let list = checksums(&new);
        stand.publish_signed(&new, &list, &TestKey::new().sign(list.as_bytes()));
        let found = stand.offered().await.expect("it has a signature");
        let failure = fails_and_changes_nothing("other-key", &stand, found).await;
        assert!(matches!(failure, Failure::Signature));
        // The AppImage was never asked for.
        assert!(!stand.asked().iter().any(|path| path.ends_with(".AppImage")));
    }

    #[tokio::test]
    async fn a_list_changed_after_it_was_signed_changes_nothing() {
        // Whoever can publish a release can swap the AppImage and write a
        // list that matches it. They cannot sign that list.
        let key = TestKey::new();
        let stand = Stand::start().await.trusting(&key);
        let real = new_appimage();
        let signature = key.sign(checksums(&real).as_bytes());
        let mut theirs = new_appimage();
        theirs.extend_from_slice(b" and something else");
        stand.publish_signed(&theirs, &checksums(&theirs), &signature);
        let found = stand.offered().await.expect("it has a signature");
        let failure = fails_and_changes_nothing("swapped", &stand, found).await;
        assert!(matches!(failure, Failure::Signature));
        assert!(!stand.asked().iter().any(|path| path.ends_with(".AppImage")));
    }

    #[tokio::test]
    async fn a_signature_that_cannot_be_fetched_or_read_changes_nothing() {
        let key = TestKey::new();
        let stand = Stand::start().await.trusting(&key);
        let new = new_appimage();
        let list = checksums(&new);
        stand.publish_signed(&new, &list, "");
        let found = stand.offered().await.expect("it has a signature");
        let failure = fails_and_changes_nothing("empty-sig", &stand, found.clone()).await;
        assert!(matches!(failure, Failure::Signature));

        stand.answer("/SHA256SUMS.sig", Answer::status(404));
        let scratch = Scratch::new("no-sig-file");
        let appimage = scratch.old_appimage(0o755);
        let failure = stand
            .install(&found, &appimage)
            .await
            .expect_err("must fail");
        assert!(matches!(failure, Failure::Status(404)));
        assert_eq!(scratch.files(), ["azmusic-0.1.0-x86_64.AppImage"]);

        // Far longer than a signature file is: given up on, not read.
        stand.answer(
            "/SHA256SUMS.sig",
            Answer::ok(vec![b'A'; signature::MAX_SIGNATURE + 1]),
        );
        let scratch = Scratch::new("long-sig");
        let appimage = scratch.old_appimage(0o755);
        let failure = stand
            .install(&found, &appimage)
            .await
            .expect_err("must fail");
        assert!(matches!(failure, Failure::Signature));
        assert_eq!(scratch.files(), ["azmusic-0.1.0-x86_64.AppImage"]);
        assert!(!stand.asked().iter().any(|path| path.ends_with(".AppImage")));
    }

    #[tokio::test]
    async fn a_signed_list_with_a_second_line_for_the_file_changes_nothing() {
        // The list the maintainer was led to sign: the real lines, and in
        // front of them one more for the same file with three spaces in
        // it, which `sha256sum --check --ignore-missing` passes over. The
        // file behind it is swapped in once the signature is made.
        let key = TestKey::new();
        let stand = Stand::start().await.trusting(&key);
        let real = new_appimage();
        let mut theirs = new_appimage();
        theirs.extend_from_slice(b" and something else");
        let list = format!(
            "{}   azmusic-0.2.0-x86_64.AppImage\n{}",
            sha256(&theirs),
            checksums(&real)
        );
        assert_eq!(
            checksum_for(&list, "azmusic-0.2.0-x86_64.AppImage"),
            Some(sha256(&theirs)),
            "a build with no key reads it the old way"
        );
        stand.publish_signed(&theirs, &list, &key.sign(list.as_bytes()));
        let found = stand
            .offered()
            .await
            .expect("signed, and named as it should be");
        let failure = fails_and_changes_nothing("crafted-list", &stand, found).await;
        assert!(matches!(failure, Failure::OddList));
        assert!(!stand.asked().iter().any(|path| path.ends_with(".AppImage")));
    }

    #[tokio::test]
    async fn a_signed_list_that_names_a_later_version_too_changes_nothing() {
        // Signed today with a line for a version to come: under that
        // version's tag the same list would vouch for whatever file the
        // line was written for.
        let key = TestKey::new();
        let stand = Stand::start().await.trusting(&key);
        let new = new_appimage();
        let list = format!(
            "{}{}  azmusic-9.0.0-x86_64.AppImage\n",
            checksums(&new),
            "3".repeat(64)
        );
        stand.publish_signed(&new, &list, &key.sign(list.as_bytes()));
        let found = stand.offered().await.expect("signed");
        let failure = fails_and_changes_nothing("two-versions", &stand, found).await;
        assert!(matches!(failure, Failure::OddList));
        assert!(!stand.asked().iter().any(|path| path.ends_with(".AppImage")));
    }

    #[test]
    fn a_pre_release_is_not_installed_by_a_build_with_a_key() {
        // GitHub's "latest" never names one, so this is somebody marking
        // an old, signed beta as the release to have.
        let key = TestKey::new();
        let json = signed_release_json(GITHUB_FILES, 1000).replace("0.2.0", "0.9.0-beta.1");
        let release: Release = serde_json::from_str(&json).expect("a release");
        let found = offer(&release, &version("0.3.0"), "x86_64")
            .expect("readable")
            .expect("newer");
        assert!(found.exact_name && found.signature_url.is_some());
        let failure = signed(found.clone(), &key.keys()).expect_err("refused");
        assert!(matches!(&failure, Failure::PreRelease(version) if version == "0.9.0-beta.1"));
        assert!(failure.to_string().contains("Nothing was changed"));
        assert!(signed(found, &Keys::from_base64(&[])).is_ok());
    }

    #[test]
    fn an_old_signed_release_under_a_newer_tag_is_refused() {
        // Version 0.2.0's files, signature and all, published again as
        // "0.9.0": the list is signed, and vouches for a file of 0.2.0.
        let key = TestKey::new();
        let json = signed_release_json(GITHUB_FILES, 1000).replace("\"v0.2.0\"", "\"v0.9.0\"");
        let release: Release = serde_json::from_str(&json).expect("a release");
        let found = offer(&release, &version("0.3.0"), "x86_64")
            .expect("readable")
            .expect("it claims to be newer");
        assert_eq!(found.version, "0.9.0");
        assert_eq!(found.name, "azmusic-0.2.0-x86_64.AppImage");
        assert!(!found.exact_name);
        assert!(matches!(
            signed(found.clone(), &key.keys()),
            Err(Failure::NotThisVersion)
        ));
        // A build with no key takes it as it always did.
        assert!(signed(found, &Keys::from_base64(&[])).is_ok());

        // The release as it was first published is named as it should be.
        let release = serde_json::from_str(&signed_release_json(GITHUB_FILES, 1000));
        let release: Release = release.expect("a release");
        let found = offer(&release, &version("0.1.0"), "x86_64")
            .expect("readable")
            .expect("newer");
        assert!(found.exact_name);
        assert!(found.signature_url.is_some());
        assert!(signed(found, &key.keys()).is_ok());
    }

    #[tokio::test]
    async fn a_file_named_for_another_version_is_not_fetched_by_a_build_with_a_key() {
        let key = TestKey::new();
        let stand = Stand::start().await.trusting(&key);
        let new = new_appimage();
        let list = checksums(&new);
        stand.publish_signed(&new, &list, &key.sign(list.as_bytes()));
        let mut found = stand.found().await;
        found.exact_name = false;
        let failure = fails_and_changes_nothing("misnamed", &stand, found).await;
        assert!(matches!(failure, Failure::NotThisVersion));
        assert!(!stand.asked().contains(&"/SHA256SUMS.sig".to_owned()));
    }

    #[tokio::test]
    async fn an_unsigned_release_is_refused_through_the_core() {
        let key = TestKey::new();
        let stand = Stand::start().await.trusting(&key);
        let new = new_appimage();
        stand.publish(&new, &checksums(&new));
        let scratch = Scratch::new("unsigned-through-the-core");
        let appimage = scratch.old_appimage(0o755);
        let mut fx = Fixture::new(Some(&appimage), &stand, false);
        fx.send(Command::CheckForUpdate).await;
        let seen = fx
            .until(|state| {
                matches!(
                    state,
                    UpdateState::Failed(_) | UpdateState::Available { .. }
                )
            })
            .await;
        let Some(UpdateState::Failed(said)) = seen.last() else {
            panic!("an unsigned release was offered: {seen:?}");
        };
        assert!(said.contains("not signed"), "{said}");
        // Nothing to install, so asking does nothing.
        fx.send(Command::InstallUpdate).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(stand.asked(), ["/latest"]);
        assert_eq!(
            std::fs::read(&appimage).expect("readable"),
            b"\x7fELF the old version"
        );
    }

    #[tokio::test]
    async fn a_release_signed_by_someone_else_fails_through_the_core() {
        // The whole way: the task's own keys are the ones the install
        // goes by, not only the look's.
        let key = TestKey::new();
        let stand = Stand::start().await.trusting(&key);
        let new = new_appimage();
        let list = checksums(&new);
        stand.publish_signed(&new, &list, &TestKey::new().sign(list.as_bytes()));
        let scratch = Scratch::new("other-key-through-the-core");
        let appimage = scratch.old_appimage(0o755);
        let mut fx = Fixture::new(Some(&appimage), &stand, false);
        fx.send(Command::CheckForUpdate).await;
        let seen = fx
            .until(|state| {
                matches!(
                    state,
                    UpdateState::Failed(_) | UpdateState::Available { .. }
                )
            })
            .await;
        assert!(
            matches!(seen.last(), Some(UpdateState::Available { .. })),
            "it has a signature, so it is offered: {seen:?}"
        );
        fx.send(Command::InstallUpdate).await;
        let seen = fx
            .until(|state| matches!(state, UpdateState::Failed(_) | UpdateState::Ready { .. }))
            .await;
        let Some(UpdateState::Failed(said)) = seen.last() else {
            panic!("a release signed by another key was installed: {seen:?}");
        };
        assert!(said.contains("signature is not azmusic's"), "{said}");
        assert!(!stand.asked().iter().any(|path| path.ends_with(".AppImage")));
        assert_eq!(
            std::fs::read(&appimage).expect("readable"),
            b"\x7fELF the old version"
        );
        assert_eq!(scratch.files(), ["azmusic-0.1.0-x86_64.AppImage"]);
    }

    /// A core with the fake provider, and an updater on it that takes
    /// `appimage` for the installed one and `stand` for GitHub.
    struct Fixture {
        app: App,
        updater: Updater,
        events: broadcast::Receiver<Event>,
    }

    impl Fixture {
        fn new(appimage: Option<&Path>, stand: &Stand, check_for_updates: bool) -> Self {
            Self::with_delay(
                appimage,
                stand,
                check_for_updates,
                Duration::from_millis(20),
            )
        }

        fn with_delay(
            appimage: Option<&Path>,
            stand: &Stand,
            check_for_updates: bool,
            start_delay: Duration,
        ) -> Self {
            let app = App::new(
                [Arc::new(FakeProvider::new()) as Arc<dyn Provider>],
                Arc::new(NullEngine::new()),
            );
            let mut settings = Settings::default();
            settings.general.check_for_updates = check_for_updates;
            app.restore(settings);
            let events = app.subscribe();
            let updater = spawn_with(
                &Handle::current(),
                app.clone(),
                Setup {
                    appimage: appimage.map(Path::to_owned),
                    source: stand.source(),
                    current: version("0.1.0"),
                    arch: "x86_64".to_owned(),
                    start_delay,
                    keys: stand.keys.clone(),
                },
            );
            Self {
                app,
                updater,
                events,
            }
        }

        /// Waits until the core says the update has got to a state that
        /// `wanted` accepts, and returns every state on the way there.
        async fn until(&mut self, wanted: impl Fn(&UpdateState) -> bool) -> Vec<UpdateState> {
            let mut seen = vec![self.app.update()];
            let waiting = async {
                while !wanted(seen.last().expect("one at least")) {
                    match self.events.recv().await {
                        // The state is read after the event, so two
                        // events may show the same later state.
                        Ok(Event::UpdateChanged) | Err(RecvError::Lagged(_)) => {
                            let now = self.app.update();
                            if seen.last() != Some(&now) {
                                seen.push(now);
                            }
                        }
                        Ok(_) => {}
                        Err(RecvError::Closed) => panic!("the core went away"),
                    }
                }
            };
            if tokio::time::timeout(Duration::from_secs(20), waiting)
                .await
                .is_err()
            {
                panic!("never got there; saw {seen:?}");
            }
            seen
        }

        async fn send(&self, command: Command) {
            self.app.dispatch(command).await.expect("accepted");
        }
    }

    #[tokio::test]
    async fn an_update_is_found_fetched_and_made_ready_through_the_core() {
        let stand = Stand::start().await;
        let new = new_appimage();
        stand.publish(&new, &checksums(&new));
        let scratch = Scratch::new("through-the-core");
        let appimage = scratch.old_appimage(0o755);
        let mut fx = Fixture::new(Some(&appimage), &stand, true);
        assert!(fx.updater.supported());

        // The look at start-up finds it, and fetches nothing.
        let seen = fx
            .until(|state| matches!(state, UpdateState::Available { .. }))
            .await;
        assert_eq!(
            seen.last(),
            Some(&UpdateState::Available {
                version: "0.2.0".to_owned(),
                notes_url: "https://github.com/Azalea224/azmusic/releases/tag/v0.2.0".to_owned(),
            })
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(stand.asked(), ["/latest"]);
        assert_eq!(
            std::fs::read(&appimage).expect("readable"),
            b"\x7fELF the old version"
        );

        // The user asks for it.
        fx.send(Command::InstallUpdate).await;
        let seen = fx
            .until(|state| matches!(state, UpdateState::Ready { .. } | UpdateState::Failed(_)))
            .await;
        assert_eq!(
            seen.last(),
            Some(&UpdateState::Ready {
                version: "0.2.0".to_owned()
            })
        );
        // Progress only ever grows, stays within bounds, and is not reported
        // for every piece that arrives.
        let progress: Vec<f32> = seen
            .iter()
            .filter_map(|state| match state {
                UpdateState::Downloading { version, progress } if version == "0.2.0" => {
                    Some(*progress)
                }
                _ => None,
            })
            .collect();
        assert!(
            progress.windows(2).all(|pair| pair[0] < pair[1]),
            "{progress:?}"
        );
        assert!(progress.iter().all(|at| (0.0..=1.0).contains(at)));
        assert!(progress.len() <= 101);
        assert_eq!(std::fs::read(&appimage).expect("readable"), new);
        assert_eq!(scratch.files(), ["azmusic-0.1.0-x86_64.AppImage"]);

        // Asking again, or looking again, does not disturb what is ready.
        let asked = stand.asked().len();
        fx.send(Command::InstallUpdate).await;
        fx.send(Command::CheckForUpdate).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(stand.asked().len(), asked);
        assert!(matches!(fx.app.update(), UpdateState::Ready { .. }));

        // And the restart the user then asks for is remembered.
        assert!(!fx.updater.restart_requested());
        fx.send(Command::Restart).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(fx.updater.restart_requested());
    }

    #[tokio::test]
    async fn the_look_at_start_up_respects_the_setting() {
        let stand = Stand::start().await;
        let new = new_appimage();
        stand.publish(&new, &checksums(&new));
        let scratch = Scratch::new("setting");
        let appimage = scratch.old_appimage(0o755);
        let mut fx = Fixture::new(Some(&appimage), &stand, false);

        fx.until(|state| *state == UpdateState::Idle { checked: false })
            .await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(stand.asked(), Vec::<String>::new());
        assert_eq!(fx.app.update(), UpdateState::Idle { checked: false });

        // Asking by hand still looks.
        fx.send(Command::CheckForUpdate).await;
        let seen = fx
            .until(|state| matches!(state, UpdateState::Available { .. }))
            .await;
        assert!(seen.contains(&UpdateState::Checking));
        assert_eq!(stand.asked(), ["/latest"]);
    }

    #[tokio::test]
    async fn the_setting_is_read_when_the_look_is_due() {
        let stand = Stand::start().await;
        let scratch = Scratch::new("setting-late");
        let appimage = scratch.old_appimage(0o755);
        let fx = Fixture::with_delay(Some(&appimage), &stand, true, Duration::from_millis(200));
        // Switched off before the look was due.
        let mut general = fx.app.settings().general;
        general.check_for_updates = false;
        fx.send(Command::SetGeneral(general)).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(stand.asked(), Vec::<String>::new());
    }

    #[tokio::test]
    async fn a_failed_look_is_quiet_at_start_up_and_told_when_asked_for() {
        let stand = Stand::start().await;
        stand.answer("/latest", Answer::status(403));
        let scratch = Scratch::new("quiet");
        let appimage = scratch.old_appimage(0o755);
        let mut fx = Fixture::new(Some(&appimage), &stand, true);

        // At start-up: looked, failed, and back to having nothing to say.
        let seen = fx.until(|state| *state == UpdateState::Checking).await;
        assert!(
            !seen
                .iter()
                .any(|state| matches!(state, UpdateState::Failed(_)))
        );
        let seen = fx
            .until(|state| *state == UpdateState::Idle { checked: false })
            .await;
        assert!(
            !seen
                .iter()
                .any(|state| matches!(state, UpdateState::Failed(_)))
        );

        // Asked for: the user is told.
        fx.send(Command::CheckForUpdate).await;
        let seen = fx
            .until(|state| matches!(state, UpdateState::Failed(_)))
            .await;
        let Some(UpdateState::Failed(words)) = seen.last() else {
            panic!("no failure in {seen:?}");
        };
        assert!(words.contains("Try again"), "{words}");

        // Asking to install with nothing found does nothing.
        let asked = stand.asked().len();
        fx.send(Command::InstallUpdate).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(stand.asked().len(), asked);
        assert!(matches!(fx.app.update(), UpdateState::Failed(_)));
    }

    #[tokio::test]
    async fn nothing_newer_is_said_once_someone_has_looked() {
        let stand = Stand::start().await;
        let scratch = Scratch::new("nothing-newer");
        let appimage = scratch.old_appimage(0o755);
        // No release published at all.
        let mut fx = Fixture::new(Some(&appimage), &stand, true);
        fx.until(|state| *state == UpdateState::Idle { checked: true })
            .await;
    }

    #[tokio::test]
    async fn a_failed_update_through_the_core_says_so_and_changes_nothing() {
        let stand = Stand::start().await;
        let new = new_appimage();
        let mut damaged = new.clone();
        damaged[7] ^= 1;
        stand.publish(&damaged, &checksums(&new));
        let scratch = Scratch::new("failed-through-the-core");
        let appimage = scratch.old_appimage(0o755);
        let mut fx = Fixture::new(Some(&appimage), &stand, true);
        fx.until(|state| matches!(state, UpdateState::Available { .. }))
            .await;
        fx.send(Command::InstallUpdate).await;
        let seen = fx
            .until(|state| matches!(state, UpdateState::Ready { .. } | UpdateState::Failed(_)))
            .await;
        assert!(
            matches!(seen.last(), Some(UpdateState::Failed(_))),
            "{seen:?}"
        );
        assert_eq!(
            std::fs::read(&appimage).expect("readable"),
            b"\x7fELF the old version"
        );
        assert_eq!(scratch.files(), ["azmusic-0.1.0-x86_64.AppImage"]);
    }

    #[tokio::test]
    async fn what_is_not_an_appimage_never_asks_anything() {
        let stand = Stand::start().await;
        let new = new_appimage();
        stand.publish(&new, &checksums(&new));
        let fx = Fixture::new(None, &stand, true);
        assert!(!fx.updater.supported());

        tokio::time::sleep(Duration::from_millis(150)).await;
        fx.send(Command::CheckForUpdate).await;
        fx.send(Command::InstallUpdate).await;
        fx.send(Command::Restart).await;
        tokio::time::sleep(Duration::from_millis(150)).await;

        assert_eq!(fx.app.update(), UpdateState::Unsupported);
        assert_eq!(stand.asked(), Vec::<String>::new());
        assert!(!fx.updater.restart_requested());
    }
}
