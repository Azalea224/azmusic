// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What is kept between runs, in the one folder the provider may write to:
//! what the tags said (`index.json`) and the covers taken out of files
//! (`art/`). Losing any of it costs a longer scan and nothing else, so
//! nothing here fails: it is logged and gone without.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::scan::Record;
use crate::tags::Embedded;
use crate::text::digest;

/// Raised when [`Record`] changes or files are to be read differently: an
/// index of another version is not used.
const VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct Saved<R> {
    version: u32,
    records: Vec<R>,
}

/// Reads the kept index. Empty when there is none that can be used.
pub(crate) fn load(folder: &Path) -> HashMap<PathBuf, Record> {
    let Ok(text) = fs::read(folder.join("index.json")) else {
        return HashMap::new();
    };
    match serde_json::from_slice::<Saved<Record>>(&text) {
        Ok(saved) if saved.version == VERSION => saved
            .records
            .into_iter()
            .map(|record| (record.path.clone(), record))
            .collect(),
        Ok(_) => HashMap::new(),
        Err(error) => {
            tracing::debug!(%error, "the kept index of the music folders cannot be read");
            HashMap::new()
        }
    }
}

/// Writes the index and says whether everything is in it now. A file whose
/// path is not UTF-8 is left out, since JSON cannot hold it: it is read
/// again in the next run.
pub(crate) fn save(folder: &Path, records: &HashMap<PathBuf, Record>) -> bool {
    let saved = Saved {
        version: VERSION,
        records: records
            .values()
            .filter(|record| record.path.to_str().is_some())
            .collect::<Vec<_>>(),
    };
    let result = serde_json::to_vec(&saved)
        .map_err(io::Error::from)
        .and_then(|text| write(folder, "index.json", &text));
    if let Err(error) = &result {
        tracing::warn!(%error, "the index of the music folders could not be kept");
    }
    result.is_ok() && saved.records.len() == records.len()
}

/// Writes a file whole or not at all.
fn write(folder: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    // For the user alone: it lists what they listen to.
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)?;
    let unfinished = folder.join(format!("{name}.{}.part", std::process::id()));
    let result =
        fs::write(&unfinished, bytes).and_then(|()| fs::rename(&unfinished, folder.join(name)));
    if result.is_err() {
        // What is left of it is of no use, and there may be nothing left.
        let _ = fs::remove_file(&unfinished);
    }
    result
}

/// The covers taken out of files, each named after what is in it, so that
/// an album's tracks share one.
#[derive(Debug)]
pub(crate) struct Art {
    folder: PathBuf,
    there: HashSet<String>,
}

impl Art {
    pub(crate) fn open(cache: &Path) -> Self {
        let folder = cache.join("art");
        let there = fs::read_dir(&folder)
            .into_iter()
            .flatten()
            .filter_map(|entry| {
                let entry = entry.ok()?;
                // The name of one can outlive a loss of power that what was
                // in it did not.
                let written = entry.metadata().is_ok_and(|file| file.len() > 0);
                written.then(|| entry.file_name().into_string().ok())?
            })
            .filter(|name| is_art_name(name))
            .collect();
        Self { folder, there }
    }

    pub(crate) fn has(&self, name: &str) -> bool {
        self.there.contains(name)
    }

    /// Keeps a picture and gives its name. `None` when it cannot be kept.
    pub(crate) fn keep(&mut self, picture: &Embedded) -> Option<String> {
        let name = format!("{}.{}", digest(&[&picture.bytes]), picture.ending);
        if !self.has(&name) {
            if let Err(error) = write(&self.folder, &name, &picture.bytes) {
                tracing::debug!(%error, "a cover could not be kept");
                return None;
            }
            self.there.insert(name.clone());
        }
        Some(name)
    }

    /// Where a kept picture is. The name comes out of the kept index, so
    /// only one this type could have made leads anywhere.
    pub(crate) fn path(&self, name: &str) -> Option<PathBuf> {
        is_art_name(name).then(|| self.folder.join(name))
    }

    /// Removes the pictures no file has any more.
    pub(crate) fn keep_only(&mut self, used: &HashSet<&str>) {
        self.there.retain(|name| {
            used.contains(name.as_str()) || fs::remove_file(self.folder.join(name)).is_err()
        });
    }
}

fn is_art_name(name: &str) -> bool {
    name.split_once('.').is_some_and(|(stem, ending)| {
        stem.len() == 32
            && stem.bytes().all(|b| b.is_ascii_hexdigit())
            && matches!(ending, "jpg" | "png")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_name_of_its_own_leads_to_a_picture() {
        let art = Art {
            folder: "/cache/art".into(),
            there: HashSet::new(),
        };
        let own = format!("{}.jpg", "0a".repeat(16));
        assert_eq!(art.path(&own), Some(Path::new("/cache/art").join(&own)));
        for other in ["../../etc/passwd", "/etc/passwd", "a.jpg", "", "cover.png"] {
            assert_eq!(art.path(other), None, "{other}");
        }
    }
}
