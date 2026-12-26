// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Putting a recording on disk.
//!
//! What arrives goes into a folder at the target's scratch place and is
//! moved to where it belongs once all of it is there. [`Workplace`]
//! removes that folder however the save ends, its future being dropped
//! included. Names are only ever made, moved and removed on the task
//! itself, so none appears after that; what is left to another thread is
//! writing to a file that is open already.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use azmusic_provider::{ProviderError, Result, SaveTarget, SavedFile};
use tokio::task::spawn_blocking;

use crate::http::{Incoming, Picture};

/// How much is gathered before it is written.
const WRITE_AT: usize = 256 * 1024;

/// How much is read before it is judged to be sound or a page.
const ENOUGH_TO_TELL: usize = 64;

/// What the archive is held to while a recording is fetched.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    /// How long nothing at all may arrive.
    pub(crate) stall: Duration,
    /// How long all of it may take. The core gives a save up after a
    /// quarter of an hour, and this is a little less, so that the user
    /// reads why.
    pub(crate) whole: Duration,
    /// The most it may take up, in bytes: twelve hours at 200 kbit/s.
    pub(crate) most: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            stall: Duration::from_secs(30),
            whole: Duration::from_secs(14 * 60),
            most: 1024 * 1024 * 1024,
        }
    }
}

/// Where a recording is put together, gone when this is dropped.
pub(crate) struct Workplace(PathBuf);

impl Drop for Workplace {
    fn drop(&mut self) {
        // There is nobody left to tell, and the next save tries again.
        let _ = clear(&self.0);
    }
}

impl Workplace {
    /// Makes it, in place of whatever a run that was cut short left there.
    pub(crate) fn new(target: &SaveTarget) -> Result<Self> {
        let folder = target.scratch();
        clear(&folder)
            .and_then(|()| fs::create_dir(&folder))
            .map_err(|error| not_written(&error))?;
        Ok(Self(folder))
    }

    fn audio(&self) -> PathBuf {
        self.0.join("audio")
    }

    /// Takes in a recording.
    pub(crate) async fn take_in(&self, incoming: &mut Incoming, most: u64) -> Result<()> {
        let too_much = || ProviderError::Other("The recording is too large to save.".into());
        if incoming.length().is_some_and(|length| length > most) {
            return Err(too_much());
        }
        let mut waiting = Vec::new();
        let mut more = true;
        while more && waiting.len() < ENOUGH_TO_TELL {
            more = incoming.read_into(&mut waiting).await?;
        }
        // No file of music begins like a page does.
        if incoming.is_text() || matches!(waiting.trim_ascii_start().first(), Some(b'<' | b'{')) {
            return Err(ProviderError::Incompatible(
                "the Internet Archive sent something other than the recording".into(),
            ));
        }
        if waiting.is_empty() {
            return Err(ProviderError::Incompatible("the recording is empty".into()));
        }
        let mut file = create(&self.audio()).map_err(|error| not_written(&error))?;
        let mut total = 0;
        loop {
            if total + waiting.len() as u64 > most {
                return Err(too_much());
            }
            if waiting.len() >= WRITE_AT || !more {
                total += waiting.len() as u64;
                file = write(file, std::mem::take(&mut waiting), !more)
                    .await
                    .map_err(|error| not_written(&error))?;
            }
            if !more {
                return Ok(());
            }
            more = incoming.read_into(&mut waiting).await?;
        }
    }

    /// Moves the recording to where it belongs, and its cover beside it. A
    /// cover that cannot be written is done without.
    pub(crate) async fn finish(
        self,
        target: &SaveTarget,
        audio: PathBuf,
        cover: Option<Picture>,
    ) -> Result<SavedFile> {
        let mut picture = None;
        if let Some((bytes, ending)) = cover
            && let Some(place) = target.cover(ending)
        {
            let unfinished = self.0.join("cover");
            let written = match create(&unfinished) {
                Ok(file) => write(file, bytes, true).await.map(drop),
                Err(error) => Err(error),
            };
            match written {
                Ok(()) => picture = Some((unfinished, place)),
                Err(error) => tracing::debug!(%error, "a saved recording goes without its cover"),
            }
        }
        // Nothing is waited for from here on, so there are both files at
        // the end of it or neither.
        let cover = picture.and_then(|(from, to)| fs::rename(from, &to).ok().map(|()| to));
        if let Err(error) = fs::rename(self.audio(), &audio) {
            if let Some(cover) = &cover {
                let _ = fs::remove_file(cover);
            }
            return Err(not_written(&error));
        }
        Ok(SavedFile {
            audio,
            cover,
            note: None,
        })
    }
}

/// Removes whatever is at `path`, which may be nothing.
fn clear(path: &Path) -> io::Result<()> {
    let removed = match fs::symlink_metadata(path) {
        Ok(about) if about.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(error) => Err(error),
    };
    match removed {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

fn create(path: &Path) -> io::Result<File> {
    File::options().write(true).create_new(true).open(path)
}

/// Writes to a file and gives it back. After the last of it the file is
/// on the disk and not only on its way there.
async fn write(mut file: File, bytes: Vec<u8>, last: bool) -> io::Result<File> {
    spawn_blocking(move || {
        file.write_all(&bytes)?;
        if last {
            file.sync_all()?;
        }
        Ok(file)
    })
    .await
    .unwrap_or_else(|_| Err(io::Error::other("the writing was cut short")))
}

/// The system's words, which hold no path.
fn not_written(error: &io::Error) -> ProviderError {
    ProviderError::Other(format!("The recording could not be written: {error}."))
}
