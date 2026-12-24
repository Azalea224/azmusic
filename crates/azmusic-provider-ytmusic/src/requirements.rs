// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Whether yt-dlp and the JavaScript runtime it needs are there.
//!
//! azmusic does not ship yt-dlp and does not download it (decision record
//! 8); it says what is missing and how to get it. This is where that is
//! found out, by running the programs and reading what they print about
//! themselves. Nothing here asks YouTube, or any other address, anything.
//!
//! azmusic starts `yt-dlp` as it is found on `PATH`, with yt-dlp's own
//! configuration files in force and no `--js-runtimes` option of its own.
//! Which runtime that yt-dlp would use is therefore yt-dlp's to say: a
//! configuration file may enable node or switch every runtime off, and a
//! runtime may sit somewhere other than `PATH` (yt-dlp also looks beside
//! its own Python). So the check asks yt-dlp, which lists the runtimes it
//! can use at the top of its `--verbose` output, and looks for `deno`
//! itself only when yt-dlp is not there to ask. deno is the one runtime
//! yt-dlp enables without being told.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use azmusic_provider::{Requirement, RequirementState};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;

/// The oldest yt-dlp that can be expected to play anything from YouTube.
///
/// 2025.11.12 is the release that began running YouTube's player code in
/// an external JavaScript runtime ("An external JavaScript runtime is now
/// required for full YouTube support", in its release notes). Releases
/// before it used an interpreter of yt-dlp's own, which YouTube's player
/// outgrew; they also say nothing about runtimes, so they could not be
/// checked for one. Raise this when YouTube makes an older release than
/// some later one useless for good.
const OLDEST_YT_DLP: DateVersion = DateVersion {
    year: 2025,
    month: 11,
    day: 12,
};

/// How old a yt-dlp gets before the user is told it is getting old. yt-dlp
/// warns about itself at the same age, since a stable release comes out at
/// least this often, and YouTube changes more often than that.
const GETTING_OLD_DAYS: i64 = 90;

/// How long a program gets to say which version it is. Far more than a
/// working one takes, cold from a slow disk included; a program that hangs
/// must not leave the check hanging.
const VERSION_WAIT: Duration = Duration::from_secs(10);

/// How long yt-dlp gets to list its runtimes. Longer, because it loads all
/// of itself and asks each runtime for its version first.
const RUNTIMES_WAIT: Duration = Duration::from_secs(20);

/// What yt-dlp is for, in the user's words.
const YT_DLP_PURPOSE: &str = "Finds the audio of each song";

/// What the runtime is for.
const RUNTIME_PURPOSE: &str = "Runs YouTube's player code for yt-dlp";

/// How to get yt-dlp. Also the end of the error a song gives when yt-dlp
/// is not there, so the two say the same.
pub(crate) const GET_YT_DLP: &str = "Install yt-dlp from your distribution's packages, or as \
     https://github.com/yt-dlp/yt-dlp#installation describes. azmusic uses the one it finds \
     on your PATH and does not download it.";

/// How to get a newer one. Also the end of what reading a browser's
/// cookies says of a yt-dlp too old for it.
pub(crate) const UPDATE_YT_DLP: &str = "Update yt-dlp through your distribution's packages, or with \
     `yt-dlp -U` if you installed yt-dlp's own program.";

const GET_DENO: &str = "Install deno from your distribution's packages, or from \
     https://deno.com. yt-dlp finds it by itself. It can use node, bun or QuickJS instead, \
     but only if its own configuration file names one with --js-runtimes.";

/// A yt-dlp version, which is the date of the release.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct DateVersion {
    year: i64,
    month: i64,
    day: i64,
}

impl DateVersion {
    /// Reads `2026.11.03`, and `2026.11.03.232817` as a nightly build
    /// calls itself. `None` for anything that is not a date.
    fn parse(text: &str) -> Option<Self> {
        let mut parts = text.trim().split('.').map(str::parse::<i64>);
        let version = Self {
            year: parts.next()?.ok()?,
            month: parts.next()?.ok()?,
            day: parts.next()?.ok()?,
        };
        let sensible = (2000..=9999).contains(&version.year)
            && (1..=12).contains(&version.month)
            && (1..=31).contains(&version.day);
        sensible.then_some(version)
    }

    /// Days from 1 January 1970 to this date (the usual civil calendar
    /// arithmetic, with the year counted from March).
    fn days_since_epoch(self) -> i64 {
        let year = if self.month <= 2 {
            self.year - 1
        } else {
            self.year
        };
        let era = year.div_euclid(400);
        let year_of_era = year.rem_euclid(400);
        let month = (self.month + 9) % 12;
        let day_of_year = (153 * month + 2) / 5 + self.day - 1;
        let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
        era * 146_097 + day_of_era - 719_468
    }
}

/// What came of running a program.
#[derive(Debug, PartialEq, Eq)]
enum Ran {
    /// There is no such program.
    Missing,
    /// It is there and could not be started, or never answered. The words
    /// say which, and follow "it".
    Failed(String),
    /// It ran to its end.
    Finished {
        /// Whether it said it succeeded.
        success: bool,
        /// What it printed.
        stdout: String,
        /// What it printed about problems.
        stderr: String,
    },
}

/// The most that is read of what a program prints, on each of its two
/// outputs. `yt-dlp --verbose` says a few dozen lines; one that prints
/// without end is not given the memory to do it in.
const SAID_LIMIT: u64 = 256 * 1024;

/// Runs a program with nothing to read, for no longer than `wait`.
async fn run(program: &Path, args: &[&str], wait: Duration) -> Ran {
    let started = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // A group of its own, so that what it starts can be ended with it.
        .process_group(0)
        // Ended with the wait, not left behind.
        .kill_on_drop(true)
        .spawn();
    let mut child = match started {
        Ok(child) => child,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ran::Missing,
        Err(error) => return Ran::Failed(format!("could not be started: {error}")),
    };
    let group = child.id();
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let finished = async {
        let (stdout, stderr) = tokio::join!(said(stdout), said(stderr));
        (child.wait().await, stdout, stderr)
    };
    match tokio::time::timeout(wait, finished).await {
        Err(_) => {
            // yt-dlp asks each JavaScript runtime for its version, and a
            // runtime that hangs is what keeps it: both go.
            end_group(group);
            Ran::Failed(format!("did not answer within {} seconds", wait.as_secs()))
        }
        Ok((Err(error), ..)) => Ran::Failed(format!("could not be waited for: {error}")),
        Ok((Ok(status), stdout, stderr)) => Ran::Finished {
            success: status.success(),
            stdout,
            stderr,
        },
    }
}

/// What a program printed on one of its outputs, as far as
/// [`SAID_LIMIT`]. The output is closed after that: a program still
/// talking is not waited on for room to talk in.
async fn said(output: Option<impl AsyncRead + Unpin>) -> String {
    let mut bytes = Vec::new();
    if let Some(output) = output {
        let _ = output.take(SAID_LIMIT).read_to_end(&mut bytes).await;
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Ends the process group a program was started as the leader of
/// (`process_group(0)`), which takes what it started with it. `leader` is
/// the program's id while it has not been waited for: until then the
/// number cannot have gone to another program.
pub(crate) fn end_group(leader: Option<u32>) {
    let group = leader
        .and_then(|id| i32::try_from(id).ok())
        .and_then(rustix::process::Pid::from_raw);
    if let Some(group) = group {
        // It may have gone by itself a moment ago, which is no failure.
        let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
    }
}

/// The last thing a program printed, cut short: why it failed, most often.
fn last_line(text: &str) -> &str {
    const LIMIT: usize = 200;
    let line = text
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .unwrap_or("it printed nothing");
    match line.char_indices().nth(LIMIT) {
        Some((end, _)) => &line[..end],
        None => line,
    }
}

/// Where a program started by name would be found: the first directory of
/// `path` holding a file of that name that may be run. A name with a
/// directory in it is taken as it is.
fn locate(program: &Path, path: Option<&OsStr>) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let runnable = |candidate: &Path| {
        std::fs::metadata(candidate)
            .is_ok_and(|found| found.is_file() && found.permissions().mode() & 0o111 != 0)
    };
    if program.components().count() > 1 {
        return runnable(program).then(|| program.to_path_buf());
    }
    std::env::split_paths(path?)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(program))
        .find(|candidate| runnable(candidate))
}

/// One runtime, as yt-dlp lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Runtime {
    /// `deno`, `node`, `quickjs`, `quickjs-ng` or `bun`.
    name: String,
    /// Its version, when yt-dlp could tell.
    version: Option<String>,
    /// Whether yt-dlp will use it. It does not use one it marks as
    /// unsupported, which is one too old for it.
    usable: bool,
}

/// What yt-dlp said about its runtimes.
#[derive(Debug, PartialEq, Eq)]
enum Runtimes {
    /// Nothing: its output has no such line.
    NotSaid,
    /// That they are switched off, which only its own configuration does.
    Disabled,
    /// These, which is none when it found none.
    Listed(Vec<Runtime>),
}

/// Finds the runtimes in the top of yt-dlp's `--verbose` output. The line
/// reads `[debug] JS runtimes: deno-2.5.1, node-18.0.0 (unsupported)`,
/// or `none`, or `none (disabled)`.
fn runtimes_said(output: &str) -> Runtimes {
    let Some(list) = output
        .lines()
        .find_map(|line| line.trim().strip_prefix("[debug] JS runtimes:"))
        .map(str::trim)
    else {
        return Runtimes::NotSaid;
    };
    if list == "none (disabled)" {
        return Runtimes::Disabled;
    }
    if list == "none" {
        return Runtimes::Listed(Vec::new());
    }
    let runtimes = list
        .split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .filter_map(|entry| {
            // A name yt-dlp was given and does not know is no runtime.
            if entry.ends_with("(unknown)") {
                return None;
            }
            let (entry, usable) = match entry.strip_suffix("(unsupported)") {
                Some(entry) => (entry.trim(), false),
                None => (entry, true),
            };
            // The version follows the first hyphen that a digit follows:
            // `quickjs-ng-0.10.1` is quickjs-ng. One that could not be
            // read is `deno-unknown`.
            let split = entry
                .char_indices()
                .find(|(at, c)| {
                    *c == '-' && entry[at + 1..].starts_with(|next: char| next.is_ascii_digit())
                })
                .map(|(at, _)| at);
            let (name, version) = match split {
                Some(at) => (&entry[..at], Some(entry[at + 1..].to_owned())),
                None => (entry.strip_suffix("-unknown").unwrap_or(entry), None),
            };
            Some(Runtime {
                name: name.to_owned(),
                version,
                usable,
            })
        })
        .collect();
    Runtimes::Listed(runtimes)
}

/// yt-dlp's order of preference among the runtimes it can use.
fn preference(name: &str) -> usize {
    ["deno", "node", "quickjs", "quickjs-ng", "bun"]
        .iter()
        .position(|known| *known == name)
        .unwrap_or(usize::MAX)
}

/// The program a runtime is started as.
fn runtime_program(name: &str) -> &str {
    match name {
        "quickjs" | "quickjs-ng" => "qjs",
        other => other,
    }
}

/// One look at what playback needs.
#[derive(Debug)]
pub(crate) struct Check<'a> {
    /// The yt-dlp to ask, as azmusic starts it.
    pub(crate) yt_dlp: &'a Path,
    /// The deno to look for when yt-dlp cannot be asked.
    pub(crate) deno: &'a Path,
    /// Where programs started by name are looked for: `PATH`.
    pub(crate) path: Option<&'a OsStr>,
    /// The time, for telling how old a yt-dlp is.
    pub(crate) now: SystemTime,
}

impl Check<'_> {
    /// yt-dlp first, then the runtime it would use.
    pub(crate) async fn run(&self) -> Vec<Requirement> {
        let (yt_dlp, ask_it) = self.yt_dlp().await;
        let said = if ask_it {
            self.runtimes().await
        } else {
            Runtimes::NotSaid
        };
        let runtime = match said {
            Runtimes::NotSaid => self.deno().await,
            Runtimes::Disabled => Requirement {
                name: "deno".into(),
                purpose: RUNTIME_PURPOSE.into(),
                state: RequirementState::Missing,
                version: None,
                location: None,
                note: None,
                advice: "yt-dlp's own configuration file switches its JavaScript runtimes \
                         off (--no-js-runtimes). Take that line out, or name a runtime after \
                         it with --js-runtimes."
                    .into(),
            },
            Runtimes::Listed(runtimes) => self.chosen(&runtimes),
        };
        vec![yt_dlp, runtime]
    }

    /// How yt-dlp stands, and whether it is worth asking about runtimes.
    async fn yt_dlp(&self) -> (Requirement, bool) {
        let location = locate(self.yt_dlp, self.path);
        let mut requirement = Requirement {
            name: "yt-dlp".into(),
            purpose: YT_DLP_PURPOSE.into(),
            state: RequirementState::Ok,
            version: None,
            location,
            note: None,
            advice: String::new(),
        };
        let broken = |mut requirement: Requirement, how: String| {
            requirement.state = RequirementState::Broken;
            requirement.advice = format!(
                "yt-dlp is there and {how}. Reinstall it: {}",
                lower_first(GET_YT_DLP)
            );
            (requirement, false)
        };
        let version = match run(self.yt_dlp, &["--version"], VERSION_WAIT).await {
            Ran::Missing => {
                requirement.state = RequirementState::Missing;
                requirement.location = None;
                requirement.advice = GET_YT_DLP.into();
                return (requirement, false);
            }
            Ran::Failed(how) => return broken(requirement, how),
            Ran::Finished {
                success: true,
                stdout,
                ..
            } if !stdout.trim().is_empty() => stdout.trim().to_owned(),
            Ran::Finished { stderr, .. } => {
                return broken(
                    requirement,
                    format!("does not run ({})", last_line(&stderr)),
                );
            }
        };
        requirement.version = Some(version.clone());
        // A build that does not call itself by a date is somebody's own;
        // it is left to them.
        let Some(date) = DateVersion::parse(&version) else {
            return (requirement, true);
        };
        if date < OLDEST_YT_DLP {
            requirement.state = RequirementState::TooOld;
            requirement.advice = format!(
                "yt-dlp {version} is from before YouTube's player needed a JavaScript runtime \
                 to be read, and cannot play from it any more. {UPDATE_YT_DLP}"
            );
            return (requirement, false);
        }
        let today = self
            .now
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_secs() / 86_400);
        let age = i64::try_from(today).unwrap_or(i64::MAX) - date.days_since_epoch();
        if age > GETTING_OLD_DAYS {
            requirement.note = Some(format!(
                "yt-dlp {version} is more than {GETTING_OLD_DAYS} days old. YouTube changes \
                 often and an old yt-dlp stops working; if songs fail to play, update it."
            ));
        }
        (requirement, true)
    }

    /// Asks yt-dlp which runtimes it can use. It is given no address, so
    /// it prints what it is and what it found, says that an address is
    /// missing, and stops. The cookie options keep a configuration file
    /// that reads a browser's cookies from doing so for this.
    async fn runtimes(&self) -> Runtimes {
        let args = ["--verbose", "--no-cookies-from-browser", "--no-cookies"];
        match run(self.yt_dlp, &args, RUNTIMES_WAIT).await {
            Ran::Finished { stdout, stderr, .. } => match runtimes_said(&stderr) {
                Runtimes::NotSaid => runtimes_said(&stdout),
                said => said,
            },
            Ran::Missing | Ran::Failed(_) => Runtimes::NotSaid,
        }
    }

    /// The runtime yt-dlp would use of the ones it listed, or what is
    /// wrong when there is none it would.
    fn chosen(&self, runtimes: &[Runtime]) -> Requirement {
        let best = |usable: bool| {
            runtimes
                .iter()
                .filter(|runtime| runtime.usable == usable)
                .min_by_key(|runtime| preference(&runtime.name))
        };
        let Some(runtime) = best(true).or_else(|| best(false)) else {
            return Requirement {
                name: "deno".into(),
                purpose: RUNTIME_PURPOSE.into(),
                state: RequirementState::Missing,
                version: None,
                location: None,
                note: None,
                advice: GET_DENO.into(),
            };
        };
        let program = Path::new(runtime_program(&runtime.name));
        let (state, advice) = if runtime.usable {
            (RequirementState::Ok, String::new())
        } else {
            let update = match &runtime.version {
                Some(version) => format!(
                    "yt-dlp does not use {} {version}: it is too old for it.",
                    runtime.name
                ),
                None => format!("yt-dlp does not use this {}.", runtime.name),
            };
            (
                RequirementState::TooOld,
                format!(
                    "{update} Update {} through your distribution's packages, or from where \
                     you got it.",
                    runtime.name
                ),
            )
        };
        Requirement {
            name: runtime.name.clone(),
            purpose: RUNTIME_PURPOSE.into(),
            state,
            version: runtime.version.clone(),
            location: locate(program, self.path),
            note: None,
            advice,
        }
    }

    /// Looks for deno without yt-dlp's help. Whether its version suits a
    /// yt-dlp that is not there to say cannot be known, so one that
    /// answers is taken as good.
    async fn deno(&self) -> Requirement {
        let mut requirement = Requirement {
            name: "deno".into(),
            purpose: RUNTIME_PURPOSE.into(),
            state: RequirementState::Ok,
            version: None,
            location: locate(self.deno, self.path),
            note: None,
            advice: String::new(),
        };
        match run(self.deno, &["--version"], VERSION_WAIT).await {
            Ran::Missing => {
                requirement.state = RequirementState::Missing;
                requirement.location = None;
                requirement.advice = GET_DENO.into();
            }
            Ran::Failed(how) => {
                requirement.state = RequirementState::Broken;
                requirement.advice = format!("deno is there and {how}. Reinstall it.");
            }
            Ran::Finished {
                success: true,
                stdout,
                ..
            } => {
                // `deno 2.5.1 (stable, release, x86_64-unknown-linux-gnu)`
                requirement.version = stdout
                    .lines()
                    .find_map(|line| line.strip_prefix("deno "))
                    .and_then(|rest| rest.split_whitespace().next())
                    .map(str::to_owned);
            }
            Ran::Finished { stderr, .. } => {
                requirement.state = RequirementState::Broken;
                requirement.advice = format!(
                    "deno is there and does not run ({}). Reinstall it.",
                    last_line(&stderr)
                );
            }
        }
        requirement
    }
}

/// A sentence made to follow a colon.
fn lower_first(sentence: &str) -> String {
    let mut letters = sentence.chars();
    match letters.next() {
        Some(first) => first.to_lowercase().chain(letters).collect(),
        None => String::new(),
    }
}

/// Looks at the yt-dlp azmusic would start, and the runtime it would use.
pub(crate) async fn check(yt_dlp: &Path) -> Vec<Requirement> {
    let path = std::env::var_os("PATH");
    Check {
        yt_dlp,
        deno: Path::new("deno"),
        path: path.as_deref(),
        now: SystemTime::now(),
    }
    .run()
    .await
}

/// Held by every test of this crate that starts a program, so that one
/// test at a time writes its stand-ins and runs them. A program file that
/// is open for writing in one thread at the moment another thread starts
/// any program cannot be run ("text file busy").
#[cfg(test)]
pub(crate) static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use azmusic_provider::testkit::check_requirements;

    use super::*;

    /// A scratch directory of stand-ins for the programs, gone when dropped.
    struct StandIns(PathBuf);

    impl StandIns {
        fn new(test: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "azmusic-requirements-{test}-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        /// A program of this name that runs `script` under `/bin/sh`.
        fn program(&self, name: &str, script: &str) -> PathBuf {
            let path = self.0.join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            path
        }

        /// A yt-dlp of this version that lists these runtimes, as the real
        /// one prints them: the version on standard output, the rest on
        /// standard error, and a failure for want of an address.
        fn yt_dlp(&self, version: &str, runtimes: Option<&str>) -> PathBuf {
            let runtimes = runtimes
                .map(|list| format!("echo '[debug] JS runtimes: {list}' >&2"))
                .unwrap_or_default();
            self.program(
                "yt-dlp",
                &format!(
                    "if [ \"$1\" = --version ]; then echo {version}; exit 0; fi\n\
                     echo \"[debug] Command-line config: $*\" >&2\n\
                     echo '[debug] yt-dlp version stable@{version}' >&2\n\
                     {runtimes}\n\
                     echo 'yt-dlp: error: You must provide at least one URL.' >&2\n\
                     exit 2"
                ),
            )
        }

        fn missing(&self, name: &str) -> PathBuf {
            self.0.join("not-there").join(name)
        }
    }

    impl Drop for StandIns {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// 1 December 2026.
    fn now() -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_796_083_200)
    }

    async fn look(yt_dlp: &Path, deno: &Path, dir: &StandIns) -> (Requirement, Requirement) {
        let path = dir.0.clone().into_os_string();
        let found = Check {
            yt_dlp,
            deno,
            path: Some(&path),
            now: now(),
        }
        .run()
        .await;
        // Whatever the computer has, the answer can be shown as it is.
        check_requirements(&found);
        let [yt_dlp, runtime] = <[Requirement; 2]>::try_from(found).expect("two requirements");
        (yt_dlp, runtime)
    }

    #[test]
    fn reads_versions_that_are_dates() {
        let version = |year, month, day| DateVersion { year, month, day };
        assert_eq!(DateVersion::parse("2026.11.03"), Some(version(2026, 11, 3)));
        assert_eq!(
            DateVersion::parse("2026.11.03.232817\n"),
            Some(version(2026, 11, 3))
        );
        assert_eq!(DateVersion::parse("2026.13.01"), None);
        assert_eq!(DateVersion::parse("1.2.3"), None);
        assert_eq!(DateVersion::parse("my own build"), None);
        assert_eq!(DateVersion::parse(""), None);
        assert!(version(2025, 11, 11) < OLDEST_YT_DLP);
        assert!(version(2025, 11, 12) >= OLDEST_YT_DLP);
    }

    #[test]
    fn counts_the_days_to_a_date() {
        let days = |year, month, day| DateVersion { year, month, day }.days_since_epoch();
        assert_eq!(days(1970, 1, 1), 0);
        assert_eq!(days(1970, 3, 1), 59);
        assert_eq!(days(2000, 2, 29), 11_016);
        assert_eq!(days(2000, 3, 1), 11_017);
        // The day `now` falls on.
        assert_eq!(days(2026, 12, 1), 1_796_083_200 / 86_400);
    }

    #[test]
    fn reads_the_runtimes_yt_dlp_lists() {
        let runtime = |name: &str, version: Option<&str>, usable| Runtime {
            name: name.into(),
            version: version.map(str::to_owned),
            usable,
        };
        let header = "[debug] Command-line config: ['--verbose']\n\
                      [debug] Optional libraries: requests-2.32.5, yt_dlp_ejs-0.9.0\n\
                      [debug] JS runtimes: bun-1.0.0 (unsupported), deno-2.9.10, quickjs-ng-0.10.1\n\
                      [debug] Proxy map: {}\n";
        assert_eq!(
            runtimes_said(header),
            Runtimes::Listed(vec![
                runtime("bun", Some("1.0.0"), false),
                runtime("deno", Some("2.9.10"), true),
                runtime("quickjs-ng", Some("0.10.1"), true),
            ])
        );
        assert_eq!(
            runtimes_said("[debug] JS runtimes: none\n"),
            Runtimes::Listed(Vec::new())
        );
        assert_eq!(
            runtimes_said("[debug] JS runtimes: none (disabled)\n"),
            Runtimes::Disabled
        );
        // A version that could not be read, and a name yt-dlp does not know.
        assert_eq!(
            runtimes_said("[debug] JS runtimes: deno-unknown, spidermonkey (unknown)"),
            Runtimes::Listed(vec![runtime("deno", None, true)])
        );
        assert_eq!(
            runtimes_said("[debug] exe versions: ffmpeg 8.0\n"),
            Runtimes::NotSaid
        );
        assert_eq!(runtimes_said(""), Runtimes::NotSaid);
    }

    #[test]
    fn finds_a_program_the_way_starting_it_would() {
        let dir = StandIns::new("locate");
        let other = dir.0.join("other");
        std::fs::create_dir_all(&other).unwrap();
        let program = dir.program("yt-dlp", "true");
        // A file of the name that may not be run is passed over.
        std::fs::write(other.join("yt-dlp"), "not a program").unwrap();
        std::fs::set_permissions(other.join("yt-dlp"), std::fs::Permissions::from_mode(0o644))
            .unwrap();
        let path = std::env::join_paths([&other, &dir.0]).unwrap();
        assert_eq!(
            locate(Path::new("yt-dlp"), Some(&path)),
            Some(program.clone())
        );
        assert_eq!(locate(Path::new("deno"), Some(&path)), None);
        assert_eq!(locate(Path::new("yt-dlp"), None), None);
        // A name with a directory in it is not looked for anywhere else.
        assert_eq!(locate(&program, None), Some(program));
        assert_eq!(locate(&dir.missing("yt-dlp"), Some(&path)), None);
    }

    #[tokio::test]
    async fn a_current_yt_dlp_with_deno_is_all_that_is_needed() {
        let _alone = ONE_AT_A_TIME.lock().await;
        let dir = StandIns::new("current");
        let program = dir.yt_dlp("2026.11.03", Some("deno-2.9.10"));
        let deno = dir.program("deno", "exit 1");
        let (yt_dlp, runtime) = look(&program, &dir.missing("deno"), &dir).await;
        assert_eq!(yt_dlp.name, "yt-dlp");
        assert_eq!(yt_dlp.state, RequirementState::Ok);
        assert_eq!(yt_dlp.version.as_deref(), Some("2026.11.03"));
        assert_eq!(yt_dlp.location, Some(program));
        assert_eq!(yt_dlp.note, None);
        // yt-dlp's word is taken: the deno given to look for is not run.
        assert_eq!(runtime.name, "deno");
        assert_eq!(runtime.state, RequirementState::Ok);
        assert_eq!(runtime.version.as_deref(), Some("2.9.10"));
        assert_eq!(runtime.location, Some(deno));
    }

    #[tokio::test]
    async fn a_missing_yt_dlp_is_said_to_be_missing_with_how_to_get_it() {
        let _alone = ONE_AT_A_TIME.lock().await;
        let dir = StandIns::new("missing");
        let (yt_dlp, runtime) = look(&dir.missing("yt-dlp"), &dir.missing("deno"), &dir).await;
        assert_eq!(yt_dlp.state, RequirementState::Missing);
        assert_eq!(yt_dlp.version, None);
        assert_eq!(yt_dlp.advice, GET_YT_DLP);
        // With nobody to ask, deno is looked for directly, and is missing
        // too: both are said at once.
        assert_eq!(runtime.name, "deno");
        assert_eq!(runtime.state, RequirementState::Missing);
        assert_eq!(runtime.advice, GET_DENO);
    }

    #[tokio::test]
    async fn without_yt_dlp_a_deno_that_is_there_is_found() {
        let _alone = ONE_AT_A_TIME.lock().await;
        let dir = StandIns::new("deno-alone");
        let deno = dir.program(
            "deno",
            "echo 'deno 2.9.10 (stable, release, x86_64-unknown-linux-gnu)'; echo 'v8 15.8'",
        );
        let (yt_dlp, runtime) = look(&dir.missing("yt-dlp"), &deno, &dir).await;
        assert_eq!(yt_dlp.state, RequirementState::Missing);
        assert_eq!(runtime.state, RequirementState::Ok);
        assert_eq!(runtime.version.as_deref(), Some("2.9.10"));
        assert_eq!(runtime.location, Some(deno));
    }

    #[tokio::test]
    async fn a_yt_dlp_from_before_the_runtime_is_too_old() {
        let _alone = ONE_AT_A_TIME.lock().await;
        let dir = StandIns::new("too-old");
        let program = dir.yt_dlp("2025.06.30", None);
        let (yt_dlp, runtime) = look(&program, &dir.missing("deno"), &dir).await;
        assert_eq!(yt_dlp.state, RequirementState::TooOld);
        assert_eq!(yt_dlp.version.as_deref(), Some("2025.06.30"));
        assert!(yt_dlp.advice.contains("Update yt-dlp"), "{}", yt_dlp.advice);
        assert_eq!(runtime.state, RequirementState::Missing);
    }

    #[tokio::test]
    async fn a_yt_dlp_months_old_works_and_is_remarked_on() {
        let _alone = ONE_AT_A_TIME.lock().await;
        let dir = StandIns::new("getting-old");
        // Ninety days before `now` is 2 September 2026.
        for (version, remarked) in [("2026.09.02", false), ("2026.09.01", true)] {
            let program = dir.yt_dlp(version, Some("deno-2.9.10"));
            let (yt_dlp, _) = look(&program, &dir.missing("deno"), &dir).await;
            assert_eq!(yt_dlp.state, RequirementState::Ok, "{version}");
            assert_eq!(yt_dlp.note.is_some(), remarked, "{version}");
        }
        // Somebody's own build is not judged by a date it does not have.
        let program = dir.yt_dlp("my-own-build", Some("deno-2.9.10"));
        let (yt_dlp, _) = look(&program, &dir.missing("deno"), &dir).await;
        assert_eq!(yt_dlp.state, RequirementState::Ok);
        assert_eq!(yt_dlp.note, None);
    }

    #[tokio::test]
    async fn yt_dlp_says_which_runtime_it_would_use() {
        let _alone = ONE_AT_A_TIME.lock().await;
        let dir = StandIns::new("runtimes");
        let runtime = async |list: &str| {
            let program = dir.yt_dlp("2026.11.03", Some(list));
            look(&program, &dir.missing("deno"), &dir).await.1
        };

        // None found: deno is what to install.
        let none = runtime("none").await;
        assert_eq!(
            (none.name.as_str(), none.state),
            ("deno", RequirementState::Missing)
        );
        assert_eq!(none.advice, GET_DENO);

        // Switched off in yt-dlp's own configuration.
        let disabled = runtime("none (disabled)").await;
        assert_eq!(disabled.state, RequirementState::Missing);
        assert!(disabled.advice.contains("--no-js-runtimes"));

        // Only one it will not use: too old.
        let old = runtime("deno-1.46.0 (unsupported)").await;
        assert_eq!(
            (old.name.as_str(), old.state),
            ("deno", RequirementState::TooOld)
        );
        assert_eq!(old.version.as_deref(), Some("1.46.0"));
        assert!(old.advice.contains("Update deno"), "{}", old.advice);

        // An old deno beside a node it was told to use: node is used.
        let node = runtime("deno-1.46.0 (unsupported), node-24.1.0").await;
        assert_eq!(
            (node.name.as_str(), node.state),
            ("node", RequirementState::Ok)
        );

        // Both usable: deno comes first, whatever the order listed.
        let both = runtime("bun-1.3.0, deno-2.9.10, node-24.1.0").await;
        assert_eq!(both.name, "deno");
    }

    #[tokio::test]
    async fn a_yt_dlp_that_says_nothing_of_runtimes_has_deno_looked_for() {
        let _alone = ONE_AT_A_TIME.lock().await;
        let dir = StandIns::new("silent");
        let program = dir.yt_dlp("2026.11.03", None);
        let deno = dir.program("deno", "echo 'deno 2.9.10 (stable)'");
        let (yt_dlp, runtime) = look(&program, &deno, &dir).await;
        assert_eq!(yt_dlp.state, RequirementState::Ok);
        assert_eq!(runtime.state, RequirementState::Ok);
        assert_eq!(runtime.version.as_deref(), Some("2.9.10"));
    }

    #[tokio::test]
    async fn a_yt_dlp_that_does_not_run_is_broken_not_missing() {
        let _alone = ONE_AT_A_TIME.lock().await;
        let dir = StandIns::new("broken");
        let program = dir.program(
            "yt-dlp",
            "echo 'Traceback (most recent call last):' >&2\n\
             echo \"ModuleNotFoundError: No module named 'yt_dlp'\" >&2\n\
             exit 1",
        );
        let (yt_dlp, _) = look(&program, &dir.missing("deno"), &dir).await;
        assert_eq!(yt_dlp.state, RequirementState::Broken);
        assert_eq!(yt_dlp.location, Some(program));
        assert!(
            yt_dlp.advice.contains("No module named 'yt_dlp'"),
            "{}",
            yt_dlp.advice
        );
    }

    #[tokio::test]
    async fn a_program_that_never_answers_is_given_up_on() {
        let _alone = ONE_AT_A_TIME.lock().await;
        let dir = StandIns::new("hung");
        let program = dir.program("yt-dlp", "exec sleep 30");
        let started = std::time::Instant::now();
        let ran = run(&program, &["--version"], Duration::from_millis(200)).await;
        assert_eq!(ran, Ran::Failed("did not answer within 0 seconds".into()));
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
