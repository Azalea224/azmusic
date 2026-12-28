// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The stations the user keeps.
//!
//! The directory has no accounts, so what is liked is kept on this
//! computer: one file, `stations.json`, in the folder the provider was
//! given. The file's name is written here and nothing from outside is
//! ever part of a path. It is written beside itself and then put in its
//! place, so that a write cut short leaves the list as it was.
//!
//! A whole station is kept, not its id alone: the list can then be shown
//! and played with the directory out of reach. What is read back is
//! believed no more than a reply of the directory's is.

use std::fs;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};

use azmusic_provider::{ProviderError, Result};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::station::Station;

/// The file's name, and what it is called while it is written and when
/// it was set aside as unreadable.
const FILE: &str = "stations.json";
const BEING_WRITTEN: &str = "stations.json.part";
const SET_ASIDE: &str = "stations.json.unreadable";

/// The most stations that are kept, and the most of the file that is
/// read: a station is a few hundred bytes.
pub(crate) const MOST_KEPT: usize = 2000;
const MOST_READ: u64 = 4 * 1024 * 1024;

/// The stations the user keeps, the one kept last first.
pub(crate) struct Favourites {
    folder: PathBuf,
    /// Whether a stream in the listener's own network is let through: see
    /// [`Station::checked`].
    nearby: bool,
    kept: Mutex<Option<Kept>>,
}

/// What was read from the file.
#[derive(Debug, Clone, Default)]
struct Kept {
    stations: Vec<Station>,
    /// The file was there and could not be read as a list: it is set
    /// aside before another is written in its place.
    spoiled: bool,
}

/// The file's contents, as they are written.
#[derive(Serialize)]
struct OnDisk<'a> {
    version: u32,
    stations: &'a [Station],
}

/// The file's contents, as they are read: each station by itself, so
/// that one that cannot be read costs the list that one.
#[derive(Deserialize)]
struct Read {
    stations: Vec<serde_json::Value>,
}

impl std::fmt::Debug for Favourites {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Favourites").finish_non_exhaustive()
    }
}

impl Favourites {
    /// The stations kept in `folder`. Nothing is read until they are
    /// asked for, and the folder is made when the first is kept.
    pub(crate) fn new(folder: PathBuf, nearby: bool) -> Self {
        Self {
            folder,
            nearby,
            kept: Mutex::new(None),
        }
    }

    /// The stations kept, the one kept last first.
    pub(crate) async fn list(&self) -> Result<Vec<Station>> {
        let mut kept = self.kept.lock().await;
        Ok(self.read(&mut kept).await?.stations.clone())
    }

    /// The ids of the stations kept. Empty when the list cannot be read:
    /// this is for marking rows, which is done all the same.
    pub(crate) async fn ids(&self) -> Vec<String> {
        match self.list().await {
            Ok(stations) => stations.into_iter().map(|station| station.uuid).collect(),
            Err(_) => Vec::new(),
        }
    }

    /// The station kept under an id, if one is.
    pub(crate) async fn find(&self, uuid: &str) -> Option<Station> {
        let stations = self.list().await.ok()?;
        stations.into_iter().find(|station| station.uuid == uuid)
    }

    /// Keeps a station, as the newest. One that is kept already stays
    /// where it is in the list.
    pub(crate) async fn keep(&self, station: Station) -> Result<()> {
        let mut kept = self.kept.lock().await;
        let mut next = self.read_again(&mut kept).await?.clone();
        if next.stations.iter().any(|other| other.uuid == station.uuid) {
            return Ok(());
        }
        if next.stations.len() >= MOST_KEPT {
            return Err(ProviderError::Other(format!(
                "no more than {MOST_KEPT} stations can be kept"
            )));
        }
        next.stations.insert(0, station);
        self.write(&mut kept, next).await
    }

    /// Lets go of a station. One that is not kept is nothing to do.
    pub(crate) async fn let_go(&self, uuid: &str) -> Result<()> {
        let mut kept = self.kept.lock().await;
        let mut next = self.read_again(&mut kept).await?.clone();
        let before = next.stations.len();
        next.stations.retain(|station| station.uuid != uuid);
        if next.stations.len() == before {
            return Ok(());
        }
        self.write(&mut kept, next).await
    }

    /// Takes what the directory now says of a station that is kept, so
    /// that the list follows a station that moved. Says nothing of a
    /// failure: the list is as good as it was.
    pub(crate) async fn bring_up_to_date(&self, station: &Station) {
        let mut kept = self.kept.lock().await;
        let Ok(now) = self.read_again(&mut kept).await else {
            return;
        };
        let mut next = now.clone();
        let Some(old) = next
            .stations
            .iter_mut()
            .find(|other| other.uuid == station.uuid)
        else {
            return;
        };
        if old == station {
            return;
        }
        *old = station.clone();
        if self.write(&mut kept, next).await.is_err() {
            tracing::debug!("a kept station could not be brought up to date");
        }
    }

    /// What is kept, read from the file the first time.
    async fn read<'a>(&self, kept: &'a mut Option<Kept>) -> Result<&'a Kept> {
        if kept.is_none() {
            let file = self.folder.join(FILE);
            let nearby = self.nearby;
            let read = tokio::task::spawn_blocking(move || read_file(&file, nearby))
                .await
                .map_err(|_| not_read())??;
            *kept = Some(read);
        }
        kept.as_ref().ok_or_else(not_read)
    }

    /// The same, read from the file whatever is held of it: before a
    /// change, since another azmusic may have made one.
    async fn read_again<'a>(&self, kept: &'a mut Option<Kept>) -> Result<&'a Kept> {
        *kept = None;
        self.read(kept).await
    }

    /// Writes a new list, and goes by it only once it is on disk.
    async fn write(&self, kept: &mut Option<Kept>, next: Kept) -> Result<()> {
        let folder = self.folder.clone();
        let stations = next.stations.clone();
        let spoiled = next.spoiled;
        tokio::task::spawn_blocking(move || write_file(&folder, stations, spoiled))
            .await
            .map_err(|_| not_written())??;
        *kept = Some(Kept {
            stations: next.stations,
            spoiled: false,
        });
        Ok(())
    }
}

/// Reads the file. One that is not there is an empty list; one that is no
/// list is an empty list that remembers so; one that cannot be read at
/// all is an error, since writing over it would lose what it holds.
fn read_file(file: &Path, nearby: bool) -> Result<Kept> {
    let opened = match fs::File::open(file) {
        Ok(opened) => opened,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Kept::default()),
        Err(_) => return Err(not_read()),
    };
    let mut text = Vec::new();
    opened
        .take(MOST_READ + 1)
        .read_to_end(&mut text)
        .map_err(|_| not_read())?;
    let spoiled = Kept {
        stations: Vec::new(),
        spoiled: true,
    };
    if text.len() as u64 > MOST_READ {
        tracing::warn!("the file of kept radio stations is too long to be one; it is set aside");
        return Ok(spoiled);
    }
    let Ok(on_disk) = serde_json::from_slice::<Read>(&text) else {
        tracing::warn!("the file of kept radio stations could not be read; it is set aside");
        return Ok(spoiled);
    };
    let mut stations: Vec<Station> = Vec::new();
    for station in on_disk.stations.into_iter().take(MOST_KEPT) {
        if let Ok(station) = serde_json::from_value::<Station>(station)
            && let Some(station) = station.checked(nearby)
            && stations.iter().all(|other| other.uuid != station.uuid)
        {
            stations.push(station);
        }
    }
    Ok(Kept {
        stations,
        spoiled: false,
    })
}

/// Writes the list beside the file and puts it in its place. A file that
/// could not be read as a list is set aside first, and if that cannot be
/// done nothing is written.
fn write_file(folder: &Path, stations: Vec<Station>, spoiled: bool) -> Result<()> {
    fs::create_dir_all(folder).map_err(|_| not_written())?;
    let file = folder.join(FILE);
    if spoiled {
        // One that is no longer there was set aside the time before, when
        // the writing after it failed: there is nothing left to keep.
        match fs::rename(&file, folder.join(SET_ASIDE)) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(not_written()),
        }
    }
    let text = serde_json::to_vec_pretty(&OnDisk {
        version: 1,
        stations: &stations,
    })
    .map_err(|_| not_written())?;
    let part = folder.join(BEING_WRITTEN);
    let written = (|| {
        let mut out = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&part)?;
        out.write_all(&text)?;
        out.write_all(b"\n")?;
        out.sync_all()?;
        fs::rename(&part, &file)
    })();
    if written.is_err() {
        // What was begun is of no use to anyone.
        let _ = fs::remove_file(&part);
        return Err(not_written());
    }
    Ok(())
}

fn not_read() -> ProviderError {
    ProviderError::Other("the stations you kept could not be read from this computer".into())
}

fn not_written() -> ProviderError {
    ProviderError::Other("the stations you kept could not be written to this computer".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_set_aside_the_time_before_is_not_looked_for_again() {
        let folder =
            std::env::temp_dir().join(format!("azmusic-radio-set-aside-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a scratch folder");
        // The time before set the spoiled file aside and then could not
        // write: no list is there, and the one in memory still says
        // spoiled.
        std::fs::write(folder.join(SET_ASIDE), "not a list").expect("written");
        write_file(&folder, Vec::new(), true).expect("nothing is in the way");
        assert!(folder.join(FILE).is_file());
        assert_eq!(
            std::fs::read_to_string(folder.join(SET_ASIDE)).expect("still there"),
            "not a list"
        );
        std::fs::remove_dir_all(&folder).expect("removed");
    }
}
