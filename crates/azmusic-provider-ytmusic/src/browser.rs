// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reading the service's cookies straight out of a web browser, so the
//! user exports nothing by hand.
//!
//! azmusic does not open a browser's store itself. Firefox keeps its
//! cookies in an SQLite file and the Chromium family in one whose values
//! are encrypted with a key from the desktop keyring; reading either here
//! would mean linking SQLite and bringing a cipher along. yt-dlp, which
//! azmusic needs anyway, already reads all of them. Given a browser to
//! read (`--cookies-from-browser`), a file to keep cookies in (`--cookies`)
//! and **no address**, it loads the browser's cookies, writes them to the
//! file as it closes, says that an address is missing, and stops. Nothing
//! is asked of any network: there is nothing to fetch.
//!
//! That file holds every cookie the browser has, for every site, so it is
//! handled as the most private thing azmusic touches:
//!
//! - it is made, readable by the user alone, inside a folder of its own
//!   that only the user can enter, under the directory the provider was
//!   given for such files (`$XDG_RUNTIME_DIR/azmusic`);
//! - yt-dlp is told to put its own working copy of the browser's store in
//!   that folder too (`TMPDIR`), so that nothing is left elsewhere if it
//!   has to be ended;
//! - the folder is removed as soon as the file has been read, and on
//!   every way out, a failure and a wait that ran out included;
//! - only YouTube's own cookies are taken from it ([`cookies`]); the rest
//!   is dropped unread;
//! - nothing yt-dlp printed is logged or shown. What went wrong is said
//!   in words chosen here.
//!
//! Which browser is one of a fixed list ([`Known`]), never text from
//! outside put on a command line.
//!
//! None of this has read a real browser: the tests run a stand-in for
//! yt-dlp, and by hand it was tried only against a made-up Firefox profile
//! in a scratch home directory.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::process::Command;

use crate::cookies::{self, CookieError};
use crate::requirements::{GET_YT_DLP, UPDATE_YT_DLP};

/// How long yt-dlp gets to read a browser. Reading takes a second; the
/// rest is for the desktop keyring, which may ask the user to unlock it
/// before it gives out the key a Chromium browser's cookies are kept
/// under.
pub(crate) const WAIT: Duration = Duration::from_secs(60);

/// What the file holds before yt-dlp fills it. yt-dlp reads the file
/// before it writes it, and takes one without this line for something
/// that is not a cookies file.
const EMPTY_JAR: &str = "# Netscape HTTP Cookie File\n";

/// A browser yt-dlp can read on Linux.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Known {
    Firefox,
    Chrome,
    Chromium,
    Brave,
    Edge,
    Vivaldi,
    Opera,
    Whale,
}

impl Known {
    /// Every browser, in the order they are offered.
    pub(crate) const ALL: [Self; 8] = [
        Self::Firefox,
        Self::Chrome,
        Self::Chromium,
        Self::Brave,
        Self::Edge,
        Self::Vivaldi,
        Self::Opera,
        Self::Whale,
    ];

    /// What yt-dlp calls it, which is also its id towards the interface.
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Firefox => "firefox",
            Self::Chrome => "chrome",
            Self::Chromium => "chromium",
            Self::Brave => "brave",
            Self::Edge => "edge",
            Self::Vivaldi => "vivaldi",
            Self::Opera => "opera",
            Self::Whale => "whale",
        }
    }

    /// Its name, for showing.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Firefox => "Firefox",
            Self::Chrome => "Google Chrome",
            Self::Chromium => "Chromium",
            Self::Brave => "Brave",
            Self::Edge => "Microsoft Edge",
            Self::Vivaldi => "Vivaldi",
            Self::Opera => "Opera",
            Self::Whale => "Naver Whale",
        }
    }

    /// The browser with this id, if it is one of them.
    pub(crate) fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|browser| browser.id() == id)
    }

    /// Where its profiles would be: the folders yt-dlp looks in, since a
    /// browser kept anywhere else is one it cannot read. `home` is the
    /// home directory and `config` the user's configuration directory.
    fn places(self, home: &Path, config: &Path) -> Vec<PathBuf> {
        match self {
            Self::Firefox => vec![
                config.join("mozilla/firefox"),
                home.join(".mozilla/firefox"),
                // As a Flatpak, and as a snap.
                home.join(".var/app/org.mozilla.firefox/config/mozilla/firefox"),
                home.join(".var/app/org.mozilla.firefox/.mozilla/firefox"),
                home.join("snap/firefox/common/.mozilla/firefox"),
            ],
            Self::Chrome => vec![config.join("google-chrome")],
            Self::Chromium => vec![config.join("chromium")],
            Self::Brave => vec![config.join("BraveSoftware/Brave-Browser")],
            Self::Edge => vec![config.join("microsoft-edge")],
            Self::Vivaldi => vec![config.join("vivaldi")],
            Self::Opera => vec![config.join("opera")],
            Self::Whale => vec![config.join("naver-whale")],
        }
    }
}

/// The browsers that have been used on this computer: those with a folder
/// of profiles where yt-dlp would look for one. Only whether each folder
/// is there is asked; nothing in it is opened or listed.
pub(crate) fn installed(home: &Path, config: &Path) -> Vec<Known> {
    Known::ALL
        .into_iter()
        .filter(|browser| {
            browser
                .places(home, config)
                .iter()
                .any(|place| place.is_dir())
        })
        .collect()
}

/// The home directory and the configuration directory, as yt-dlp works
/// them out. `None` without a home directory.
pub(crate) fn user_dirs() -> Option<(PathBuf, PathBuf)> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|home| home.is_absolute())?;
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|config| config.is_absolute())
        .unwrap_or_else(|| home.join(".config"));
    Some((home, config))
}

/// Why a browser's cookies could not be used. The words never repeat
/// anything read from the browser or anything yt-dlp printed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Failure {
    /// There is no yt-dlp.
    YtDlpMissing,
    /// yt-dlp is there and could not be started. The words say why, and
    /// follow "it".
    YtDlpBroken(String),
    /// This yt-dlp does not know the options, or the browser.
    YtDlpTooOld,
    /// yt-dlp did not finish in time, and was ended.
    TimedOut,
    /// The browser has no profile where yt-dlp looks.
    NoProfile,
    /// The browser's cookies are encrypted and the key was not to be had.
    Locked,
    /// The browser holds no signed-in cookies for the service.
    NotSignedIn,
    /// yt-dlp ran and handed over nothing, for a reason not known here.
    NothingRead,
    /// The private folder for the file could not be made.
    NoPlace,
}

impl Failure {
    /// The failure in words for the user, naming the browser.
    pub(crate) fn words(&self, browser: Known) -> String {
        let name = browser.name();
        match self {
            Self::YtDlpMissing => format!(
                "yt-dlp is missing, and azmusic needs it to read {name}'s cookies. {GET_YT_DLP}"
            ),
            Self::YtDlpBroken(how) => {
                format!("yt-dlp is there and {how}, so {name}'s cookies could not be read.")
            }
            Self::YtDlpTooOld => format!(
                "This yt-dlp is too old to read {name}'s cookies for azmusic. {UPDATE_YT_DLP}"
            ),
            Self::TimedOut => format!(
                "Reading {name}'s cookies took longer than {} seconds and was given up. If \
                 your desktop asked for the keyring's password, give it and try again.",
                WAIT.as_secs()
            ),
            Self::NoProfile => format!(
                "{name} has no profile on this computer that yt-dlp can find. Export a \
                 cookies.txt file from it instead."
            ),
            Self::Locked => format!(
                "{name} keeps its cookies encrypted, under a key in the desktop keyring, and \
                 the key could not be read: the keyring is not there or stayed locked. Unlock \
                 it and try again, or export a cookies.txt file from {name} instead."
            ),
            Self::NotSignedIn => format!(
                "{name} is not signed in to YouTube Music. Sign in at music.youtube.com in \
                 {name}, then try again. If you just did, close {name} first: it writes its \
                 cookies down a little later."
            ),
            Self::NothingRead => format!(
                "yt-dlp could not read {name}'s cookies. Export a cookies.txt file from {name} \
                 instead."
            ),
            Self::NoPlace => format!(
                "There is nowhere private to put {name}'s cookies while they are read, so \
                 they were not read."
            ),
        }
    }
}

/// The folder one reading happens in: the file yt-dlp fills, and whatever
/// yt-dlp puts beside it. Only the user can enter it, and it is removed
/// with all it holds when this is dropped.
struct Workplace {
    dir: PathBuf,
}

impl Workplace {
    /// Makes a new folder under `parent`, with the empty file in it.
    fn new(parent: &Path) -> std::io::Result<Self> {
        use std::io::Write;
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        use std::sync::atomic::{AtomicU64, Ordering};

        static NEXT: AtomicU64 = AtomicU64::new(0);

        // The file's path goes on yt-dlp's command line: it must be one
        // that cannot be taken for anything but a path.
        if !parent.is_absolute() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "the directory for private files is not an absolute path",
            ));
        }
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)?;
        cookies::sweep_once(parent);
        let name = format!(
            "{}{}-{}",
            cookies::BROWSER_FOLDER,
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let dir = parent.join(name);
        // One left by a run that was killed, with this run's number.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
        // From here on the folder is removed whatever happens.
        let place = Self { dir };
        let mut jar = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(place.jar())?;
        jar.write_all(EMPTY_JAR.as_bytes())?;
        Ok(place)
    }

    /// The file yt-dlp is to fill. It writes into the file that is there,
    /// so the file stays readable by the user alone.
    fn jar(&self) -> PathBuf {
        self.dir.join("cookies.txt")
    }
}

impl Drop for Workplace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The arguments that make yt-dlp read `browser` into `jar` and nothing
/// else. Separate from running the program so it can be tested.
///
/// There is no address among them, on purpose: with nothing to fetch,
/// yt-dlp asks no network anything. Its own configuration files are left
/// out (`--ignore-config`), since one could add an address or point at
/// another cookies file.
fn args(browser: Known, jar: &Path) -> Vec<String> {
    vec![
        "--ignore-config".to_owned(),
        "--cookies-from-browser".to_owned(),
        browser.id().to_owned(),
        "--cookies".to_owned(),
        jar.to_string_lossy().into_owned(),
    ]
}

/// What came of running yt-dlp.
#[derive(Debug, PartialEq, Eq)]
enum Ran {
    /// There is no such program.
    Missing,
    /// It could not be started. The words say why, and follow "it".
    NotStarted(String),
    /// It did not finish in time and was ended.
    TimedOut,
    /// It ran to its end, and this is what it had to say about problems
    /// (its standard error; what else it printed is not read).
    Finished(String),
}

/// The most that is read of what yt-dlp says. It says a few lines.
const SAID_LIMIT: u64 = 64 * 1024;

/// Runs yt-dlp with `args`, its temporary files in `tmp`, for no longer
/// than `wait`. When the wait runs out it is ended, and this returns only
/// once it is gone: it must not write the file after the file is removed.
async fn run(yt_dlp: &Path, args: &[String], tmp: &Path, wait: Duration) -> Ran {
    let started = Command::new(yt_dlp)
        .args(args)
        // Where Python, and so yt-dlp, puts its copy of the browser's
        // store while reading it.
        .env("TMPDIR", tmp)
        .stdin(Stdio::null())
        // Its progress is of no use here; its warnings and errors, which
        // it puts on standard error, say what went wrong.
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        // A group of its own, so that what it starts can be ended with it.
        .process_group(0)
        // Ended with whoever waits for this, not left behind.
        .kill_on_drop(true)
        .spawn();
    let mut child = match started {
        Ok(child) => child,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ran::Missing,
        Err(error) => return Ran::NotStarted(format!("could not be started ({error})")),
    };
    let group = child.id();
    let stderr = child.stderr.take();
    let finished = async {
        let mut said = Vec::new();
        if let Some(stderr) = stderr {
            let _ = stderr.take(SAID_LIMIT).read_to_end(&mut said).await;
            // Closed here: a program still talking is not waited on for
            // room to talk in.
        }
        let _ = child.wait().await;
        String::from_utf8_lossy(&said).into_owned()
    };
    match tokio::time::timeout(wait, finished).await {
        Ok(said) => Ran::Finished(said),
        Err(_) => {
            // Whatever it started first, then itself, and waited for.
            crate::requirements::end_group(group);
            let _ = child.kill().await;
            Ran::TimedOut
        }
    }
}

/// Whether yt-dlp said that cookies could not be decrypted, or that the
/// key for them could not be fetched. `said` is in lower case.
fn said_locked(said: &str) -> bool {
    [
        "could not be decrypted",
        "no key found",
        "failed to decrypt",
        "failed to read from keyring",
        "kwallet-query",
        "secretstorage not available",
    ]
    .iter()
    .any(|sign| said.contains(sign))
}

/// Works out the `Cookie` header to sign in with from what yt-dlp did:
/// what it printed, and what the file held afterwards (`None` if the file
/// could not be read). `now` is the time in seconds since 1970.
fn judge(ran: Ran, jar: Option<&str>, now: u64) -> Result<String, Failure> {
    let said = match ran {
        Ran::Missing => return Err(Failure::YtDlpMissing),
        Ran::NotStarted(how) => return Err(Failure::YtDlpBroken(how)),
        Ran::TimedOut => return Err(Failure::TimedOut),
        Ran::Finished(said) => said.to_lowercase(),
    };
    // An option or a browser it does not know: it stopped before reading.
    if said.contains("no such option") || said.contains("unsupported browser") {
        return Err(Failure::YtDlpTooOld);
    }
    if said.contains("could not find") && said.contains("cookies database") {
        return Err(Failure::NoProfile);
    }
    let jar = jar.unwrap_or(EMPTY_JAR);
    match cookies::cookie_header(jar, now) {
        Ok(header) => Ok(header),
        // Cookies that could not be decrypted are left out of the file,
        // so the sign-in is not among what is there.
        Err(_) if said_locked(&said) => Err(Failure::Locked),
        // The file is as it was made: yt-dlp never wrote it.
        Err(_) if jar == EMPTY_JAR => Err(Failure::NothingRead),
        Err(CookieError::NoCookies | CookieError::NotYouTube | CookieError::NotSignedIn) => {
            Err(Failure::NotSignedIn)
        }
    }
}

/// Reads YouTube's cookies out of `browser` with the yt-dlp at `yt_dlp`,
/// and gives them as the `Cookie` header to sign in with. `dir` is where
/// the private folder for the reading is made; `wait` is how long yt-dlp
/// gets.
pub(crate) async fn read(
    yt_dlp: &Path,
    dir: &Path,
    browser: Known,
    wait: Duration,
) -> Result<String, Failure> {
    let place = Workplace::new(dir).map_err(|error| {
        tracing::warn!(%error, "could not make a private folder to read a browser's cookies in");
        Failure::NoPlace
    })?;
    let ran = run(yt_dlp, &args(browser, &place.jar()), &place.dir, wait).await;
    let jar = match &ran {
        Ran::Finished(_) => std::fs::read_to_string(place.jar()).ok(),
        _ => None,
    };
    // Every cookie the browser has is in that folder. It goes before
    // anything else is done, and `jar` goes when this returns.
    drop(place);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let outcome = judge(ran, jar.as_deref(), now);
    match &outcome {
        Ok(_) => tracing::info!(
            browser = browser.id(),
            "read the service's cookies from a browser"
        ),
        // Which failure, and never what yt-dlp printed: that could name
        // anything it came across.
        Err(failure) => tracing::warn!(
            browser = browser.id(),
            ?failure,
            "could not read the service's cookies from a browser"
        ),
    }
    outcome
}

#[cfg(test)]
pub(crate) mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::requirements::ONE_AT_A_TIME;

    const NOW: u64 = 1_800_000_000;

    /// A scratch directory, gone when dropped.
    pub(crate) struct Scratch(pub(crate) PathBuf);

    impl Scratch {
        pub(crate) fn new(test: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("azmusic-browser-{test}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        /// A stand-in for yt-dlp that runs `script` under `/bin/sh`. It
        /// first notes its arguments and its `TMPDIR` beside itself, and
        /// has the path of the file to fill as `$jar`.
        pub(crate) fn yt_dlp(&self, script: &str) -> PathBuf {
            let path = self.0.join("yt-dlp");
            let notes = self.0.join("asked");
            let preamble = format!(
                "printf '%s\\n' \"$@\" > '{notes}'\n\
                 printf '%s\\n' \"$TMPDIR\" > '{notes}.tmpdir'\n\
                 jar=; while [ $# -gt 0 ]; do [ \"$1\" = --cookies ] && jar=$2; shift; done\n",
                notes = notes.display()
            );
            std::fs::write(&path, format!("#!/bin/sh\n{preamble}{script}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            path
        }

        /// The arguments the stand-in was last run with.
        pub(crate) fn asked(&self) -> Vec<String> {
            std::fs::read_to_string(self.0.join("asked"))
                .map(|text| text.lines().map(str::to_owned).collect())
                .unwrap_or_default()
        }

        /// Where files for the reading are to go.
        pub(crate) fn private(&self) -> PathBuf {
            self.0.join("run")
        }

        /// How many things are left where the reading happened.
        pub(crate) fn left_behind(&self) -> usize {
            std::fs::read_dir(self.private()).map_or(0, Iterator::count)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// What the real yt-dlp does when given a browser and no address, as
    /// seen with 2026.12.12: it fills the file, says so, and stops for
    /// want of an address. The cookies are a signed-in browser's, with
    /// other sites' among them.
    pub(crate) const READS_A_SIGNED_IN_BROWSER: &str = "\
        echo 'Extracting cookies from firefox'\n\
        {\n\
        echo '# Netscape HTTP Cookie File'\n\
        echo '# This file is generated by yt-dlp.  Do not edit.'\n\
        echo\n\
        printf '.youtube.com\\tTRUE\\t/\\tTRUE\\t1900000000\\tSID\\tsession\\n'\n\
        printf '.youtube.com\\tTRUE\\t/\\tTRUE\\t1900000000\\tSAPISID\\tgood\\n'\n\
        printf '.example.org\\tTRUE\\t/\\tTRUE\\t1900000000\\tbank\\tsomeone-elses\\n'\n\
        printf '.google.com\\tTRUE\\t/\\tTRUE\\t1900000000\\tSID\\tnot-youtubes\\n'\n\
        } > \"$jar\"\n\
        echo 'Extracted 4 cookies from firefox'\n\
        echo 'yt-dlp: error: You must provide at least one URL.' >&2\n\
        exit 2";

    #[test]
    fn a_browser_is_named_only_from_the_list() {
        for browser in Known::ALL {
            assert_eq!(Known::from_id(browser.id()), Some(browser));
            assert!(!browser.name().is_empty());
            // What goes on the command line is a plain word.
            assert!(browser.id().bytes().all(|b| b.is_ascii_lowercase()));
        }
        for not_one in [
            "",
            "Firefox",
            "firefox:/some/profile",
            "chrome+gnomekeyring",
            "--exec",
            "safari",
        ] {
            assert_eq!(Known::from_id(not_one), None, "{not_one}");
        }
    }

    #[test]
    fn yt_dlp_is_given_a_browser_and_a_file_and_no_address() {
        let args = args(
            Known::Brave,
            Path::new("/run/user/1000/azmusic/b/cookies.txt"),
        );
        assert_eq!(
            args,
            [
                "--ignore-config",
                "--cookies-from-browser",
                "brave",
                "--cookies",
                "/run/user/1000/azmusic/b/cookies.txt",
            ]
        );
        assert!(!args.iter().any(|arg| arg.contains("://")));
    }

    #[test]
    fn only_browsers_with_a_profile_folder_are_found() {
        let scratch = Scratch::new("installed");
        let home = scratch.0.join("home");
        let config = home.join(".config");
        assert_eq!(installed(&home, &config), []);

        std::fs::create_dir_all(home.join(".mozilla/firefox")).unwrap();
        std::fs::create_dir_all(config.join("BraveSoftware/Brave-Browser")).unwrap();
        // A file of the name is no folder of profiles.
        std::fs::write(config.join("chromium"), "").unwrap();
        assert_eq!(installed(&home, &config), [Known::Firefox, Known::Brave]);

        // Firefox as a Flatpak, alone.
        let other = scratch.0.join("other");
        std::fs::create_dir_all(other.join(".var/app/org.mozilla.firefox/.mozilla/firefox"))
            .unwrap();
        assert_eq!(installed(&other, &other.join(".config")), [Known::Firefox]);
    }

    #[test]
    fn the_folder_for_a_reading_is_private_and_goes_with_all_in_it() {
        let scratch = Scratch::new("workplace");
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let dir = {
            let place = Workplace::new(&scratch.private()).unwrap();
            assert_eq!(mode(&scratch.private()), 0o700);
            assert_eq!(mode(&place.dir), 0o700);
            assert_eq!(mode(&place.jar()), 0o600);
            assert_eq!(std::fs::read_to_string(place.jar()).unwrap(), EMPTY_JAR);
            // A second one does not take the first one's place.
            let other = Workplace::new(&scratch.private()).unwrap();
            assert_ne!(other.dir, place.dir);
            // Whatever else is put there goes too.
            std::fs::write(place.dir.join("temporary.sqlite"), "a copy").unwrap();
            place.dir.clone()
        };
        assert!(!dir.exists());
        assert_eq!(scratch.left_behind(), 0);
        // A place that is not a whole path is not used.
        assert!(Workplace::new(Path::new("-relative/place")).is_err());
        assert!(!Path::new("-relative").exists());
    }

    #[test]
    fn what_yt_dlp_did_is_told_in_words_of_our_own() {
        let finished = |said: &str| Ran::Finished(said.to_owned());
        let signed_in = "# Netscape HTTP Cookie File\n\
             .youtube.com\tTRUE\t/\tTRUE\t1900000000\tSID\tsession\n\
             .youtube.com\tTRUE\t/\tTRUE\t1900000000\tSAPISID\tsign/me\n\
             .example.org\tTRUE\t/\tTRUE\t1900000000\tbank\thunter2\n";
        let signed_out = "# Netscape HTTP Cookie File\n\
             .youtube.com\tTRUE\t/\tTRUE\t1900000000\tPREF\tf6=1\n\
             .example.org\tTRUE\t/\tTRUE\t1900000000\tbank\thunter2\n";
        let none = "# Netscape HTTP Cookie File\n# This file is generated by yt-dlp.\n\n";
        let usage = "Extracted 3 cookies from firefox\n\
                     yt-dlp: error: You must provide at least one URL.";

        // Only YouTube's cookies go on, the signing one first.
        assert_eq!(
            judge(finished(usage), Some(signed_in), NOW).as_deref(),
            Ok("SAPISID=sign/me; SID=session")
        );
        assert_eq!(
            judge(finished(usage), Some(signed_out), NOW),
            Err(Failure::NotSignedIn)
        );
        // No cookies for YouTube at all, or none of any kind.
        let others = "# Netscape HTTP Cookie File\n.example.org\tTRUE\t/\tTRUE\t0\tbank\thunter2\n";
        assert_eq!(
            judge(finished(usage), Some(others), NOW),
            Err(Failure::NotSignedIn)
        );
        assert_eq!(
            judge(finished(usage), Some(none), NOW),
            Err(Failure::NotSignedIn)
        );

        // What yt-dlp 2026.12.12 says of a Chromium browser whose key the
        // keyring did not give: the cookies are left out of the file.
        let locked = "Extracting cookies from chromium\n\
                      Extracted 0 cookies from chromium (2 could not be decrypted)\n\
                      WARNING: cannot decrypt v11 cookies: no key found\n\
                      yt-dlp: error: You must provide at least one URL.";
        assert_eq!(
            judge(finished(locked), Some(none), NOW),
            Err(Failure::Locked)
        );
        // Some could not be decrypted, and the sign-in was among the rest.
        assert!(judge(finished(locked), Some(signed_in), NOW).is_ok());

        let no_profile = "Extracting cookies from brave\n\
             ERROR: could not find brave cookies database in \"/home/n/.config/BraveSoftware\"";
        assert_eq!(
            judge(finished(no_profile), Some(EMPTY_JAR), NOW),
            Err(Failure::NoProfile)
        );
        for too_old in [
            "yt-dlp: error: no such option: --cookies-from-browser",
            "yt-dlp: error: unsupported browser specified for cookies: \"whale\". Supported \
             browsers are: chrome, firefox",
        ] {
            assert_eq!(
                judge(finished(too_old), Some(EMPTY_JAR), NOW),
                Err(Failure::YtDlpTooOld)
            );
        }
        // It ran and left the file as it was made, or took it away.
        assert_eq!(
            judge(finished("something new"), Some(EMPTY_JAR), NOW),
            Err(Failure::NothingRead)
        );
        assert_eq!(judge(finished(usage), None, NOW), Err(Failure::NothingRead));

        assert_eq!(judge(Ran::Missing, None, NOW), Err(Failure::YtDlpMissing));
        assert_eq!(judge(Ran::TimedOut, None, NOW), Err(Failure::TimedOut));
    }

    #[test]
    fn every_failure_names_the_browser_and_what_to_do() {
        let failures = [
            Failure::YtDlpMissing,
            Failure::YtDlpBroken("could not be started (permission denied)".into()),
            Failure::YtDlpTooOld,
            Failure::TimedOut,
            Failure::NoProfile,
            Failure::Locked,
            Failure::NotSignedIn,
            Failure::NothingRead,
            Failure::NoPlace,
        ];
        for failure in failures {
            let words = failure.words(Known::Vivaldi);
            assert!(words.contains("Vivaldi"), "{words}");
            assert!(words.ends_with('.'), "{words}");
        }
        // The same words as the notice about a missing or an old yt-dlp.
        assert!(
            Failure::YtDlpMissing
                .words(Known::Firefox)
                .ends_with(GET_YT_DLP)
        );
        assert!(
            Failure::YtDlpTooOld
                .words(Known::Firefox)
                .ends_with(UPDATE_YT_DLP)
        );
    }

    #[tokio::test]
    async fn a_signed_in_browser_gives_youtubes_cookies_and_leaves_nothing() {
        let _alone = ONE_AT_A_TIME.lock().await;
        let scratch = Scratch::new("signed-in");
        // As the real one does, it leaves a copy of the store in its
        // temporary directory if nobody clears up.
        let program = scratch.yt_dlp(&format!(
            "echo 'the whole store' > \"$TMPDIR/temporary.sqlite\"\n{READS_A_SIGNED_IN_BROWSER}"
        ));
        let header = read(&program, &scratch.private(), Known::Firefox, WAIT).await;
        assert_eq!(header.as_deref(), Ok("SAPISID=good; SID=session"));

        let asked = scratch.asked();
        assert_eq!(
            asked[..4],
            [
                "--ignore-config",
                "--cookies-from-browser",
                "firefox",
                "--cookies"
            ]
        );
        assert_eq!(asked.len(), 5, "a file, and no address: {asked:?}");
        // The file and yt-dlp's temporary files were in one private
        // folder, which is gone.
        let jar = PathBuf::from(&asked[4]);
        let tmpdir = std::fs::read_to_string(scratch.0.join("asked.tmpdir")).unwrap();
        assert_eq!(jar.parent(), Some(Path::new(tmpdir.trim())));
        assert!(jar.starts_with(scratch.private()));
        assert!(!jar.exists());
        assert_eq!(scratch.left_behind(), 0);
    }

    #[tokio::test]
    async fn the_file_stays_private_while_yt_dlp_fills_it() {
        let _alone = ONE_AT_A_TIME.lock().await;
        let scratch = Scratch::new("modes");
        let seen = scratch.0.join("modes");
        let program = scratch.yt_dlp(&format!(
            "stat -c '%a' \"$jar\" \"$(dirname \"$jar\")\" > '{}'\n{READS_A_SIGNED_IN_BROWSER}",
            seen.display()
        ));
        assert!(
            read(&program, &scratch.private(), Known::Firefox, WAIT)
                .await
                .is_ok()
        );
        assert_eq!(std::fs::read_to_string(seen).unwrap(), "600\n700\n");
    }

    #[tokio::test]
    async fn failures_leave_nothing_behind_either() {
        let _alone = ONE_AT_A_TIME.lock().await;
        let scratch = Scratch::new("failures");
        let read_with = async |script: &str| {
            let program = scratch.yt_dlp(script);
            let outcome = read(&program, &scratch.private(), Known::Chromium, WAIT).await;
            assert_eq!(scratch.left_behind(), 0, "{script}");
            outcome
        };

        // No profile: an error and the file untouched.
        let no_profile = "echo 'ERROR: could not find chromium cookies database in \"/x\"' >&2\n\
                          exit 1";
        assert_eq!(read_with(no_profile).await, Err(Failure::NoProfile));

        // Encrypted, and no key: an emptied file, with half a copy of the
        // store left in the temporary directory.
        let locked = "echo half > \"$TMPDIR/temporary.sqlite\"\n\
                      printf '# Netscape HTTP Cookie File\\n\\n' > \"$jar\"\n\
                      echo 'WARNING: cannot decrypt v11 cookies: no key found' >&2\n\
                      echo 'yt-dlp: error: You must provide at least one URL.' >&2\n\
                      exit 2";
        assert_eq!(read_with(locked).await, Err(Failure::Locked));

        // One that removes the file it was given.
        assert_eq!(
            read_with("rm \"$jar\"; exit 2").await,
            Err(Failure::NothingRead)
        );

        // No yt-dlp at all.
        let missing = scratch.0.join("not-there").join("yt-dlp");
        assert_eq!(
            read(&missing, &scratch.private(), Known::Chromium, WAIT).await,
            Err(Failure::YtDlpMissing)
        );
        assert_eq!(scratch.left_behind(), 0);
    }

    #[tokio::test]
    async fn a_yt_dlp_that_never_finishes_is_ended_and_cleared_up_after() {
        let _alone = ONE_AT_A_TIME.lock().await;
        let scratch = Scratch::new("hung");
        // It has written cookies and a copy of the store, and then waits,
        // as it would for a keyring nobody unlocks.
        let pid = scratch.0.join("pid");
        let program = scratch.yt_dlp(&format!(
            "echo $$ > '{}'\n\
             echo 'the whole store' > \"$TMPDIR/temporary.sqlite\"\n\
             printf '.youtube.com\\tTRUE\\t/\\tTRUE\\t0\\tSAPISID\\tgood\\n' >> \"$jar\"\n\
             exec sleep 30",
            pid.display()
        ));
        let started = std::time::Instant::now();
        let outcome = read(
            &program,
            &scratch.private(),
            Known::Chrome,
            Duration::from_millis(300),
        )
        .await;
        assert_eq!(outcome, Err(Failure::TimedOut));
        assert!(started.elapsed() < Duration::from_secs(10));
        assert_eq!(scratch.left_behind(), 0);
        // And it is gone, not left to write the file again.
        let pid = std::fs::read_to_string(pid).unwrap();
        assert!(!Path::new("/proc").join(pid.trim()).exists());
    }
}
