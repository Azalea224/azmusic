// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a provider needs from the computer it runs on.
//!
//! A provider may lean on a program azmusic does not ship, as the YouTube
//! Music provider leans on yt-dlp. Whether that program is there is the
//! provider's to find out and to put into words; the core only keeps the
//! answer and the interface only shows it, so neither learns any program's
//! name.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// How one requirement stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequirementState {
    /// It is there and expected to work.
    Ok,
    /// It was not found.
    Missing,
    /// It is there, in a version too old to be expected to work.
    TooOld,
    /// It is there and does not run, or did not answer.
    Broken,
}

/// One thing a provider needs that azmusic does not bring along, and how
/// it stands on this computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Requirement {
    /// What it is called, such as `yt-dlp`. No two requirements of one
    /// provider share a name.
    pub name: String,
    /// What it is needed for, in a few words for the user.
    pub purpose: String,
    /// How it stands.
    pub state: RequirementState,
    /// Its version, when it is there and said.
    pub version: Option<String>,
    /// Where it was found.
    pub location: Option<PathBuf>,
    /// Something the user may want to know that does not stop playback,
    /// such as that the version is getting old.
    pub note: Option<String>,
    /// How to get it, or how to put it right, in words for the user.
    /// Never empty unless the state is [`RequirementState::Ok`].
    pub advice: String,
}

impl Requirement {
    /// Whether playback can be expected to work as far as this goes.
    pub fn is_met(&self) -> bool {
        self.state == RequirementState::Ok
    }
}

/// Where a program started by name would be found: the first directory of
/// `path` holding a file of that name that may be run. A name with a
/// directory in it is taken as it is.
pub fn find_program(program: &Path, path: Option<&OsStr>) -> Option<PathBuf> {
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
