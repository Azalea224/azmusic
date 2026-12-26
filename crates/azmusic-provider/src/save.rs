// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Saving a track as a file, to play it later with no network.
//!
//! Whoever keeps the saved music (the core) says where a file goes and
//! what it is called; a provider that advertises
//! [`Capability::Saving`](crate::Capability::Saving) puts the audio there
//! and says what it wrote. The provider never picks a name, so nothing a
//! service says (a title, an artist) ever becomes part of a path.
//!
//! What both sides can count on:
//!
//! - The provider writes only inside [`SaveTarget::folder`], and only
//!   files or folders whose names begin with [`SaveTarget::stem`]. What it
//!   needs while it works goes under [`SaveTarget::scratch`].
//! - The audio ends up at [`SaveTarget::audio`] and a cover, when the
//!   provider could fetch one, at [`SaveTarget::cover`].
//! - A save that fails, or whose future is dropped, leaves nothing behind
//!   that it can still remove, and no program running.
//! - Whoever asked checks what came back with [`SaveTarget::holds`] before
//!   believing it.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Where a provider is to put a track it saves, and under which name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveTarget {
    /// The folder the files go into. It is there, and absolute.
    pub folder: PathBuf,
    /// What the files are called, without an extension: lowercase ASCII
    /// letters, digits and `-` only, which is what [`SaveTarget::new`]
    /// takes.
    pub stem: String,
}

/// What a provider wrote for one track.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedFile {
    /// The audio: [`SaveTarget::audio`] with the extension of what it is.
    pub audio: PathBuf,
    /// The track's cover: [`SaveTarget::cover`]. `None` when there is none
    /// or it could not be fetched, which is no reason for a save to fail.
    pub cover: Option<PathBuf>,
    /// What the user is to hear about a save that worked: that the song
    /// came at less than was wished for, say. Whole sentences of the
    /// provider's own, never a server's or a program's words, and nothing
    /// about an account: the core shows them and writes them to the log.
    /// It says the first of a batch, so an album is one message.
    pub note: Option<String>,
}

impl SaveTarget {
    /// A target, or `None` for a folder that is not absolute or a stem
    /// with anything in it but lowercase ASCII letters, digits and `-`.
    pub fn new(folder: impl Into<PathBuf>, stem: impl Into<String>) -> Option<Self> {
        let (folder, stem) = (folder.into(), stem.into());
        let plain = !stem.is_empty()
            && stem
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        (folder.is_absolute() && plain).then_some(Self { folder, stem })
    }

    /// Where the audio goes: `<folder>/<stem>.<extension>`. `None` for an
    /// extension that is not one ([`is_extension`]).
    pub fn audio(&self, extension: &str) -> Option<PathBuf> {
        is_extension(extension).then(|| self.folder.join(format!("{}.{extension}", self.stem)))
    }

    /// Where the cover goes: `<folder>/<stem>.cover.<extension>`. `None`
    /// for an extension that is not one.
    pub fn cover(&self, extension: &str) -> Option<PathBuf> {
        is_extension(extension)
            .then(|| self.folder.join(format!("{}.cover.{extension}", self.stem)))
    }

    /// A place of the provider's own for what it needs while it works: a
    /// file or a folder, as it likes, that it removes before it answers.
    /// `<folder>/<stem>.part`.
    pub fn scratch(&self) -> PathBuf {
        self.folder.join(format!("{}.part", self.stem))
    }

    /// Whether `path` is a file this target could have been saved as:
    /// directly inside the folder, named `<stem>.<extension>` or
    /// `<stem>.cover.<extension>`. Judged by the name alone; whether it
    /// is there, and a regular file, is for whoever asks to look.
    pub fn holds(&self, path: &Path) -> bool {
        if path.parent() != Some(self.folder.as_path()) {
            return false;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            return false;
        };
        let Some(rest) = name
            .strip_prefix(self.stem.as_str())
            .and_then(|rest| rest.strip_prefix('.'))
        else {
            return false;
        };
        is_extension(rest.strip_prefix("cover.").unwrap_or(rest))
    }
}

/// Whether `text` can be a saved file's extension: one to five lowercase
/// ASCII letters or digits, and neither `part`, which is the scratch
/// place's, nor `cover`, which marks the picture.
pub fn is_extension(text: &str) -> bool {
    (1..=5).contains(&text.len())
        && text != "part"
        && text != "cover"
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_target_takes_a_plain_name_in_an_absolute_folder() {
        assert!(SaveTarget::new("/music", "a1-b2").is_some());
        for (folder, stem) in [
            ("music", "a1"),
            ("/music", ""),
            ("/music", "A1"),
            ("/music", "a/b"),
            ("/music", ".."),
            ("/music", "a.b"),
            ("/music", "a b"),
        ] {
            assert_eq!(SaveTarget::new(folder, stem), None, "{folder} {stem}");
        }
    }

    #[test]
    fn files_are_named_after_the_stem() {
        let target = SaveTarget::new("/music", "abc").expect("a plain target");
        assert_eq!(target.audio("opus"), Some("/music/abc.opus".into()));
        assert_eq!(target.cover("jpg"), Some("/music/abc.cover.jpg".into()));
        assert_eq!(target.scratch(), PathBuf::from("/music/abc.part"));
        for extension in ["", "toolong", "JPG", "a/b", "..", "part", "cover", "a.b"] {
            assert_eq!(target.audio(extension), None, "{extension}");
            assert_eq!(target.cover(extension), None, "{extension}");
        }
    }

    #[test]
    fn only_its_own_files_are_held() {
        let target = SaveTarget::new("/music", "abc").expect("a plain target");
        for path in ["/music/abc.flac", "/music/abc.cover.png", "/music/abc.m4a"] {
            assert!(target.holds(Path::new(path)), "{path}");
        }
        for path in [
            "/music/abcd.flac",
            "/music/abc",
            "/music/abc.part",
            "/music/abc.cover",
            "/music/abc.",
            "/music/sub/abc.flac",
            "/elsewhere/abc.flac",
            "/music/abc.cover.cover.jpg",
            "/music/abc.flac.exe",
            "/music/../music/abc.flac",
            "abc.flac",
        ] {
            assert!(!target.holds(Path::new(path)), "{path}");
        }
    }
}
