// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Saving a song as a file, by running streamrip.
//!
//! streamrip (`rip`, <https://github.com/nathom/streamrip>) is to saving
//! what TIDAL Hi-Fi is to playing: a program the user installs, signs in
//! to and updates. azmusic does not bring it along or download it, and
//! looks for it only when a song is to be saved. It hands streamrip the
//! track's number, a folder and a quality, and **nothing about the
//! account**: no token, no application id, no secret. The sign-in is
//! streamrip's own, made by the user in streamrip and kept in its
//! configuration. azmusic looks in that file for one thing, whether there
//! is a sign-in at all, and keeps nothing of it.
//!
//! What streamrip prints can carry addresses and account details. It is
//! read for a few known phrases ([`Signs`]) as it goes by, and none of it
//! is kept, logged or shown: every failure is one of the sentences below.
//!
//! # What this was written from
//!
//! The README and the source of streamrip 2.2.0 (12 March 2026), read on
//! GitHub on 25 December 2026: `rip/cli.py`, `rip/main.py`,
//! `rip/prompter.py`, `config.py`, `config.toml`, `converter.py`,
//! `client/tidal.py`, `client/downloadable.py`, `media/track.py` and
//! `media/artwork.py`. Tidal has never been met, and the tests run
//! stand-ins written from the same reading. On 26 December 2026 the
//! command line below was given to streamrip 2.2.0 itself, with no
//! network and no account: it took every option, and failed asking
//! Tidal's sign-in host with the words [`Signs`] takes for "not
//! reached". No song has been saved with it here. What this counts on:
//!
//! - `rip [options] id tidal track <number>` saves one track. `rip url`
//!   does the same, but also asks PyPI for a newer streamrip.
//! - The options before the command win over the configuration for that
//!   one run: `--config-path`, `--folder`, `--quality`, `--no-db` (a song
//!   saved before is fetched again) and `--no-progress`.
//! - The song goes straight into the folder as
//!   `01. Artist - Title.flac`, with `cover.jpg` beside it. The user's
//!   configuration may put it into a folder of its own
//!   (`add_singles_to_folder`), or that into one called `Tidal`
//!   (`source_subdirectories`), name it otherwise, leave the cover out or
//!   convert the song (`mp3`, `ogg`, `opus`, `m4a`). So the file is looked
//!   for, not expected at a name.
//! - A failure is printed and **still ends with status 0** as a rule, and
//!   a song that broke off half way stays there as a file. That is why
//!   what is printed has to be read at all.
//! - With no `access_token` under `[tidal]` it prints an address to sign
//!   in at, opens the web browser there and waits up to ten minutes. The
//!   configuration is looked at first so that a save never opens a
//!   browser, and the words are listened for in case it asks all the same.
//! - Where it cannot read Tidal's answer for the quality asked for, it
//!   says "Retrying with lower quality" and asks one step down, and ends
//!   well with a lesser file. With 2.2.0 that is what a lossless song
//!   comes to as a rule: see [`shortfall`].
//! - A sign-in Tidal no longer takes is not asked for again: it stops with
//!   `Exception: Refresh failed` or `Exception: Login failed`. There is no
//!   command to sign in anew (its configuration names `rip config
//!   --tidal`, which 2.2.0 does not have), so the user is told to empty
//!   the token.
//!
//! streamrip is not a program of Tidal's, and Tidal has not approved it.
//! Its source carries an application id of its own and can undo the
//! encryption of files Tidal hands it encrypted. None of that is in
//! azmusic, and nothing of it is asked for here; it is what the user
//! chooses when installing streamrip.

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use azmusic_provider::{
    AudioQuality, ProviderError, ResolveOptions, Result, SaveTarget, SavedFile, find_program,
};
use rustix::process::{Pid, Signal, kill_process_group, test_kill_process_group};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, Command};

/// What the program is called.
const PROGRAM: &str = "rip";
/// How long one song may take. Far more than it needs on a slow line.
const TIME: Duration = Duration::from_secs(10 * 60);
/// How long a program that was ended is waited for. It takes a few
/// thousandths of a second to be gone.
const ENDING: Duration = Duration::from_millis(500);
/// The most that is read of streamrip's configuration.
const LONGEST_CONFIG: u64 = 1024 * 1024;
/// What streamrip saves songs as, converted or not.
const AUDIO: [&str; 5] = ["flac", "m4a", "mp3", "ogg", "opus"];
/// How many folders deep the song is looked for, and among how many files.
const DEEPEST: usize = 6;
const MOST_FILES: usize = 1000;

const MISSING: &str = "saving Tidal songs needs streamrip, which is not installed. Install \
     version 2.2 or newer from your distribution, or with \"pipx install streamrip\", then run \
     \"rip search tidal track hello\" once in a terminal to sign it in to Tidal";
const BROKEN: &str = "streamrip is installed and could not be started. Installing it again, for \
     example with \"pipx reinstall streamrip\", may put that right";
const NOT_SIGNED_IN: &str = "streamrip is not signed in to Tidal, and azmusic does not share its \
     own sign-in. Run \"rip search tidal track hello\" once in a terminal and follow the address \
     it gives, then save the song again";
const NO_LONGER_SIGNED_IN: &str = "Tidal no longer takes streamrip's sign-in. In a terminal, run \
     \"rip config open\", empty access_token under [tidal], then run \"rip search tidal track \
     hello\" to sign in again";
const TOO_SLOW: &str = "streamrip took too long over this song and was stopped";
const OTHER_VERSION: &str = "this streamrip does not know what azmusic asks of it. azmusic is \
     written for version 2.2 or newer";
const NOT_GIVEN: &str = "Tidal does not give this song to streamrip";
const UNREACHABLE: &str = "streamrip could not reach Tidal";
const INCOMPLETE: &str = "streamrip did not get the whole song";
const FULL: &str = "there is no room left where songs are saved";
const FAILED: &str = "streamrip could not save this song. Running \"rip url\" with the song's \
     Tidal address in a terminal shows why";
const NOTHING_LEFT: &str = "streamrip ran and left no song. If running \"rip search tidal track \
     hello\" in a terminal asks you to sign in to Tidal, do so and try again";
const SEVERAL_LEFT: &str = "streamrip left more than one song where one was asked for, so none \
     was kept";
/// Said of a song that was saved: see [`shortfall`].
const STEPPED_DOWN: &str = "It was asked for without loss, but streamrip could not read what \
     Tidal sent for that and fetched a lower quality instead (AAC, about 320 kbit/s). This is a \
     known fault of streamrip 2.2 that azmusic cannot get around; a newer streamrip may mend it.";
const NOT_LOSSLESS: &str = "It was asked for without loss, and what streamrip left is not a FLAC \
     file. Tidal may give the way streamrip signs in nothing better, or streamrip's own \
     configuration converts what it fetches: \"rip config open\" shows it, under [conversion].";

/// Where streamrip and its configuration are.
#[derive(Debug, Clone)]
pub(crate) struct Streamrip {
    /// The folders the program is looked for in, as in `PATH`.
    path: Option<OsString>,
    /// Its configuration, whether it is there or not. `None` where it
    /// cannot be told.
    config: Option<PathBuf>,
    /// How long one song may take.
    time: Duration,
    /// Whether the program was there when last looked for, and when that
    /// was. Shared by every copy.
    seen: std::sync::Arc<std::sync::Mutex<Option<(Instant, bool)>>>,
}

/// How long an answer to "is it installed" is good for. Whether saving is
/// offered is asked for every menu that opens; the folders of `PATH` are
/// not walked for each.
const SEEN_FOR: Duration = Duration::from_secs(5);

/// How much of a program is read to tell whether it is streamrip.
const READ_OF_IT: u64 = 64 * 1024;

/// Whether the program at `path` is streamrip, as far as reading the
/// start of it tells: it is installed as a few lines that start
/// streamrip's own code, and those name it. Other programs are called
/// `rip` too (one that removes files, for one), and such a program is
/// neither offered to save with nor started with streamrip's arguments.
/// Nothing is run to find out.
fn is_streamrip(path: &Path) -> bool {
    use std::io::Read;

    let mut start = Vec::new();
    let read =
        std::fs::File::open(path).and_then(|file| file.take(READ_OF_IT).read_to_end(&mut start));
    read.is_ok() && start.windows(9).any(|part| part == b"streamrip")
}

impl Streamrip {
    /// Whether the program is there to run, so that saving is offered
    /// only where it can work. Nothing is started to find out.
    pub(crate) fn installed(&self) -> bool {
        let mut seen = self
            .seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((when, there)) = *seen
            && when.elapsed() < SEEN_FOR
        {
            return there;
        }
        let there = self.program().is_some();
        *seen = Some((Instant::now(), there));
        there
    }

    /// The program, if what is called `rip` here is streamrip.
    fn program(&self) -> Option<PathBuf> {
        find_program(Path::new(PROGRAM), self.path.as_deref()).filter(|found| is_streamrip(found))
    }

    /// Where this desktop has it. The one place that reads the real
    /// environment: a test must not start the developer's.
    pub(crate) fn of_this_desktop() -> Self {
        let absolute = |name: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|dir| dir.is_absolute())
        };
        let home = absolute("HOME");
        // pipx puts it in the last of these, which a session started from
        // a login screen does not always have on its `PATH`.
        let path = std::env::var_os("PATH").unwrap_or_default();
        let own = home.iter().map(|home| home.join(".local/bin"));
        let path = std::env::join_paths(std::env::split_paths(&path).chain(own)).ok();
        // As click, which streamrip takes the place from, works it out.
        let config = absolute("XDG_CONFIG_HOME")
            .or_else(|| home.map(|home| home.join(".config")))
            .map(|dir| dir.join("streamrip/config.toml"));
        Self {
            path,
            config,
            time: TIME,
            seen: std::sync::Arc::default(),
        }
    }

    /// Only this folder and this configuration, for a test.
    #[cfg(test)]
    pub(crate) fn only(path: &Path, config: &Path, time: Duration) -> Self {
        Self {
            path: Some(path.into()),
            config: Some(config.to_owned()),
            time,
            seen: std::sync::Arc::default(),
        }
    }

    /// Saves the track Tidal has under this number. Whether it is a
    /// number is checked here, since it goes on a command line.
    pub(crate) async fn save(
        &self,
        number: &str,
        target: &SaveTarget,
        options: &ResolveOptions,
    ) -> Result<SavedFile> {
        if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(crate::pages::not_found("track"));
        }
        let Some(program) = self.program() else {
            return Err(other(MISSING));
        };
        if self.config.as_deref().and_then(is_signed_in) == Some(false) {
            return Err(other(NOT_SIGNED_IN));
        }
        // Removed on every way out, once the program is gone.
        let scratch = Scratch::new(target.scratch()).map_err(|error| cannot_write(&error))?;
        let mut command = Command::new(program);
        command
            .args(self.args(number, &scratch.songs(), options.quality))
            .current_dir(&scratch.0)
            // Where it converts a song, if the user has it do so.
            .env("TMPDIR", scratch.temporary())
            // Nothing in the middle of its words, and few line ends.
            .env("COLUMNS", "200")
            .env("NO_COLOR", "1")
            .env_remove("FORCE_COLOR");
        let outcome = run(command, self.time).await;
        let lowered = matches!(&outcome, Outcome::Finished { signs, .. } if signs.lowered);
        let found = find_songs(&scratch.songs());
        let saved = judge(outcome, found).and_then(|song| {
            let note = shortfall(options.quality, song.1, lowered);
            keep(&song, target, note)
        });
        match &saved {
            // The song itself, not what streamrip called it.
            Ok(saved) => tracing::debug!(
                track = number,
                wished = ?options.quality,
                as_asked = saved.note.is_none(),
                "streamrip saved a song"
            ),
            Err(error) => tracing::warn!(track = number, %error, "a song was not saved"),
        }
        saved
    }

    /// The arguments that make streamrip put one track into `folder`.
    fn args(&self, number: &str, folder: &Path, quality: AudioQuality) -> Vec<OsString> {
        let mut args: Vec<OsString> = Vec::new();
        // The one that was looked at.
        if let Some(config) = &self.config {
            args.extend(["--config-path".into(), config.into()]);
        }
        args.extend(["--folder".into(), folder.into()]);
        args.extend(["--quality".into(), level(quality).into()]);
        args.extend(["--no-db", "--no-progress", "id"].map(OsString::from));
        // Everything after "--" is what to save, never an option.
        args.extend(["--", "tidal", "track", number].map(OsString::from));
        args
    }
}

/// streamrip's number for a quality. For Tidal it has four: 0 is AAC at
/// the lowest rate, 1 is AAC at 320 kbit/s, 2 is FLAC as on a CD, and 3
/// asks for "HI_RES", which is MQA in a FLAC file.
///
/// High is 2, the best that every player can make use of. MQA is folded
/// into 24 bits that only an MQA decoder unfolds, Tidal has given it up,
/// and it is what streamrip's step for encrypted files was written for.
/// Where Tidal has less, streamrip takes the next lower.
///
/// It also takes the next lower when it cannot read Tidal's answer, and
/// says so in a line it then goes on from: see [`shortfall`]. Asking for
/// 3 changes nothing about that, since it steps down from there the same
/// way.
fn level(quality: AudioQuality) -> &'static str {
    match quality {
        AudioQuality::Low => "0",
        AudioQuality::Normal => "1",
        AudioQuality::High => "2",
    }
}

/// What there is to say about a song that was saved, where it was asked
/// for without loss and came otherwise. `ending` is the file's, and
/// `lowered` whether streamrip said it took a lower quality.
///
/// streamrip 2.2.0 reads Tidal's answer to "how do I fetch this" as JSON.
/// Tidal has come to answer for its lossless songs with a list of pieces
/// in XML instead (streamrip's issue 974, open on 26 December 2026), and
/// streamrip then prints "Failed to get manifest for <number>. Retrying
/// with lower quality.", asks again one step down, gets AAC and ends
/// well. So a subscriber who asks for FLAC is left an `.m4a` with nothing
/// to show for it. azmusic cannot mend that: fetching the pieces itself
/// would take the sign-in it never reads. It can say what happened.
///
/// Reading the pieces may not be all that is in the way. streamrip signs
/// in with a code typed at Tidal's page, and another client for Tidal
/// (SONE, in its README of December 2026) says Tidal gives a sign-in of
/// that kind AAC at most, whatever the subscription. Nobody here could
/// try that. If it is so, a song may also come as AAC with no word of a
/// step down, which is the other sentence.
///
/// A song that was stepped down is said to be so whatever the file is
/// called, since streamrip can be set to convert an AAC song into a FLAC
/// file. Nothing is said of a quality below High: AAC is what was asked
/// for there.
fn shortfall(quality: AudioQuality, ending: &str, lowered: bool) -> Option<&'static str> {
    if quality != AudioQuality::High {
        return None;
    }
    if lowered {
        Some(STEPPED_DOWN)
    } else if ending == "flac" {
        None
    } else {
        Some(NOT_LOSSLESS)
    }
}

fn other(sentence: &str) -> ProviderError {
    ProviderError::Other(sentence.to_owned())
}

fn cannot_write(error: &std::io::Error) -> ProviderError {
    // The kind alone: it is words, and never a path.
    ProviderError::Other(format!(
        "azmusic could not write where songs are saved ({})",
        error.kind()
    ))
}

/// Whether streamrip's configuration has a Tidal sign-in in it. `None`
/// when that cannot be told, and streamrip is then left to say. Nothing
/// that is read leaves this function, the parser's words included, which
/// would quote the line it stopped at.
fn is_signed_in(config: &Path) -> Option<bool> {
    let file = match std::fs::File::open(config) {
        Ok(file) => file,
        // It makes itself one when it is first run.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Some(false),
        Err(_) => return None,
    };
    let mut text = String::new();
    file.take(LONGEST_CONFIG).read_to_string(&mut text).ok()?;
    let config: toml::Table = text.parse().ok()?;
    let token = config.get("tidal")?.get("access_token")?.as_str()?;
    Some(!token.trim().is_empty())
}

/// The folder streamrip works in, gone when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(dir: PathBuf) -> std::io::Result<Self> {
        // One left by a run that was killed.
        remove(&dir);
        std::fs::create_dir(&dir)?;
        // From here on it is removed whatever happens.
        let scratch = Self(dir);
        std::fs::create_dir(scratch.songs())?;
        std::fs::create_dir(scratch.temporary())?;
        Ok(scratch)
    }

    /// Where streamrip is to put the song.
    fn songs(&self) -> PathBuf {
        self.0.join("songs")
    }

    /// Where it puts what it needs on the way.
    fn temporary(&self) -> PathBuf {
        self.0.join("tmp")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        remove(&self.0);
    }
}

/// Removes a file or a folder with all that is in it. A link is removed,
/// not followed.
fn remove(path: &Path) {
    let _ = match std::fs::symlink_metadata(path) {
        Ok(known) if known.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
        Err(_) => return,
    };
}

/// What came of running streamrip.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    /// It could not be started.
    NotStarted,
    /// It did not finish in time and was ended.
    TooSlow,
    /// It asked the user to sign in and was ended.
    AskedToSignIn,
    /// It ran to its end.
    Finished {
        /// Whether it ended with status 0, which says little.
        success: bool,
        signs: Signs,
    },
}

/// What was recognised in what streamrip printed.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Signs {
    /// Tidal did not take its sign-in.
    refused: bool,
    /// Tidal would not hand out the song.
    not_given: bool,
    /// Tidal was not reached, if only once.
    unreachable: bool,
    /// The song broke off, or something went wrong after it was there.
    incomplete: bool,
    /// The disk is full.
    full: bool,
    /// It does not know an option or the command.
    unknown_option: bool,
    /// It could not read Tidal's answer and asked for a lower quality.
    lowered: bool,
}

/// What it says before it waits for the user to sign in.
const SIGN_IN_ASKED: &str = "to log into tidal within";
/// The most of its words that is held at a time, which is more than the
/// longest phrase looked for.
const HELD: usize = 64;

impl Signs {
    /// Notes the phrases that are in `words`, which are in lower case with
    /// single spaces.
    fn note(&mut self, words: &str) {
        let any = |phrases: &[&str]| phrases.iter().any(|phrase| words.contains(phrase));
        // With "exception:" before them, as an error is reported. A report
        // also shows the lines of the program around the place it came
        // from, where the same words stand in another call.
        self.refused |= any(&[
            "exception: refresh failed",
            "exception: login failed",
            "exception: user id mismatch",
            "exception: access token not found",
        ]);
        self.not_given |= any(&[
            "cannot stream track",
            "error fetching track",
            "nonstreamableerror:",
        ]);
        self.unreachable |= any(&["cannot connect to host", "server disconnected"]);
        self.incomplete |= any(&[
            "persistent error downloading",
            "error processing media item",
        ]);
        self.full |= any(&["no space left on device"]);
        self.unknown_option |= any(&["no such option", "no such command"]);
        self.lowered |= any(&["retrying with lower quality"]);
    }

    fn and(self, other: Self) -> Self {
        Self {
            refused: self.refused || other.refused,
            not_given: self.not_given || other.not_given,
            unreachable: self.unreachable || other.unreachable,
            incomplete: self.incomplete || other.incomplete,
            full: self.full || other.full,
            unknown_option: self.unknown_option || other.unknown_option,
            lowered: self.lowered || other.lowered,
        }
    }
}

/// streamrip asked the user to sign in.
#[derive(Debug)]
struct AskedToSignIn;

/// Follows one of the program's outputs to its end, however much that is,
/// and keeps nothing but what was recognised in it.
async fn listen(
    output: Option<impl AsyncRead + Unpin>,
) -> std::result::Result<Signs, AskedToSignIn> {
    let mut signs = Signs::default();
    let Some(mut output) = output else {
        return Ok(signs);
    };
    // ASCII only, so it can be cut anywhere.
    let mut words = String::new();
    let mut read = [0; 4096];
    while let Ok(length @ 1..) = output.read(&mut read).await {
        for byte in &read[..length] {
            match byte {
                // It breaks its lines anywhere there is a space.
                b if b.is_ascii_whitespace() => {
                    if !words.ends_with(' ') {
                        words.push(' ');
                    }
                }
                b if b.is_ascii() => words.push(b.to_ascii_lowercase().into()),
                _ => words.push('?'),
            }
        }
        if words.contains(SIGN_IN_ASKED) {
            return Err(AskedToSignIn);
        }
        signs.note(&words);
        words.drain(..words.len().saturating_sub(HELD));
    }
    Ok(signs)
}

/// A program that was started as the leader of a process group. If it has
/// not been waited for when this is dropped, it and all it started are
/// ended, and are gone, or as good as, when that returns: what it writes
/// into is removed next.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        // While it has not been waited for, the number cannot have gone to
        // another program.
        let group = self.0.id().and_then(|id| i32::try_from(id).ok());
        let Some(group) = group.and_then(Pid::from_raw) else {
            return;
        };
        let _ = kill_process_group(group, Signal::KILL);
        let ending = Instant::now();
        while ending.elapsed() < ENDING {
            let gone = !matches!(self.0.try_wait(), Ok(None));
            if gone && test_kill_process_group(group).is_err() {
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

/// Runs streamrip with nothing to read, for no longer than `time`.
async fn run(mut command: Command, time: Duration) -> Outcome {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // A group of its own, so that what it starts can be ended with it.
        .process_group(0)
        .kill_on_drop(true);
    // Set when azmusic runs from its AppImage. A program that knows them
    // takes the AppImage they name for its own.
    for name in ["APPIMAGE", "APPDIR", "ARGV0", "OWD"] {
        command.env_remove(name);
    }
    let Ok(child) = command.spawn() else {
        return Outcome::NotStarted;
    };
    let mut running = Running(child);
    let (stdout, stderr) = (running.0.stdout.take(), running.0.stderr.take());
    let finished = async {
        let (stdout, stderr) = tokio::try_join!(listen(stdout), listen(stderr))?;
        // Only now, when nothing it started is still talking either.
        let success = running.0.wait().await.is_ok_and(|status| status.success());
        Ok(Outcome::Finished {
            success,
            signs: stdout.and(stderr),
        })
    };
    match tokio::time::timeout(time, finished).await {
        Err(_) => Outcome::TooSlow,
        Ok(Err(AskedToSignIn)) => Outcome::AskedToSignIn,
        Ok(Ok(outcome)) => outcome,
    }
}

/// The songs under `folder`, with the ending each has. An empty file is
/// none, and a link is neither followed nor taken.
fn find_songs(folder: &Path) -> Vec<(PathBuf, &'static str)> {
    let mut songs = Vec::new();
    let mut folders = vec![(folder.to_owned(), 0)];
    let mut looked_at = 0;
    while let Some((folder, depth)) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            looked_at += 1;
            if looked_at > MOST_FILES {
                return songs;
            }
            // What the entry is itself, not what a link leads to.
            let Ok(known) = entry.metadata() else {
                continue;
            };
            let path = entry.path();
            if known.is_dir() && depth < DEEPEST {
                folders.push((path, depth + 1));
            } else if known.is_file()
                && known.len() > 0
                && let Some(ending) = path.extension()
                && let Some(ending) = AUDIO.iter().find(|one| ending.eq_ignore_ascii_case(one))
            {
                songs.push((path, *ending));
            }
        }
    }
    songs
}

/// Which song was saved, or why none was.
fn judge(
    outcome: Outcome,
    mut songs: Vec<(PathBuf, &'static str)>,
) -> Result<(PathBuf, &'static str)> {
    let (success, signs) = match outcome {
        Outcome::NotStarted => return Err(other(BROKEN)),
        Outcome::TooSlow => return Err(other(TOO_SLOW)),
        Outcome::AskedToSignIn => return Err(other(NOT_SIGNED_IN)),
        Outcome::Finished { success, signs } => (success, signs),
    };
    // It tries a song twice, so having missed Tidal once proves nothing.
    if success && !signs.incomplete && !songs.is_empty() {
        return match songs.pop() {
            Some(song) if songs.is_empty() => Ok(song),
            _ => Err(other(SEVERAL_LEFT)),
        };
    }
    Err(if signs.unknown_option {
        other(OTHER_VERSION)
    } else if signs.full {
        other(FULL)
    } else if signs.refused {
        other(NO_LONGER_SIGNED_IN)
    } else if signs.unreachable {
        ProviderError::Network(UNREACHABLE.to_owned())
    } else if signs.not_given {
        ProviderError::Unplayable(NOT_GIVEN.to_owned())
    } else if signs.incomplete {
        other(INCOMPLETE)
    } else if !success {
        other(FAILED)
    } else {
        other(NOTHING_LEFT)
    })
}

/// Moves the song, and the cover if there is one beside it, to where they
/// were asked for. `note` is what there is to say about the song.
fn keep(
    (song, ending): &(PathBuf, &'static str),
    target: &SaveTarget,
    note: Option<&str>,
) -> Result<SavedFile> {
    let audio = target.audio(ending).ok_or_else(|| other(NOTHING_LEFT))?;
    std::fs::rename(song, &audio).map_err(|error| cannot_write(&error))?;
    let cover = song.with_file_name("cover.jpg");
    let cover = kind_of_picture(&cover)
        .and_then(|ending| target.cover(ending))
        .filter(|kept| std::fs::rename(&cover, kept).is_ok());
    Ok(SavedFile {
        audio,
        cover,
        note: note.map(str::to_owned),
    })
}

/// What kind of picture a file is, by how it begins, whatever it is
/// called. `None` for anything else, a link included.
fn kind_of_picture(path: &Path) -> Option<&'static str> {
    if !std::fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let mut start = Vec::new();
    let file = std::fs::File::open(path).ok()?;
    file.take(12).read_to_end(&mut start).ok()?;
    if start.starts_with(b"\xff\xd8\xff") {
        Some("jpg")
    } else if start.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if start.starts_with(b"RIFF") && start.ends_with(b"WEBP") {
        Some("webp")
    } else {
        None
    }
}

#[cfg(test)]
pub(crate) mod tests;
