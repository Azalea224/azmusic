// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Putting a song on disk.
//!
//! What arrives goes into a folder at the target's scratch place, a piece
//! at a time, and is moved to where it belongs once all of it is there.
//! [`Workplace`] removes that folder however the save ends, its future
//! being dropped included. So that nothing appears after that, names are
//! only ever made, moved and removed on the task itself; what is left to
//! another thread is writing to a file that is open already.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use azmusic_provider::{ProviderError, Result, SaveTarget, SavedFile};
use tokio::task::spawn_blocking;

use crate::api::Incoming;

/// How much is gathered before it is written.
const WRITE_AT: usize = 256 * 1024;

/// What a song is called when nobody says what it is. mpv goes by what is
/// in a file, not by its name.
const UNKNOWN: &str = "audio";

/// What a server is held to while a song is fetched. There is no limit
/// worth speaking of on the whole of it: a long recording over a slow line
/// takes what it takes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    /// How long nothing at all may arrive.
    pub(crate) stall: Duration,
    /// The most a song may take up, in bytes. This is there for a server
    /// that never stops sending, and is several hours of lossless music.
    pub(crate) most: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            stall: Duration::from_secs(30),
            most: 2 * 1024 * 1024 * 1024,
        }
    }
}

/// A picture, and the ending its file gets.
pub(crate) type Cover = (Vec<u8>, &'static str);

/// Where a song is put together, gone when this is dropped.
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

    /// Takes in a song. `begun` is what has been read of it already.
    pub(crate) async fn take_in(
        &self,
        incoming: &mut Incoming,
        begun: Vec<u8>,
        most: u64,
    ) -> Result<()> {
        let too_much = || ProviderError::Other("The song is too large to save.".into());
        if incoming.length().is_some_and(|length| length > most) {
            return Err(too_much());
        }
        let mut file = create(&self.audio()).map_err(|error| not_written(&error))?;
        let mut waiting = begun;
        let mut total = 0;
        loop {
            let more = incoming.read_into(&mut waiting).await?;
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
                break;
            }
        }
        if total == 0 {
            return Err(ProviderError::Incompatible("the song is empty".into()));
        }
        Ok(())
    }

    /// Moves the song to `audio`, and its cover beside it. A cover that
    /// cannot be written is done without.
    pub(crate) async fn finish(
        self,
        target: &SaveTarget,
        audio: PathBuf,
        cover: Option<Cover>,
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
                Err(error) => tracing::debug!(%error, "a saved song goes without its cover"),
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
    ProviderError::Other(format!("The song could not be written: {error}."))
}

/// What the user is told of a song the server converted.
pub(crate) const CONVERTED: &str = "The Subsonic server converted this song as it sent it, so what was saved \
                         is not the file the server has. Whoever runs it can switch that off.";

/// What a file is by how it begins, for the kinds that can be told for
/// certain.
fn known_by(begins: &[u8]) -> Option<&'static str> {
    match begins {
        [b'f', b'L', b'a', b'C', ..] => Some("flac"),
        [b'O', b'g', b'g', b'S', ..] => Some("ogg"),
        [b'I', b'D', b'3', ..] => Some("mp3"),
        // The second byte's middle bits are the layer: the third.
        [0xff, second, ..] if second & 0xe6 == 0xe2 => Some("mp3"),
        _ => None,
    }
}

/// What a server converted a song to, when what it sends is plainly not
/// what it says its file is. An Ampache that is set to convert does so
/// for `download` too, whatever it is asked. The kind the reply came as
/// has to say the same as its first bytes: a FLAC may begin with an ID3
/// tag, and servers get kinds wrong.
pub(crate) fn converted_to(said: Option<&str>, kind: &str, begins: &[u8]) -> Option<&'static str> {
    let sent = known_by(begins)?;
    let same = |ending: &str| match ending {
        "oga" | "opus" | "spx" => sent == "ogg",
        "mpga" | "mpeg" => sent == "mp3",
        ending => ending == sent,
    };
    let said = said?.trim().to_ascii_lowercase();
    (!same(&said) && ending_of_kind(kind).is_some_and(same)).then_some(sent)
}

/// Where a song goes: named after what the server says its file is, or
/// else after the kind the reply came as.
pub(crate) fn place(target: &SaveTarget, said: Option<&str>, kind: &str) -> Result<PathBuf> {
    said.map(|said| said.trim().to_ascii_lowercase())
        .and_then(|said| target.audio(&said))
        .or_else(|| target.audio(ending_of_kind(kind).unwrap_or(UNKNOWN)))
        .ok_or_else(|| ProviderError::Other("There is nowhere to save the song.".into()))
}

fn ending_of_kind(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/flac" | "audio/x-flac" => "flac",
        "audio/ogg" | "application/ogg" => "ogg",
        "audio/opus" => "opus",
        "audio/mp4" | "audio/m4a" | "audio/x-m4a" => "m4a",
        "audio/aac" | "audio/aacp" | "audio/x-aac" => "aac",
        "audio/wav" | "audio/x-wav" | "audio/wave" | "audio/vnd.wave" => "wav",
        "audio/webm" => "webm",
        "audio/aiff" | "audio/x-aiff" => "aiff",
        "audio/x-ms-wma" => "wma",
        "audio/ape" | "audio/x-ape" => "ape",
        "audio/wavpack" | "audio/x-wavpack" => "wv",
        _ => return None,
    })
}

/// Where the first words of a text would be.
pub(crate) fn words(bytes: &[u8]) -> &[u8] {
    bytes
        .strip_prefix(b"\xef\xbb\xbf")
        .unwrap_or(bytes)
        .trim_ascii_start()
}

/// Whether what came is a page or an answer and not sound, by the kind it
/// came as and by how it begins. No file of music begins like one.
pub(crate) fn is_document(kind: &str, begins: &[u8]) -> bool {
    kind.starts_with("text/")
        || ["/json", "+json", "/xml", "+xml"]
            .iter()
            .any(|ending| kind.ends_with(ending))
        || matches!(words(begins).first(), Some(b'{' | b'<'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_song_is_named_after_what_it_is() {
        let target = SaveTarget::new("/music", "abc").expect("a target");
        for (said, kind, name) in [
            (Some("FLAC"), "audio/mpeg", "abc.flac"),
            (Some("mov,mp4,m4a,3gp"), "audio/mp4", "abc.m4a"),
            (Some("../../x"), "audio/ogg", "abc.ogg"),
            (Some("part"), "", "abc.audio"),
            (None, "audio/mpeg", "abc.mp3"),
            (None, "application/octet-stream", "abc.audio"),
        ] {
            let place = place(&target, said, kind).expect("a place");
            assert_eq!(place, Path::new("/music").join(name), "{said:?} {kind}");
            assert!(target.holds(&place));
        }
    }

    #[test]
    fn a_song_that_was_converted_is_told_from_one_that_was_not() {
        let (id3, mpeg) = (&b"ID3\x04"[..], &b"\xff\xfb\x90"[..]);
        // The first is what an Ampache 8.5.0 set to convert sends for a FLAC.
        for (said, kind, begins, sent) in [
            (Some("flac"), "audio/mpeg", id3, Some("mp3")),
            (Some("flac"), "audio/mpeg", mpeg, Some("mp3")),
            (Some("mp3"), "audio/ogg", b"OggS", Some("ogg")),
            (Some("mp3"), "audio/mpeg", id3, None),
            (Some("OPUS"), "audio/ogg", b"OggS", None),
            // One of the two is not enough.
            (Some("flac"), "audio/flac", id3, None),
            (Some("flac"), "audio/mpeg", b"fLaC", None),
            (Some("m4a"), "audio/mp4", b"\0\0\0\x20ftyp", None),
            (None, "audio/mpeg", id3, None),
        ] {
            assert_eq!(converted_to(said, kind, begins), sent, "{said:?} {kind}");
        }
    }

    #[test]
    fn a_document_is_told_from_sound() {
        for (kind, begins) in [
            ("text/html", &b""[..]),
            ("application/json", b"fLaC"),
            ("application/problem+json", b""),
            ("audio/flac", b"\xef\xbb\xbf\r\n {\"a\":1}"),
            ("", b"<!DOCTYPE html>"),
        ] {
            assert!(is_document(kind, begins), "{kind} {begins:?}");
        }
        for begins in [
            &b"fLaC"[..],
            b"ID3\x04",
            b"\xff\xfb\x90",
            b"OggS",
            b"RIFF",
            b"\0\0\0\x20ftypM4A ",
        ] {
            assert!(!is_document("audio/x", begins), "{begins:?}");
        }
    }
}
