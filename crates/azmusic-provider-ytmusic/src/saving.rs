// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Running yt-dlp to fetch a song's audio into a file.
//!
//! [`YtDlpResolver`](crate::YtDlpResolver) makes up the command line; this
//! is what happens around it:
//!
//! - yt-dlp works inside a folder of its own, the target's scratch place,
//!   and is started in it. The names on its command line are then relative
//!   and plain, so nothing in the path of the user's music folder can be
//!   read as something else (yt-dlp expands `~` and `$NAME` in a path).
//! - It is the leader of a process group and has a time limit. The group
//!   is ended when the limit runs out **and when the future is dropped**,
//!   and only then is the scratch place removed, so nothing is written
//!   after it.
//! - It says which file it ended up with, and only a file of the expected
//!   name inside the scratch place is taken for that, wherever yt-dlp
//!   says it is.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use azmusic_provider::SaveTarget;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, Command};

use crate::requirements::end_group;

/// How long yt-dlp gets to fetch one song. A song takes seconds; the rest
/// is for a long podcast episode and a slow connection.
pub(crate) const LIMIT: Duration = Duration::from_secs(10 * 60);

/// The most that is kept of what yt-dlp says while it saves a song, and of
/// what it says about problems whatever it does. It says a line or two.
const SAID_LIMIT: usize = 64 * 1024;

/// How long a program that was ended is waited for, a millisecond at a
/// time. It is gone after one or two of them, unless it is held up by a
/// disk that does not answer.
const LAST_WAIT: u32 = 200;

/// The folder yt-dlp works in: the target's scratch place, removed with
/// all it holds when this is dropped.
pub(crate) struct Workplace {
    dir: PathBuf,
}

impl Workplace {
    /// Makes the folder, in place of whatever a run that was killed left
    /// there.
    pub(crate) fn new(target: &SaveTarget) -> io::Result<Self> {
        use std::os::unix::fs::DirBuilderExt;
        let dir = target.scratch();
        clear(&dir);
        std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
        Ok(Self { dir })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.dir
    }
}

impl Drop for Workplace {
    fn drop(&mut self) {
        clear(&self.dir);
    }
}

/// Removes a folder with all it holds, or a file. A few tries, because a
/// program that was just ended may have made one more file meanwhile.
fn clear(place: &Path) {
    for _ in 0..5 {
        let removed = std::fs::remove_dir_all(place).or_else(|error| match error.kind() {
            io::ErrorKind::NotADirectory => std::fs::remove_file(place),
            _ => Err(error),
        });
        match removed {
            Ok(()) => return,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return,
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
}

/// What yt-dlp did, when it ran to its end.
#[derive(Debug)]
pub(crate) struct Finished {
    pub(crate) status: ExitStatus,
    /// The end of what it printed, as much as was asked for.
    pub(crate) stdout: String,
    pub(crate) stderr: String,
}

/// A program that is running, ended with everything it started when this
/// is dropped before it was waited for.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        // No id: it was waited for, and its number may be another's by now.
        let Some(leader) = self.0.id() else { return };
        end_group(Some(leader));
        // It must be gone before the folder it writes in is removed. This
        // is short enough to wait for here, and there is nowhere else: a
        // future that is dropped is not asked again.
        for _ in 0..LAST_WAIT {
            if !matches!(self.0.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// Runs yt-dlp in `place` for no longer than `limit`. `None` when the
/// limit ran out: it was ended then. An error is one of starting it.
pub(crate) async fn run(
    program: &Path,
    args: &[String],
    place: &Workplace,
    limit: Duration,
) -> io::Result<Option<Finished>> {
    // A name alone is looked for on `PATH`. A path that is not whole is
    // meant from where azmusic is, not from where yt-dlp is started.
    let program = if program.components().count() > 1 {
        std::path::absolute(program)?
    } else {
        program.to_owned()
    };
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(place.path())
        // What it puts aside while it works goes with the folder,
        // whatever ends it.
        .env("TMPDIR", place.path())
        .env("TMP", place.path())
        .env("TEMP", place.path());
    finish(command, limit, SAID_LIMIT).await
}

/// Runs a program with nothing to read, for no longer than `limit`, and
/// keeps the last `most` bytes of what it prints. `None` when the limit
/// ran out. It is ended then, and when the future is dropped, with
/// everything it started. An error is one of starting it.
pub(crate) async fn finish(
    mut command: Command,
    limit: Duration,
    most: usize,
) -> io::Result<Option<Finished>> {
    let mut running = Running(
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            // A group of its own, so that what it starts can be ended
            // with it.
            .process_group(0)
            .kill_on_drop(true)
            .spawn()?,
    );
    let (stdout, stderr) = (running.0.stdout.take(), running.0.stderr.take());
    let finished = async {
        // Waited for last: until then its number is its own, and the
        // group can be ended by it.
        let (stdout, stderr) = tokio::join!(end_of(stdout, most), end_of(stderr, SAID_LIMIT));
        (running.0.wait().await, stdout, stderr)
    };
    match tokio::time::timeout(limit, finished).await {
        Ok((status, stdout, stderr)) => Ok(Some(Finished {
            status: status?,
            stdout,
            stderr,
        })),
        Err(_) => Ok(None),
    }
}

/// The end of what a program printed, `most` bytes of it: the file it
/// wrote and the error it stopped at come last. What was before is read
/// and forgotten, since closing the output would end a program that is
/// only talkative.
async fn end_of(output: Option<impl AsyncRead + Unpin>, most: usize) -> String {
    let mut kept = Vec::new();
    if let Some(mut output) = output {
        let mut some = [0; 4096];
        while let Ok(read @ 1..) = output.read(&mut some).await {
            kept.extend_from_slice(&some[..read]);
            // Not at every read: what is kept is moved each time.
            if kept.len() > most.saturating_mul(2) {
                kept.drain(..kept.len() - most);
            }
        }
    }
    let over = kept.len().saturating_sub(most);
    String::from_utf8_lossy(&kept[over..]).into_owned()
}

/// What yt-dlp is told to print for the file it ends up with: the id of
/// the song it fetched, a tab, and where the file is.
pub(crate) const SAID: &str = "after_move:%(id)s\t%(filepath)s";

/// The file yt-dlp wrote into `place` and its extension in lowercase,
/// from the lines it printed ([`SAID`]). The last one that is there
/// counts: a configuration that prints names of its own does so before.
///
/// Only the name is taken from what was printed. A file that is not in
/// `place`, is not called after `stem`, is empty or is no regular file is
/// not the song, and neither is one yt-dlp says is another song than
/// `id`: its configuration can name a song of its own to fetch.
pub(crate) fn written(
    stdout: &str,
    place: &Path,
    stem: &str,
    id: &str,
) -> Option<(PathBuf, String)> {
    stdout.lines().rev().find_map(|line| {
        let (of, path) = line.split_once('\t')?;
        if of != id {
            return None;
        }
        let name = Path::new(path.trim()).file_name()?.to_str()?;
        let extension = name.strip_prefix(stem)?.strip_prefix('.')?;
        let path = place.join(name);
        let found = std::fs::symlink_metadata(&path).ok()?;
        (found.is_file() && found.len() > 0).then(|| (path, extension.to_ascii_lowercase()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::tests::Scratch;

    fn target(scratch: &Scratch) -> SaveTarget {
        std::fs::create_dir_all(scratch.private()).unwrap();
        SaveTarget::new(scratch.private(), "abc").unwrap()
    }

    #[test]
    fn the_workplace_replaces_what_was_left_and_goes_with_all_in_it() {
        let scratch = Scratch::new("saving-workplace");
        let target = target(&scratch);
        // A folder from a run that was killed, then a file, then a link to
        // a folder that is somebody else's.
        std::fs::create_dir(target.scratch()).unwrap();
        std::fs::write(target.scratch().join("abc.webm"), "half").unwrap();
        for round in 0..3 {
            let place = Workplace::new(&target).unwrap();
            assert_eq!(std::fs::read_dir(place.path()).unwrap().count(), 0);
            std::fs::write(place.path().join("abc.webm.part"), "half").unwrap();
            drop(place);
            assert_eq!(scratch.left_behind(), 0);
            if round == 0 {
                std::fs::write(target.scratch(), "a file").unwrap();
            } else {
                let theirs = scratch.0.join("theirs");
                std::fs::create_dir_all(&theirs).unwrap();
                std::fs::write(theirs.join("kept"), "").unwrap();
                std::os::unix::fs::symlink(&theirs, target.scratch()).unwrap();
            }
        }
        assert!(scratch.0.join("theirs/kept").exists());
    }

    #[test]
    fn only_a_file_of_the_expected_name_in_the_workplace_is_taken() {
        let scratch = Scratch::new("saving-written");
        let place = scratch.private();
        std::fs::create_dir_all(place.join("abc.dir")).unwrap();
        for name in ["abc.WebM", "abc.opus", "other.webm"] {
            std::fs::write(place.join(name), "sound").unwrap();
        }
        std::fs::write(place.join("abc.m4a"), "").unwrap();
        std::fs::write(scratch.0.join("abc.flac"), "outside").unwrap();
        std::os::unix::fs::symlink(scratch.0.join("abc.flac"), place.join("abc.flac")).unwrap();

        // Each line as yt-dlp says it: the song's id, a tab, the file.
        let said = |names: &str| -> String {
            names
                .lines()
                .map(|name| format!("song\t{name}\n"))
                .collect()
        };
        let found = |names: &str| written(&said(names), &place, "abc", "song");
        let is = |name: &str, extension: &str| Some((place.join(name), extension.to_owned()));
        assert_eq!(found("abc.opus"), is("abc.opus", "opus"));
        assert_eq!(found("./abc.WebM"), is("abc.WebM", "webm"));
        // The last one that is there.
        assert_eq!(
            found("abc.WebM\nabc.opus\nabc.gone"),
            is("abc.opus", "opus")
        );
        // Another song's file is not this one's, whatever it is called,
        // and neither is a name with no song said before it.
        assert_eq!(written("other\tabc.opus\n", &place, "abc", "song"), None);
        assert_eq!(written("abc.opus\n", &place, "abc", "song"), None);
        assert_eq!(
            written("song\tabc.WebM\nother\tabc.opus\n", &place, "abc", "song"),
            is("abc.WebM", "webm")
        );
        for not_it in [
            "",
            "other.webm",
            "abc",
            "abc.m4a",
            "abc.dir",
            "abc.flac",
            "../abc.flac",
            "/etc/passwd",
            "..",
        ] {
            assert_eq!(found(not_it), None, "{not_it}");
        }
        assert_eq!(
            found(&scratch.0.join("abc.flac").display().to_string()),
            None
        );
    }

    #[tokio::test]
    async fn the_end_of_a_long_output_is_what_is_kept() {
        let long = format!("{}\nthe last line", "x".repeat(3 * SAID_LIMIT));
        let kept = end_of(Some(long.as_bytes()), SAID_LIMIT).await;
        assert_eq!(kept.len(), SAID_LIMIT);
        assert!(kept.ends_with("\nthe last line"));
        assert_eq!(end_of(Some(&b"short"[..]), SAID_LIMIT).await, "short");
    }
}
