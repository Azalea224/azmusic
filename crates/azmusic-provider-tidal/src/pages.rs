// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the provider asks Tidal for: search, the catalogue's pages, the
//! user's collection, likes, playlist edits and, where allowed, a stream.
//!
//! Each request names the relationships it wants along (`include`), so a
//! page costs one request and a long list one more for each further
//! page. The description bounds an `include` at three levels and ten
//! names by default; every request here stays inside that.

use azmusic_model::{
    Album, AlbumId, AlbumRef, Artist, ArtistId, Item, LikeStatus, Page, Playlist, PlaylistId,
    SearchFilter, SearchQuery, SearchResults, Shelf, Track, TrackId,
};
use azmusic_provider::{
    AudioQuality, Capability, LibrarySection, NewPlaylist, PlaylistPrivacy, ProviderError,
    ResolveOptions, Result, StreamDescriptor,
};
use reqwest::Method;
use serde_json::{Value, json};

use crate::doc::{self, Index, Mention, Reader};
use crate::{Said, Signed, TidalProvider, Who};

/// The most pages of one list that are asked for. Tidal chooses a page's
/// size (twenty rows, in its examples); a list longer than this comes
/// back cut short.
const MOST_PAGES: usize = 50;
/// The most tracks one request may add to a playlist, by the description.
const MOST_ADDED: usize = 50;

/// Why playback is off, in the words the user sees.
const PLAYBACK_OFF: &str = "Tidal lets other applications play its music only through Tidal's \
     own player, which azmusic is not. Tidal's catalogue and your collection can be looked \
     through here; to listen, open the track in Tidal";

/// A track's and an album's relationships, as a track row needs them.
const TRACK_PARTS: &str = "artists,albums.coverArt";

fn not_found(what: &str) -> ProviderError {
    ProviderError::NotFound(format!("Tidal has no such {what}"))
}

fn unreadable(what: &str) -> ProviderError {
    ProviderError::Incompatible(format!("Tidal's answer did not hold the {what}"))
}

/// A list of things to add to or take out of a relationship.
fn listed(kind: &str, ids: &[&str]) -> Value {
    json!({ "data": ids.iter().map(|id| json!({ "id": id, "type": kind })).collect::<Vec<_>>() })
}

impl TidalProvider {
    /// Tidal's id for whoever is signed in.
    async fn user_id(&self) -> Option<String> {
        match &*self.signed().await {
            Signed::In(kept) => Some(kept.user_id.clone()),
            _ => None,
        }
    }

    /// The rows of a list, a page at a time from `cursor` on (the first
    /// page when there is none). What each answer holds goes into
    /// `index`; the rows come back in order.
    async fn rows(
        &self,
        who: Who,
        path: &str,
        query: &[(&str, &str)],
        mut cursor: Option<String>,
        most_pages: usize,
        index: &mut Index,
    ) -> Result<Vec<Mention>> {
        let mut rows = Vec::new();
        for _ in 0..most_pages {
            let document = {
                let mut query = query.to_vec();
                if let Some(cursor) = &cursor {
                    query.push(("page[cursor]", cursor));
                }
                self.get(who, path, &query).await?
            };
            index.take_in(&document);
            rows.extend(doc::mentions(&document["data"]));
            let next = doc::next_cursor(&document["links"]);
            // A cursor that does not move on would be asked for ever.
            if next.is_none() || next == cursor {
                return Ok(rows);
            }
            cursor = next;
        }
        tracing::debug!(path, "a list was longer than is read, and is cut short");
        Ok(rows)
    }

    /// The first rows a page's own answer listed under `relationship`,
    /// and then the rest from that relationship's own address.
    async fn all_of(
        &self,
        resource: &Value,
        relationship: &str,
        path: &str,
        include: &str,
        index: &mut Index,
    ) -> Result<Vec<Mention>> {
        let mut rows = doc::related(resource, relationship);
        let links = &resource["relationships"][relationship]["links"];
        if let Some(cursor) = doc::next_cursor(links) {
            let query = [("include", include)];
            rows.extend(
                self.rows(
                    Who::Anyone,
                    path,
                    &query,
                    Some(cursor),
                    MOST_PAGES - 1,
                    index,
                )
                .await?,
            );
        }
        Ok(rows)
    }

    pub(crate) async fn find(&self, query: &SearchQuery) -> Result<SearchResults> {
        let text = query.text.trim();
        if text.is_empty() {
            return Ok(SearchResults::default());
        }
        // Ten names is the most one request may include, so a search for
        // everything leaves the playlists' covers out; a search for
        // playlists alone has them.
        let (include, kinds): (&str, &[(&str, &str)]) = match query.filter {
            None => (
                "tracks.artists,tracks.albums.coverArt,albums.artists,albums.coverArt,artists.profileArt,playlists",
                &[
                    ("tracks", "Songs"),
                    ("albums", "Albums"),
                    ("artists", "Artists"),
                    ("playlists", "Playlists"),
                ],
            ),
            Some(SearchFilter::Tracks) => (
                "tracks.artists,tracks.albums.coverArt",
                &[("tracks", "Songs")],
            ),
            Some(SearchFilter::Albums) => {
                ("albums.artists,albums.coverArt", &[("albums", "Albums")])
            }
            Some(SearchFilter::Artists) => ("artists.profileArt", &[("artists", "Artists")]),
            Some(SearchFilter::Playlists) => ("playlists.coverArt", &[("playlists", "Playlists")]),
            // Tidal's API has no podcasts.
            Some(SearchFilter::Podcasts | SearchFilter::Episodes) => {
                return Ok(SearchResults::default());
            }
        };
        let document = self
            .get(
                Who::Anyone,
                "/searchResults",
                &[("filter[query]", text), ("include", include)],
            )
            .await?;
        let mut index = Index::default();
        index.take_in(&document);
        // "A collection containing exactly one search results resource."
        let found = match &document["data"] {
            Value::Array(many) => many.first().unwrap_or(&Value::Null),
            one => one,
        };
        let reader = Reader {
            provider: &self.id,
            index: &index,
            user: None,
        };
        let shelves = kinds
            .iter()
            .map(|(relationship, title)| Shelf {
                title: (*title).to_owned(),
                items: reader.items(&doc::related(found, relationship)),
            })
            .filter(|shelf| !shelf.items.is_empty())
            .collect();
        Ok(SearchResults { top: None, shelves })
    }

    pub(crate) async fn one_track(&self, id: &TrackId) -> Result<Track> {
        if !self.is_mine(id.provider(), id.raw()) {
            return Err(not_found("track"));
        }
        let document = self
            .get(
                Who::Anyone,
                &format!("/tracks/{}", id.raw()),
                &[("include", TRACK_PARTS)],
            )
            .await?;
        let mut index = Index::default();
        index.take_in(&document);
        Reader {
            provider: &self.id,
            index: &index,
            user: None,
        }
        .track(id.raw())
        .ok_or_else(|| unreadable("track"))
    }

    pub(crate) async fn album_page(&self, id: &AlbumId) -> Result<(Album, Vec<Track>)> {
        if !self.is_mine(id.provider(), id.raw()) {
            return Err(not_found("album"));
        }
        let path = format!("/albums/{}", id.raw());
        let document = self
            .get(
                Who::Anyone,
                &path,
                &[("include", "artists,coverArt,items.artists")],
            )
            .await?;
        let mut index = Index::default();
        index.take_in(&document);
        let rows = self
            .all_of(
                &document["data"],
                "items",
                &format!("{path}/relationships/items"),
                "items.artists",
                &mut index,
            )
            .await?;
        let reader = Reader {
            provider: &self.id,
            index: &index,
            user: None,
        };
        let album = reader.album(id.raw()).ok_or_else(|| unreadable("album"))?;
        // The tracks were not asked for their album: it is this one.
        let mut tracks = reader.tracks(&rows);
        for track in &mut tracks {
            track.album = Some(AlbumRef {
                id: Some(album.id.clone()),
                title: album.title.clone(),
            });
            track.artwork = album.artwork.clone();
        }
        Ok((album, tracks))
    }

    pub(crate) async fn artist_page(&self, id: &ArtistId) -> Result<(Artist, Page)> {
        if !self.is_mine(id.provider(), id.raw()) {
            return Err(not_found("artist"));
        }
        let path = format!("/artists/{}", id.raw());
        let document = self
            .get(
                Who::Anyone,
                &path,
                &[("include", "profileArt,albums.artists,albums.coverArt")],
            )
            .await?;
        let mut index = Index::default();
        index.take_in(&document);
        let albums = doc::related(&document["data"], "albums");
        // The artist's tracks have an address of their own, which wants
        // to be told whether to fold recordings of one song into one.
        let tracks = self
            .rows(
                Who::Anyone,
                &format!("{path}/relationships/tracks"),
                &[
                    ("collapseBy", "FINGERPRINT"),
                    ("include", "tracks.artists,tracks.albums.coverArt"),
                ],
                None,
                1,
                &mut index,
            )
            .await?;
        let reader = Reader {
            provider: &self.id,
            index: &index,
            user: None,
        };
        let artist = reader
            .artist(id.raw())
            .ok_or_else(|| unreadable("artist"))?;
        let shelves = [
            ("Songs", reader.items(&tracks)),
            ("Albums", reader.items(&albums)),
        ]
        .into_iter()
        .filter(|(_, items)| !items.is_empty())
        .map(|(title, items)| Shelf {
            title: title.to_owned(),
            items,
        })
        .collect();
        let page = Page {
            title: artist.name.clone(),
            shelves,
        };
        Ok((artist, page))
    }

    pub(crate) async fn playlist_page(&self, id: &PlaylistId) -> Result<(Playlist, Vec<Track>)> {
        if !self.is_mine(id.provider(), id.raw()) {
            return Err(not_found("playlist"));
        }
        const ROWS: &str = "items.artists,items.albums.coverArt";
        let user = self.user_id().await;
        let path = format!("/playlists/{}", id.raw());
        let mut query = vec![("include", "coverArt,items.artists,items.albums.coverArt")];
        if user.is_some() {
            // Who owns it, as ids alone: whether it is the user's to edit.
            query.push(("includeLinkage", "owners"));
        }
        let document = self.get(Who::Anyone, &path, &query).await?;
        let mut index = Index::default();
        index.take_in(&document);
        let rows = self
            .all_of(
                &document["data"],
                "items",
                &format!("{path}/relationships/items"),
                ROWS,
                &mut index,
            )
            .await?;
        let reader = Reader {
            provider: &self.id,
            index: &index,
            user: user.as_deref(),
        };
        let playlist = reader
            .playlist(id.raw())
            .ok_or_else(|| unreadable("playlist"))?;
        Ok((playlist, reader.tracks(&rows)))
    }

    pub(crate) async fn collection(&self, section: LibrarySection) -> Result<Vec<Item>> {
        let (path, include) = match section {
            LibrarySection::Playlists => return self.playlists().await,
            // Tidal keeps one list of tracks: the ones the user liked.
            LibrarySection::Tracks | LibrarySection::Liked => (
                "/userCollectionTracks/me/relationships/items",
                "items.artists,items.albums.coverArt",
            ),
            LibrarySection::Albums => (
                "/userCollectionAlbums/me/relationships/items",
                "items.artists,items.coverArt",
            ),
            LibrarySection::Artists => (
                "/userCollectionArtists/me/relationships/items",
                "items.profileArt",
            ),
            LibrarySection::History => return Err(ProviderError::Unsupported(Capability::History)),
            LibrarySection::Podcasts => {
                return Err(ProviderError::Unsupported(Capability::Podcasts));
            }
            LibrarySection::Uploads => return Err(ProviderError::Unsupported(Capability::Uploads)),
        };
        let mut index = Index::default();
        let rows = self
            .rows(
                Who::Account,
                path,
                &[("include", include), ("sort", "-addedAt")],
                None,
                MOST_PAGES,
                &mut index,
            )
            .await?;
        let mut items = Reader {
            provider: &self.id,
            index: &index,
            user: None,
        }
        .items(&rows);
        for item in &mut items {
            if let Item::Track(track) = item {
                track.like = LikeStatus::Liked;
            }
        }
        Ok(items)
    }

    /// The playlists the user made, then the ones they saved.
    async fn playlists(&self) -> Result<Vec<Item>> {
        let mut index = Index::default();
        let own = self
            .rows(
                Who::Account,
                "/playlists",
                &[("filter[owners.id]", "me"), ("include", "coverArt")],
                None,
                MOST_PAGES,
                &mut index,
            )
            .await?;
        let saved = self
            .rows(
                Who::Account,
                "/userCollectionPlaylists/me/relationships/items",
                &[("include", "items.coverArt"), ("sort", "-addedAt")],
                None,
                MOST_PAGES,
                &mut index,
            )
            .await?;
        let reader = Reader {
            provider: &self.id,
            index: &index,
            user: None,
        };
        let mut playlists: Vec<Playlist> = Vec::new();
        for (row, is_own) in own
            .iter()
            .map(|row| (row, true))
            .chain(saved.iter().map(|row| (row, false)))
        {
            // A folder, which the collection may also list, is no row.
            if row.kind != "playlists" || playlists.iter().any(|listed| listed.id.raw() == row.id) {
                continue;
            }
            if let Some(mut playlist) = reader.playlist(&row.id) {
                playlist.editable = is_own;
                playlists.push(playlist);
            }
        }
        Ok(playlists.into_iter().map(Item::Playlist).collect())
    }

    /// A like puts the track into the user's collection and anything
    /// else takes it out. Tidal keeps no dislikes for an application of
    /// this kind, so a dislike is the like taken back and nothing more.
    pub(crate) async fn set_liked(&self, track: &TrackId, status: LikeStatus) -> Result<()> {
        if !self.is_mine(track.provider(), track.raw()) {
            return Err(not_found("track"));
        }
        const PATH: &str = "/userCollectionTracks/me/relationships/items";
        let body = listed("tracks", &[track.raw()]);
        if status == LikeStatus::Liked {
            self.send(Who::Account, Method::POST, PATH, &[], Some(&body))
                .await?;
            return Ok(());
        }
        match self
            .ask(Who::Account, Method::DELETE, PATH, &[], Some(&body))
            .await?
        {
            // Not there to take out: as asked.
            Ok(_) | Err(Said { status: 404, .. }) => Ok(()),
            Err(said) => Err(said.into_error()),
        }
    }

    pub(crate) async fn add_to_playlist(
        &self,
        playlist: &PlaylistId,
        tracks: &[TrackId],
    ) -> Result<()> {
        if !self.is_mine(playlist.provider(), playlist.raw()) {
            return Err(not_found("playlist"));
        }
        if tracks
            .iter()
            .any(|track| !self.is_mine(track.provider(), track.raw()))
        {
            return Err(not_found("track"));
        }
        // Asked even for no tracks, so that nobody signed in is said.
        self.token(Who::Account).await?;
        let path = format!("/playlists/{}/relationships/items", playlist.raw());
        let ids: Vec<&str> = tracks.iter().map(TrackId::raw).collect();
        for some in ids.chunks(MOST_ADDED) {
            self.send(
                Who::Account,
                Method::POST,
                &path,
                &[],
                Some(&listed("tracks", some)),
            )
            .await?;
        }
        Ok(())
    }

    /// Takes every place the tracks have on the playlist out of it. A
    /// place is named by an id of its own, which only the playlist's
    /// list gives, so that is read first.
    pub(crate) async fn remove_from_playlist(
        &self,
        playlist: &PlaylistId,
        tracks: &[TrackId],
    ) -> Result<()> {
        if !self.is_mine(playlist.provider(), playlist.raw()) {
            return Err(not_found("playlist"));
        }
        let path = format!("/playlists/{}/relationships/items", playlist.raw());
        let rows = self
            .rows(
                Who::Account,
                &path,
                &[],
                None,
                MOST_PAGES,
                &mut Index::default(),
            )
            .await?;
        let places: Vec<Value> = rows
            .iter()
            .filter(|row| {
                row.kind == "tracks"
                    && tracks
                        .iter()
                        .any(|track| track.provider() == &self.id && track.raw() == row.id)
            })
            .filter_map(|row| {
                let place = row.meta["itemId"].as_str()?;
                Some(json!({ "id": row.id, "type": "tracks", "meta": { "itemId": place } }))
            })
            .collect();
        for some in places.chunks(MOST_ADDED) {
            self.send(
                Who::Account,
                Method::DELETE,
                &path,
                &[],
                Some(&json!({ "data": some })),
            )
            .await?;
        }
        Ok(())
    }

    pub(crate) async fn make_playlist(&self, new: &NewPlaylist) -> Result<Playlist> {
        let title = new.title.trim();
        if title.is_empty() {
            return Err(ProviderError::Other("a playlist needs a title".to_owned()));
        }
        let mut attributes = json!({ "name": title });
        let description = new.description.trim();
        if !description.is_empty() {
            attributes["description"] = description.into();
        }
        // The description lets a new playlist be made public or
        // unlisted and has no word for private, so for that nothing is
        // said and Tidal's own default stands.
        match new.privacy {
            PlaylistPrivacy::Public => attributes["accessType"] = "PUBLIC".into(),
            PlaylistPrivacy::Unlisted => attributes["accessType"] = "UNLISTED".into(),
            PlaylistPrivacy::Private => {}
        }
        let body = json!({ "data": { "type": "playlists", "attributes": attributes } });
        let document = self
            .send(Who::Account, Method::POST, "/playlists", &[], Some(&body))
            .await?;
        let id = document["data"]["id"]
            .as_str()
            .filter(|id| doc::is_id(id))
            .and_then(|id| PlaylistId::new(self.id.clone(), id).ok())
            .ok_or_else(|| unreadable("new playlist"))?;
        if !new.tracks.is_empty() {
            self.add_to_playlist(&id, &new.tracks).await?;
        }
        Ok(Playlist {
            id,
            title: title.to_owned(),
            owner: None,
            track_count: u32::try_from(new.tracks.len()).ok(),
            artwork: Default::default(),
            editable: true,
        })
    }

    pub(crate) async fn change_playlist(
        &self,
        playlist: &PlaylistId,
        title: Option<&str>,
        description: Option<&str>,
    ) -> Result<()> {
        if !self.is_mine(playlist.provider(), playlist.raw()) {
            return Err(not_found("playlist"));
        }
        let mut attributes = serde_json::Map::new();
        if let Some(title) = title.map(str::trim) {
            if title.is_empty() {
                return Err(ProviderError::Other("a playlist needs a title".to_owned()));
            }
            attributes.insert("name".to_owned(), title.into());
        }
        if let Some(description) = description {
            attributes.insert("description".to_owned(), description.trim().into());
        }
        self.token(Who::Account).await?;
        if attributes.is_empty() {
            return Ok(());
        }
        let body = json!({ "data": {
            "id": playlist.raw(), "type": "playlists", "attributes": attributes,
        } });
        self.send(
            Who::Account,
            Method::PATCH,
            &format!("/playlists/{}", playlist.raw()),
            &[],
            Some(&body),
        )
        .await?;
        Ok(())
    }

    pub(crate) async fn delete_playlist(&self, playlist: &PlaylistId) -> Result<()> {
        if !self.is_mine(playlist.provider(), playlist.raw()) {
            return Err(not_found("playlist"));
        }
        self.send(
            Who::Account,
            Method::DELETE,
            &format!("/playlists/{}", playlist.raw()),
            &[],
            None,
        )
        .await?;
        Ok(())
    }

    /// The tracks Tidal calls similar to `seed`: its first page of them.
    pub(crate) async fn similar(&self, seed: &TrackId) -> Result<Vec<Track>> {
        if !self.is_mine(seed.provider(), seed.raw()) {
            return Err(not_found("track"));
        }
        let mut index = Index::default();
        let rows = self
            .rows(
                Who::Anyone,
                &format!("/tracks/{}/relationships/similarTracks", seed.raw()),
                &[(
                    "include",
                    "similarTracks.artists,similarTracks.albums.coverArt",
                )],
                None,
                1,
                &mut index,
            )
            .await?;
        let mut tracks = Reader {
            provider: &self.id,
            index: &index,
            user: None,
        }
        .tracks(&rows);
        tracks.retain(|track| &track.id != seed);
        Ok(tracks)
    }

    /// A stream for a track, if this application may ask and Tidal gives
    /// the whole track without copy protection. See the crate's own
    /// words on playing.
    pub(crate) async fn stream(
        &self,
        track: &TrackId,
        options: &ResolveOptions,
    ) -> Result<StreamDescriptor> {
        if !self.is_mine(track.provider(), track.raw()) {
            return Err(not_found("track"));
        }
        if !self.playback {
            return Err(ProviderError::Unplayable(PLAYBACK_OFF.to_owned()));
        }
        // What may come, the best first; Tidal gives what the account
        // may hear of it.
        let formats: &[&str] = match options.quality {
            AudioQuality::Low => &["HEAACV1"],
            AudioQuality::Normal => &["AACLC", "HEAACV1"],
            AudioQuality::High => &["FLAC", "AACLC", "HEAACV1"],
        };
        // Every one of these is required. A playlist the engine's HLS
        // reader opens by itself, at an address, not inline; and one
        // stream, not a ladder to switch between.
        let mut query = vec![
            ("adaptive", "false"),
            ("manifestType", "HLS"),
            ("uriScheme", "HTTPS"),
            ("usage", "PLAYBACK"),
        ];
        query.extend(formats.iter().map(|format| ("formats", *format)));
        let path = format!("/trackManifests/{}", track.raw());
        let document = match self
            .ask(Who::Anyone, Method::GET, &path, &query, None)
            .await?
        {
            Ok(document) => document,
            Err(said) => return Err(refused_stream(said)),
        };
        let manifest = &document["data"]["attributes"];
        if !manifest["drmData"].is_null() {
            return Err(ProviderError::Unplayable(
                "Tidal gives this track copy-protected, and azmusic plays only what is not"
                    .to_owned(),
            ));
        }
        if manifest["trackPresentation"].as_str() != Some("FULL") {
            let why = match manifest["previewReason"].as_str() {
                Some("FULL_REQUIRES_SUBSCRIPTION") => "the whole track needs a Tidal subscription",
                Some("FULL_REQUIRES_PURCHASE") => "the whole track has to be bought",
                Some("FULL_REQUIRES_HIGHER_ACCESS_TIER") => {
                    "Tidal does not let this application play whole tracks"
                }
                _ => "Tidal did not say why",
            };
            return Err(ProviderError::Unplayable(format!(
                "Tidal offers only a preview of this track here: {why}"
            )));
        }
        // An address the engine fetches by itself, so never one on this
        // computer or of another kind. Plain http is only for a stand-in.
        let plain = self.endpoints.api.starts_with("http://");
        let url = manifest["uri"]
            .as_str()
            .filter(|uri| uri.starts_with("https://") || (plain && uri.starts_with("http://")))
            .ok_or_else(|| unreadable("stream's address"))?;
        let mut stream = StreamDescriptor::from_url(url);
        stream.codec = manifest["formats"][0].as_str().map(|format| {
            match format {
                "AACLC" => "mp4a.40.2",
                "HEAACV1" => "mp4a.40.5",
                "FLAC" | "FLAC_HIRES" => "flac",
                "EAC3_JOC" => "ec-3",
                other => other,
            }
            .to_owned()
        });
        Ok(stream)
    }
}

/// Tidal's refusal to give a stream, in words for the listener.
fn refused_stream(said: Said) -> ProviderError {
    match (said.status, said.code.as_deref()) {
        (404, _) => not_found("track"),
        (403, Some("GEO_RESTRICTED")) => {
            ProviderError::Unplayable("Tidal does not offer this track where you are".to_owned())
        }
        (403, Some("CONCURRENT_PLAYBACK")) => ProviderError::Unplayable(
            "the Tidal account is playing on another app or device".to_owned(),
        ),
        (403, Some("PURCHASE_REQUIRED")) => ProviderError::Unplayable(
            "Tidal plays this track only to those who bought it".to_owned(),
        ),
        (403, _) => ProviderError::Unplayable(format!(
            "Tidal does not let this application play it{}",
            said.words()
        )),
        _ => said.into_error(),
    }
}
