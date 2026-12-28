// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What was saved and the offline playlists, as a music source.
//!
//! The Offline source lists songs and plays none: every song it shows
//! keeps the id of the source it came from (`ytmusic:…`, `local:…`), and
//! is played by the core as any song of that source is, from its saved
//! file when there is one. So [`Provider::playback`] here finds nothing,
//! whatever it is asked for.
//!
//! That is also why it cannot be held to
//! [`check_conformance`](azmusic_provider::testkit::check_conformance),
//! which needs a track the provider plays and wants every id a provider
//! lists to be its own. It is held to
//! [`check_trackless`](azmusic_provider::testkit::check_trackless)
//! instead, which is the same rules without those two, and its tests look
//! at what it lists by hand: the playlists carry its id, the songs do
//! not.

use std::sync::Arc;

use async_trait::async_trait;
use azmusic_model::{
    Album, AlbumId, Artist, ArtistId, Item, Page, Playlist, PlaylistId, ProviderId, SearchFilter,
    SearchQuery, SearchResults, Shelf, Track, TrackId,
};
use azmusic_provider::{
    Capabilities, Capability, LibrarySection, NewPlaylist, Playback, Provider, ProviderError,
    ResolveOptions, Result, SourceKind,
};

use super::OFFLINE_SOURCE;
use super::store::Store;

/// How many of the songs saved last the home page shows.
const RECENT: usize = 30;

/// The source that lists what the store holds.
#[derive(Debug)]
pub(crate) struct OfflineSource {
    id: ProviderId,
    store: Arc<Store>,
}

/// Runs work that touches the disk where it holds up nobody else.
pub(crate) async fn off_the_workers<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| ProviderError::Other("The offline library was interrupted.".into()))
}

/// Whether a track's title, an artist of it or its album holds `needle`,
/// which is in lower case.
fn matches(track: &Track, needle: &str) -> bool {
    let has = |text: &str| text.to_lowercase().contains(needle);
    has(&track.title)
        || track.artists.iter().any(|artist| has(&artist.name))
        || track.album.as_ref().is_some_and(|album| has(&album.title))
}

impl OfflineSource {
    /// The source over a store, or `None` if its id cannot be made,
    /// which it always can.
    pub(crate) fn new(store: Arc<Store>) -> Option<Self> {
        let id = ProviderId::new(OFFLINE_SOURCE).ok()?;
        Some(Self { id, store })
    }

    /// A playlist's id, if it is one this source could have.
    fn own(&self, playlist: &PlaylistId) -> Result<PlaylistId> {
        if playlist.provider() == &self.id {
            Ok(playlist.clone())
        } else {
            Err(ProviderError::NotFound(playlist.to_string()))
        }
    }

    /// The tracks with these ids as the store has them. A track it has
    /// never seen cannot be listed by id alone: nothing would be known
    /// of it but the id.
    fn known(&self, ids: &[TrackId]) -> Result<Vec<Track>> {
        ids.iter()
            .map(|id| {
                self.store
                    .known(id)
                    .ok_or_else(|| ProviderError::NotFound(id.to_string()))
            })
            .collect()
    }
}

#[async_trait]
impl Provider for OfflineSource {
    fn id(&self) -> &ProviderId {
        &self.id
    }

    fn display_name(&self) -> &str {
        "Offline"
    }

    fn kind(&self) -> SourceKind {
        SourceKind::Saved
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::none()
            .with(Capability::Home)
            .with(Capability::Search)
            .with(Capability::Catalog)
            .with(Capability::Library)
            .with(Capability::PlaylistEditing)
    }

    /// Nothing: no track is this source's own.
    async fn playback(&self, track: &TrackId, _options: &ResolveOptions) -> Result<Playback> {
        Err(ProviderError::NotFound(track.to_string()))
    }

    /// The playlists, and the songs saved last.
    async fn home(&self) -> Result<Page> {
        let playlists: Vec<Item> = self
            .store
            .playlists()
            .into_iter()
            .map(Item::Playlist)
            .collect();
        let recent: Vec<Item> = self
            .store
            .saved_tracks()
            .into_iter()
            .take(RECENT)
            .map(Item::Track)
            .collect();
        let shelves = [("Playlists", playlists), ("Recently saved", recent)]
            .into_iter()
            .filter(|(_, items)| !items.is_empty())
            .map(|(title, items)| Shelf {
                title: title.to_owned(),
                items,
            })
            .collect();
        Ok(Page {
            title: "Offline".to_owned(),
            shelves,
        })
    }

    /// Looks through the saved songs, the songs in the playlists and the
    /// playlists' titles for the text, whatever its case.
    async fn search(&self, query: &SearchQuery) -> Result<SearchResults> {
        let needle = query.text.trim().to_lowercase();
        if needle.is_empty() {
            return Ok(SearchResults::default());
        }
        let wanted = |filter| query.filter.is_none() || query.filter == Some(filter);
        let mut shelves = Vec::new();
        if wanted(SearchFilter::Tracks) {
            let songs: Vec<Item> = self
                .store
                .all_tracks()
                .into_iter()
                .filter(|track| matches(track, &needle))
                .map(Item::Track)
                .collect();
            shelves.push(("Songs", songs));
        }
        if wanted(SearchFilter::Playlists) {
            let playlists: Vec<Item> = self
                .store
                .playlists()
                .into_iter()
                .filter(|playlist| playlist.title.to_lowercase().contains(&needle))
                .map(Item::Playlist)
                .collect();
            shelves.push(("Playlists", playlists));
        }
        Ok(SearchResults {
            top: None,
            shelves: shelves
                .into_iter()
                .filter(|(_, items)| !items.is_empty())
                .map(|(title, items)| Shelf {
                    title: title.to_owned(),
                    items,
                })
                .collect(),
        })
    }

    /// No album is this source's: a saved song's album is its own
    /// source's to open.
    async fn album(&self, id: &AlbumId) -> Result<(Album, Vec<Track>)> {
        Err(ProviderError::NotFound(id.to_string()))
    }

    /// Nor any artist.
    async fn artist(&self, id: &ArtistId) -> Result<(Artist, Page)> {
        Err(ProviderError::NotFound(id.to_string()))
    }

    async fn playlist(&self, id: &PlaylistId) -> Result<(Playlist, Vec<Track>)> {
        self.store
            .playlist(id)
            .ok_or_else(|| ProviderError::NotFound(id.to_string()))
    }

    /// The two parts [`Self::library`] has something in.
    fn library_sections(&self) -> Vec<LibrarySection> {
        vec![LibrarySection::Playlists, LibrarySection::Tracks]
    }

    /// The playlists, and every saved song with the one saved last
    /// first. It keeps no albums and follows no artists, so those parts
    /// are empty; the rest it does not have.
    async fn library(&self, section: LibrarySection) -> Result<Vec<Item>> {
        let missing = match section {
            LibrarySection::Playlists => {
                let playlists = self.store.playlists();
                return Ok(playlists.into_iter().map(Item::Playlist).collect());
            }
            LibrarySection::Tracks => {
                let saved = self.store.saved_tracks();
                return Ok(saved.into_iter().map(Item::Track).collect());
            }
            LibrarySection::Albums | LibrarySection::Artists => return Ok(Vec::new()),
            LibrarySection::Liked => Capability::Rating,
            LibrarySection::History => Capability::History,
            LibrarySection::Podcasts => Capability::Podcasts,
            LibrarySection::Uploads => Capability::Uploads,
        };
        Err(ProviderError::Unsupported(missing))
    }

    /// Adds tracks the store has seen before: saved ones, and ones in
    /// another offline playlist. The core adds any track at all, with
    /// what is known of it (`Command::AddToOfflinePlaylist`).
    async fn playlist_add(&self, playlist: &PlaylistId, tracks: &[TrackId]) -> Result<()> {
        let playlist = self.own(playlist)?;
        let tracks = self.known(tracks)?;
        let store = self.store.clone();
        off_the_workers(move || store.add_to_playlist(&playlist, tracks)).await??;
        Ok(())
    }

    async fn playlist_remove(&self, playlist: &PlaylistId, tracks: &[TrackId]) -> Result<()> {
        let playlist = self.own(playlist)?;
        let (store, tracks) = (self.store.clone(), tracks.to_vec());
        off_the_workers(move || store.remove_from_playlist(&playlist, &tracks)).await?
    }

    /// Makes a playlist, empty or of tracks the store has seen before.
    /// Who may see it and what it says about itself are not kept: it is
    /// on this computer and nowhere else, and has a title only.
    async fn playlist_create(&self, new: &NewPlaylist) -> Result<Playlist> {
        let tracks = self.known(&new.tracks)?;
        let (store, title) = (self.store.clone(), new.title.clone());
        let (playlist, _) =
            off_the_workers(move || store.create_playlist(&title, tracks)).await??;
        Ok(playlist)
    }

    /// Gives a playlist another title. A description is not kept.
    async fn playlist_edit(
        &self,
        playlist: &PlaylistId,
        title: Option<&str>,
        _description: Option<&str>,
    ) -> Result<()> {
        let playlist = self.own(playlist)?;
        let Some(title) = title.map(str::to_owned) else {
            // Only a description: there is still a playlist to have it.
            return self.playlist(&playlist).await.map(|_| ());
        };
        let store = self.store.clone();
        off_the_workers(move || store.rename_playlist(&playlist, &title)).await?
    }

    /// Deletes a playlist. The songs it listed stay saved.
    async fn playlist_delete(&self, playlist: &PlaylistId) -> Result<()> {
        let playlist = self.own(playlist)?;
        let store = self.store.clone();
        off_the_workers(move || store.delete_playlist(&playlist)).await?
    }
}
