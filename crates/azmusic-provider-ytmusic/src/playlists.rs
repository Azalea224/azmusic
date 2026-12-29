// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Making, renaming and deleting playlists: what the service takes for a
//! title, and the changes made in this session, remembered for a while.
//!
//! The service's lists lag behind a change, as they do for ratings (see
//! `ratings`): asked for the library's playlists just after one was made
//! or deleted, it may answer as if nothing had happened. So a change the
//! service has taken is trusted over what its lists say for a few minutes
//! afterwards.
//!
//! None of this has met the service: it was written from what the web app
//! is known to send, with no account to try it with.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use azmusic_model::{Item, Playlist};
use azmusic_provider::{ProviderError, Result};

/// The longest title the service gives a playlist, in characters.
pub(crate) const TITLE_MAX: usize = 150;

/// The longest description, in characters.
pub(crate) const DESCRIPTION_MAX: usize = 5000;

/// How long a change made here outweighs what the service lists.
const TRUSTED_FOR: Duration = Duration::from_secs(10 * 60);

/// A title as it is sent: without the spaces around it. One the service
/// would not take is refused here, in words, before anything is sent.
pub(crate) fn title(given: &str) -> Result<&str> {
    let title = given.trim();
    if title.is_empty() {
        return Err(ProviderError::Other("A playlist needs a title.".into()));
    }
    if title.chars().count() > TITLE_MAX {
        return Err(ProviderError::Other(format!(
            "A playlist's title can be {TITLE_MAX} characters at most."
        )));
    }
    if title.contains(['<', '>']) {
        return Err(ProviderError::Other(
            "YouTube Music does not take < or > in a playlist's title.".into(),
        ));
    }
    Ok(title)
}

/// A description as it is sent, checked the same way. It may be empty.
pub(crate) fn description(given: &str) -> Result<&str> {
    let description = given.trim();
    if description.chars().count() > DESCRIPTION_MAX {
        return Err(ProviderError::Other(format!(
            "A playlist's description can be {DESCRIPTION_MAX} characters at most."
        )));
    }
    if description.contains(['<', '>']) {
        return Err(ProviderError::Other(
            "YouTube Music does not take < or > in a playlist's description.".into(),
        ));
    }
    Ok(description)
}

/// Whether a list is one the service keeps itself, which nobody renames
/// or deletes: the liked songs, the saved episodes, a mix, or an album
/// asked for as a playlist.
pub(crate) fn kept_by_the_service(raw: &str) -> bool {
    raw == "LM" || raw == "SE" || raw.starts_with("RD") || raw.starts_with("OLAK5uy_")
}

/// What was done to a playlist.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Change {
    /// It was made, and this is it.
    Made(Playlist),
    /// It has this title now.
    Renamed(String),
    /// It is gone.
    Deleted,
}

/// The changes the service took from this session, by the playlist's id.
#[derive(Debug, Default)]
pub(crate) struct RecentPlaylists {
    changed: HashMap<String, (Change, Instant)>,
}

impl RecentPlaylists {
    /// Remembers a playlist the service has just made.
    pub(crate) fn made(&mut self, playlist: &Playlist, now: Instant) {
        self.forget_old(now);
        self.changed.insert(
            playlist.id.raw().to_owned(),
            (Change::Made(playlist.clone()), now),
        );
    }

    /// Remembers a title the service has just taken.
    pub(crate) fn renamed(&mut self, raw: &str, title: &str, now: Instant) {
        self.forget_old(now);
        let change = match self.changed.remove(raw) {
            // Still not on the service's lists, most likely: it is kept
            // whole, under its new title.
            Some((Change::Made(mut playlist), _)) => {
                playlist.title = title.to_owned();
                Change::Made(playlist)
            }
            _ => Change::Renamed(title.to_owned()),
        };
        self.changed.insert(raw.to_owned(), (change, now));
    }

    /// Remembers that the service has just deleted a playlist.
    pub(crate) fn deleted(&mut self, raw: &str, now: Instant) {
        self.forget_old(now);
        self.changed.insert(raw.to_owned(), (Change::Deleted, now));
    }

    /// Forgets everything, as when another account signs in.
    pub(crate) fn clear(&mut self) {
        self.changed.clear();
    }

    fn forget_old(&mut self, now: Instant) {
        self.changed
            .retain(|_, (_, when)| now.saturating_duration_since(*when) < TRUSTED_FOR);
    }

    /// Puts the remembered changes over the library's playlists as the
    /// service listed them: a deleted one is left out, a renamed one has
    /// its new title, and one made here that the service does not list
    /// yet is put first, the newest at the top. A list may come in parts,
    /// and only the one it `begins` with is the place for those.
    pub(crate) fn settle_library(&mut self, items: &mut Vec<Item>, begins: bool, now: Instant) {
        self.forget_old(now);
        if self.changed.is_empty() {
            return;
        }
        let mut listed = Vec::new();
        items.retain_mut(|item| {
            let Item::Playlist(playlist) = item else {
                return true;
            };
            match self.changed.get(playlist.id.raw()) {
                Some((Change::Deleted, _)) => false,
                Some((Change::Made(made), _)) => {
                    listed.push(playlist.id.raw().to_owned());
                    playlist.title.clone_from(&made.title);
                    true
                }
                Some((Change::Renamed(title), _)) => {
                    playlist.title.clone_from(title);
                    true
                }
                None => true,
            }
        });
        if !begins {
            return;
        }
        let mut missing: Vec<(&Playlist, Instant)> = self
            .changed
            .values()
            .filter_map(|(change, when)| match change {
                Change::Made(made) if !listed.iter().any(|raw| raw == made.id.raw()) => {
                    Some((made, *when))
                }
                _ => None,
            })
            .collect();
        // Oldest first, each put at the top: the newest ends up first.
        missing.sort_by_key(|(_, when)| *when);
        for (made, _) in missing {
            items.insert(0, Item::Playlist(made.clone()));
        }
    }

    /// Puts a remembered title over a playlist's own page as the service
    /// gave it.
    pub(crate) fn settle_page(&mut self, playlist: &mut Playlist, now: Instant) {
        self.forget_old(now);
        match self.changed.get(playlist.id.raw()) {
            Some((Change::Made(made), _)) => playlist.title.clone_from(&made.title),
            Some((Change::Renamed(title), _)) => playlist.title.clone_from(title),
            Some((Change::Deleted, _)) | None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use azmusic_model::{Artwork, PlaylistId, ProviderId};

    use super::*;

    fn playlist(raw: &str, title: &str) -> Playlist {
        let provider = ProviderId::new("ytmusic").expect("a provider id");
        Playlist {
            id: PlaylistId::new(provider, raw).expect("a playlist id"),
            title: title.to_owned(),
            owner: None,
            track_count: None,
            artwork: Artwork::default(),
            editable: false,
        }
    }

    fn titles(items: &[Item]) -> Vec<&str> {
        items
            .iter()
            .filter_map(|item| match item {
                Item::Playlist(playlist) => Some(playlist.title.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_title_is_trimmed_and_one_the_service_would_refuse_is_refused_here() {
        assert_eq!(title("  Evening \n").expect("a title"), "Evening");
        assert!(title("   ").is_err());
        assert!(title("").is_err());
        // Counted in characters, not bytes.
        let longest = "é".repeat(TITLE_MAX);
        assert_eq!(title(&longest).expect("as long as it may be"), longest);
        assert!(title(&"é".repeat(TITLE_MAX + 1)).is_err());
        // Spaces around it do not count.
        assert!(title(&format!("  {longest}  ")).is_ok());
        assert!(title("<b>Evening</b>").is_err());
        assert!(title("1 > 2").is_err());

        assert_eq!(description("  ").expect("may be empty"), "");
        assert_eq!(description(" Slow ones. ").expect("fine"), "Slow ones.");
        assert!(description(&"a".repeat(DESCRIPTION_MAX)).is_ok());
        assert!(description(&"a".repeat(DESCRIPTION_MAX + 1)).is_err());
        assert!(description("<script>").is_err());
    }

    #[test]
    fn the_lists_the_service_keeps_are_told_from_the_users_own() {
        for kept in [
            "LM",
            "SE",
            "RDCLAK5uy_abc",
            "RDAMVMdQw4w9WgXcQ",
            "OLAK5uy_abc",
        ] {
            assert!(kept_by_the_service(kept), "{kept}");
        }
        for own in ["PLabc", "PLLM", "VLPLabc", "LMx"] {
            assert!(!kept_by_the_service(own), "{own}");
        }
    }

    #[test]
    fn a_playlist_made_here_is_listed_before_the_service_lists_it() {
        let start = Instant::now();
        let mut recent = RecentPlaylists::default();
        recent.made(&playlist("PLfirst", "First"), start);
        recent.made(
            &playlist("PLsecond", "Second"),
            start + Duration::from_secs(1),
        );

        // The service has not caught up: neither is on its list.
        let mut listed = vec![Item::Playlist(playlist("PLold", "Old"))];
        recent.settle_library(&mut listed, true, start + Duration::from_secs(2));
        assert_eq!(titles(&listed), ["Second", "First", "Old"]);

        // Once it lists one, that one is not listed twice.
        let mut listed = vec![
            Item::Playlist(playlist("PLfirst", "First")),
            Item::Playlist(playlist("PLold", "Old")),
        ];
        recent.settle_library(&mut listed, true, start + Duration::from_secs(2));
        assert_eq!(titles(&listed), ["Second", "First", "Old"]);
    }

    #[test]
    fn a_rename_and_a_delete_show_on_a_list_that_has_not_caught_up() {
        let start = Instant::now();
        let mut recent = RecentPlaylists::default();
        recent.renamed("PLa", "Late evening", start);
        recent.deleted("PLb", start);
        let mut listed = vec![
            Item::Playlist(playlist("PLa", "Evening")),
            Item::Playlist(playlist("PLb", "Morning")),
            Item::Playlist(playlist("PLc", "Noon")),
        ];
        recent.settle_library(&mut listed, true, start);
        assert_eq!(titles(&listed), ["Late evening", "Noon"]);

        // The playlist's own page has its new title too.
        let mut page = playlist("PLa", "Evening");
        recent.settle_page(&mut page, start);
        assert_eq!(page.title, "Late evening");
        let mut other = playlist("PLc", "Noon");
        recent.settle_page(&mut other, start);
        assert_eq!(other.title, "Noon");
    }

    #[test]
    fn one_made_then_renamed_then_deleted_follows_each_change() {
        let start = Instant::now();
        let mut recent = RecentPlaylists::default();
        recent.made(&playlist("PLnew", "Evening"), start);
        recent.renamed("PLnew", "Late evening", start);
        let mut listed = Vec::new();
        recent.settle_library(&mut listed, true, start);
        assert_eq!(titles(&listed), ["Late evening"]);
        // Listed by the service under the title it was made with.
        let mut listed = vec![Item::Playlist(playlist("PLnew", "Evening"))];
        recent.settle_library(&mut listed, true, start);
        assert_eq!(titles(&listed), ["Late evening"]);

        recent.deleted("PLnew", start);
        let mut listed = vec![Item::Playlist(playlist("PLnew", "Evening"))];
        recent.settle_library(&mut listed, true, start);
        assert!(listed.is_empty());
        let mut listed = Vec::new();
        recent.settle_library(&mut listed, true, start);
        assert!(listed.is_empty(), "a deleted one is not put back");
    }

    #[test]
    fn a_new_playlist_stands_once_in_a_list_that_comes_in_parts() {
        let now = Instant::now();
        let mut recent = RecentPlaylists::default();
        recent.made(&playlist("PLnew", "Evening"), now);
        recent.deleted("PLgone", now);
        let mut first = vec![Item::Playlist(playlist("PLa", "Morning"))];
        recent.settle_library(&mut first, true, now);
        assert_eq!(titles(&first), ["Evening", "Morning"]);
        let mut later = vec![
            Item::Playlist(playlist("PLgone", "Noon")),
            Item::Playlist(playlist("PLb", "Night")),
        ];
        recent.settle_library(&mut later, false, now);
        assert_eq!(titles(&later), ["Night"]);
    }

    #[test]
    fn the_service_is_believed_again_after_a_while() {
        let start = Instant::now();
        let mut recent = RecentPlaylists::default();
        recent.made(&playlist("PLnew", "Evening"), start);
        recent.deleted("PLgone", start);
        let later = start + TRUSTED_FOR + Duration::from_secs(1);
        let mut listed = vec![Item::Playlist(playlist("PLgone", "Morning"))];
        recent.settle_library(&mut listed, true, later);
        assert_eq!(titles(&listed), ["Morning"]);

        recent.deleted("PLgone", later);
        recent.clear();
        let mut listed = vec![Item::Playlist(playlist("PLgone", "Morning"))];
        recent.settle_library(&mut listed, true, later);
        assert_eq!(titles(&listed), ["Morning"]);
    }
}
