// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! A show as it is held in memory: with a way to an episode by its id.

use std::ops::Deref;

use crate::feed::{Episode, Show};

/// A show whose episodes are found by their ids without going through all
/// of them. A listener's shows can have half a million between them, and
/// one is looked for at every note of how far it was heard.
#[derive(Default)]
pub(crate) struct Known {
    show: Show,
    /// Where each episode is in the show, in the order of their ids: four
    /// bytes for one, where a map would repeat its id.
    by_id: Vec<u32>,
}

impl From<Show> for Known {
    fn from(show: Show) -> Self {
        let id = |at: &u32| show.episodes[*at as usize].id.as_str();
        let mut by_id: Vec<u32> = (0..).take(show.episodes.len()).collect();
        by_id.sort_unstable_by(|one, other| id(one).cmp(id(other)));
        Self { show, by_id }
    }
}

impl Deref for Known {
    type Target = Show;

    fn deref(&self) -> &Show {
        &self.show
    }
}

impl Known {
    pub(crate) fn episode(&self, id: &str) -> Option<&Episode> {
        let episode = |at: u32| self.show.episodes.get(at as usize);
        let found = self
            .by_id
            .binary_search_by(|at| episode(*at).map(|one| one.id.as_str()).cmp(&Some(id)));
        episode(self.by_id[found.ok()?])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_episode_is_found_by_its_id_and_nothing_else_is() {
        let episode = |id: &str| Episode {
            id: id.into(),
            title: format!("Night {id}"),
            audio: String::new(),
            at: None,
            offset: 0,
            seconds: None,
            about: None,
            picture: None,
            explicit: false,
        };
        let known = Known::from(Show {
            episodes: ["c", "a", "d", "b"].map(episode).into(),
            ..Show::default()
        });
        for id in ["a", "b", "c", "d"] {
            let found = known.episode(id).expect("it is there");
            assert_eq!(found.title, format!("Night {id}"));
        }
        for id in ["", "aa", "e"] {
            assert!(known.episode(id).is_none(), "{id}");
        }
        assert!(Known::default().episode("a").is_none());
        assert_eq!(known.episodes[0].id, "c", "the order is the show's");
    }
}
