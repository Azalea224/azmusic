// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What an add-on answers, before azmusic believes it.
//!
//! An answer is read into what its method answers, and then walked here,
//! value by value:
//!
//! - **Every id is the add-on's own.** Everything about a track goes by
//!   the track's own provider, so a row with another source's id in an
//!   add-on's page would be rated, added to, renamed or deleted at that
//!   other source. A row that carries such an id is dropped and the list
//!   keeps its other rows; a single thing that was asked for and comes
//!   back as another source's is refused.
//! - **A picture is at an `https` address**, or it is no picture: the
//!   window would as readily load one from a file.
//! - **A stream is at an `https` address**, or at plain `http` on this
//!   computer, in every part of it: the engine would as readily open a
//!   file or run another of its protocols.
//!
//! The walk goes by the types and never by searching text. Every struct
//! is taken apart field by field and every enum matched arm by arm, with
//! no `..` and no `_`, so that a field or a kind that is added to the
//! model does not compile here until someone has said what it is.

use azmusic_model::{
    Album, AlbumRef, Artist, ArtistRef, Artwork, Category, Comment, Comments, Episode, Item,
    Lyrics, Page, Playlist, Podcast, ProviderId, SearchResults, SearchSuggestion, Shelf, Thumbnail,
    Track,
};
use azmusic_provider::{
    Account, AuthState, LinkSignIn, Requirement, SavedFile, StreamDescriptor, StreamPiece,
    StreamPieces,
};
use serde::Deserialize;

use crate::links::{is_picture, is_stream_address, is_web_page};

/// Why an answer that could be read is not passed on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refused {
    /// The thing that was asked for came back as another source's.
    NotItsOwn,
    /// A stream at an address the engine is not sent to, or with a
    /// header that is none.
    Stream,
    /// A page to open that is no page on the web.
    Page,
}

/// The walk over one answer.
pub(crate) struct Check<'a> {
    /// The add-on's own id: the only one an id in its answers may have.
    provider: &'a ProviderId,
    /// How many rows were dropped for carrying another source's id.
    pub(crate) dropped: usize,
}

impl<'a> Check<'a> {
    pub(crate) fn new(provider: &'a ProviderId) -> Self {
        Self {
            provider,
            dropped: 0,
        }
    }

    fn is_ours(&self, provider: &ProviderId) -> bool {
        provider == self.provider
    }

    /// Whether every artist that is named with a page to open is one of
    /// this source's.
    fn artist_refs(&self, artists: &[ArtistRef]) -> bool {
        artists.iter().all(|artist| {
            let ArtistRef { id, name: _ } = artist;
            id.as_ref().is_none_or(|id| self.is_ours(id.provider()))
        })
    }

    fn album_ref(&self, album: Option<&AlbumRef>) -> bool {
        album.is_none_or(|album| {
            let AlbumRef { id, title: _ } = album;
            id.as_ref().is_none_or(|id| self.is_ours(id.provider()))
        })
    }

    /// Whether the track is this source's, with everything it points at.
    /// Its pictures are held to the rule either way.
    fn track(&self, track: &mut Track) -> bool {
        let Track {
            id,
            title: _,
            artists,
            album,
            duration: _,
            artwork,
            explicit: _,
            like: _,
        } = track;
        pictures(artwork);
        self.is_ours(id.provider()) && self.artist_refs(artists) && self.album_ref(album.as_ref())
    }

    fn album(&self, album: &mut Album) -> bool {
        let Album {
            id,
            title: _,
            artists,
            year: _,
            artwork,
        } = album;
        pictures(artwork);
        self.is_ours(id.provider()) && self.artist_refs(artists)
    }

    fn artist(&self, artist: &mut Artist) -> bool {
        let Artist {
            id,
            name: _,
            artwork,
        } = artist;
        pictures(artwork);
        self.is_ours(id.provider())
    }

    fn playlist(&self, playlist: &mut Playlist) -> bool {
        let Playlist {
            id,
            title: _,
            owner: _,
            track_count: _,
            artwork,
            editable: _,
        } = playlist;
        pictures(artwork);
        self.is_ours(id.provider())
    }

    fn category(&self, category: &Category) -> bool {
        let Category {
            id,
            title: _,
            color: _,
        } = category;
        self.is_ours(id.provider())
    }

    fn podcast(&self, podcast: &mut Podcast) -> bool {
        let Podcast {
            id,
            title: _,
            author: _,
            description: _,
            artwork,
        } = podcast;
        pictures(artwork);
        self.is_ours(id.provider())
    }

    fn episode(&self, episode: &mut Episode) -> bool {
        let Episode {
            track,
            published: _,
            description: _,
        } = episode;
        self.track(track)
    }

    /// Whether a row is this source's, whatever kind of row it is.
    fn item(&self, item: &mut Item) -> bool {
        match item {
            Item::Track(track) => self.track(track),
            Item::Album(album) => self.album(album),
            Item::Artist(artist) => self.artist(artist),
            Item::Playlist(playlist) => self.playlist(playlist),
            Item::Category(category) => self.category(category),
            Item::Podcast(podcast) => self.podcast(podcast),
            Item::Episode(episode) => self.episode(episode),
        }
    }

    /// Keeps the rows `is_ours` says are this source's, and counts the
    /// others.
    fn keep<T>(&mut self, rows: &mut Vec<T>, is_ours: impl Fn(&Self, &mut T) -> bool) {
        let before = rows.len();
        rows.retain_mut(|row| is_ours(self, row));
        self.dropped += before - rows.len();
    }

    fn tracks(&mut self, tracks: &mut Vec<Track>) {
        self.keep(tracks, Self::track);
    }

    fn items(&mut self, items: &mut Vec<Item>) {
        self.keep(items, Self::item);
    }

    fn page(&mut self, page: &mut Page) {
        let Page { title: _, shelves } = page;
        self.shelves(shelves);
    }

    fn shelves(&mut self, shelves: &mut [Shelf]) {
        for shelf in shelves {
            let Shelf { title: _, items } = shelf;
            self.items(items);
        }
    }
}

/// Takes out every picture that is not at an `https` address.
fn pictures(artwork: &mut Artwork) {
    let Artwork(sizes) = artwork;
    sizes.retain(|size| {
        let Thumbnail {
            url,
            width: _,
            height: _,
        } = size;
        is_picture(url)
    });
}

/// One picture's address, or none where it is not `https`.
fn picture(address: &mut Option<String>) {
    if address
        .as_deref()
        .is_some_and(|address| !is_picture(address))
    {
        *address = None;
    }
}

/// Whether a header of a stream can be sent as it is: a name of the
/// characters a header's name has, and nothing in the value that would
/// end the line and begin another header.
fn is_header(name: &str, value: &str) -> bool {
    let named = !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && byte != b':');
    named && !value.chars().any(char::is_control)
}

/// Something a method answers. Every type a [`Call`](crate::wire::Call)
/// is answered with has an implementation, or the call does not compile:
/// a new method's answer cannot go unchecked.
pub(crate) trait Answered: Sized {
    /// The answer as azmusic may believe it, or why it is not passed on.
    fn checked(self, check: &mut Check<'_>) -> Result<Self, Refused>;
}

/// An answer with nothing in it to check.
macro_rules! as_it_is {
    ($($(#[$why:meta])* $answer:ty),* $(,)?) => {$(
        $(#[$why])*
        impl Answered for $answer {
            fn checked(self, _: &mut Check<'_>) -> Result<Self, Refused> {
                Ok(self)
            }
        }
    )*};
}

as_it_is!(
    /// Rating, editing a playlist, signing out, reporting a play.
    (),
    /// Texts to search for: no id and no address.
    Vec<SearchSuggestion>,
    /// Lines of text and where they are from, in words.
    Option<Lyrics>,
);

impl Answered for Track {
    fn checked(mut self, check: &mut Check<'_>) -> Result<Self, Refused> {
        if check.track(&mut self) {
            Ok(self)
        } else {
            Err(Refused::NotItsOwn)
        }
    }
}

impl Answered for Playlist {
    fn checked(mut self, check: &mut Check<'_>) -> Result<Self, Refused> {
        if check.playlist(&mut self) {
            Ok(self)
        } else {
            Err(Refused::NotItsOwn)
        }
    }
}

impl Answered for (Album, Vec<Track>) {
    fn checked(mut self, check: &mut Check<'_>) -> Result<Self, Refused> {
        if !check.album(&mut self.0) {
            return Err(Refused::NotItsOwn);
        }
        check.tracks(&mut self.1);
        Ok(self)
    }
}

impl Answered for (Artist, Page) {
    fn checked(mut self, check: &mut Check<'_>) -> Result<Self, Refused> {
        if !check.artist(&mut self.0) {
            return Err(Refused::NotItsOwn);
        }
        check.page(&mut self.1);
        Ok(self)
    }
}

impl Answered for (Playlist, Vec<Track>) {
    fn checked(mut self, check: &mut Check<'_>) -> Result<Self, Refused> {
        if !check.playlist(&mut self.0) {
            return Err(Refused::NotItsOwn);
        }
        check.tracks(&mut self.1);
        Ok(self)
    }
}

impl Answered for (Podcast, Vec<Episode>) {
    fn checked(mut self, check: &mut Check<'_>) -> Result<Self, Refused> {
        if !check.podcast(&mut self.0) {
            return Err(Refused::NotItsOwn);
        }
        check.keep(&mut self.1, Check::episode);
        Ok(self)
    }
}

impl Answered for Page {
    fn checked(mut self, check: &mut Check<'_>) -> Result<Self, Refused> {
        check.page(&mut self);
        Ok(self)
    }
}

impl Answered for SearchResults {
    fn checked(mut self, check: &mut Check<'_>) -> Result<Self, Refused> {
        let SearchResults { top, shelves } = &mut self;
        if top.as_mut().is_some_and(|top| !check.item(top)) {
            *top = None;
            check.dropped += 1;
        }
        check.shelves(shelves);
        Ok(self)
    }
}

impl Answered for Vec<Item> {
    fn checked(mut self, check: &mut Check<'_>) -> Result<Self, Refused> {
        check.items(&mut self);
        Ok(self)
    }
}

impl Answered for Vec<Track> {
    fn checked(mut self, check: &mut Check<'_>) -> Result<Self, Refused> {
        check.tracks(&mut self);
        Ok(self)
    }
}

impl Answered for Comments {
    /// A comment has an id of its own kind, which is no source's; its
    /// writer's picture is held to the rule.
    fn checked(mut self, _: &mut Check<'_>) -> Result<Self, Refused> {
        let Comments {
            total: _,
            comments,
            more: _,
        } = &mut self;
        for comment in comments {
            let Comment {
                id: _,
                author: _,
                author_avatar,
                by_artist: _,
                text: _,
                published: _,
                likes: _,
                replies: _,
            } = comment;
            picture(author_avatar);
        }
        Ok(self)
    }
}

impl Answered for Account {
    fn checked(mut self, _: &mut Check<'_>) -> Result<Self, Refused> {
        let Account {
            name: _,
            avatar_url,
            premium: _,
        } = &mut self;
        picture(avatar_url);
        Ok(self)
    }
}

impl Answered for AuthState {
    fn checked(self, check: &mut Check<'_>) -> Result<Self, Refused> {
        Ok(match self {
            Self::SignedOut => Self::SignedOut,
            Self::SignedIn(account) => Self::SignedIn(account.checked(check)?),
            Self::Expired => Self::Expired,
        })
    }
}

impl Answered for StreamDescriptor {
    /// Every address of it is one the engine may be sent to, and every
    /// header one that can be sent. The engine itself checks only a
    /// stream in pieces, since a source built into azmusic may rightly
    /// play a file; an add-on may not.
    fn checked(self, _: &mut Check<'_>) -> Result<Self, Refused> {
        let Self {
            url,
            headers,
            codec: _,
            bitrate_kbps: _,
            duration: _,
            expires_at: _,
            pieces,
        } = &self;
        let pieces_are_allowed = pieces.as_ref().is_none_or(|pieces| {
            let StreamPieces { init, parts } = pieces;
            is_stream_address(init)
                && parts.iter().all(|part| {
                    let StreamPiece { url, duration: _ } = part;
                    is_stream_address(url)
                })
        });
        let headers_are_some = headers.iter().all(|(name, value)| is_header(name, value));
        if is_stream_address(url) && pieces_are_allowed && headers_are_some {
            Ok(self)
        } else {
            Err(Refused::Stream)
        }
    }
}

impl Answered for SavedFile {
    /// Passed on as it is. Whether the files are where the target said,
    /// regular files and not empty is the core's to judge
    /// (`SaveTarget::holds`), as with every provider: it believes
    /// nothing a save answers, and this end knows no more than it does.
    fn checked(self, _: &mut Check<'_>) -> Result<Self, Refused> {
        let Self {
            audio: _,
            cover: _,
            note: _,
        } = &self;
        Ok(self)
    }
}

impl Answered for LinkSignIn {
    /// The window opens it: a page on the web and nothing else.
    fn checked(self, _: &mut Check<'_>) -> Result<Self, Refused> {
        let Self {
            url,
            code: _,
            expires_in: _,
        } = &self;
        if is_web_page(url) {
            Ok(self)
        } else {
            Err(Refused::Page)
        }
    }
}

/// The address of a page to sign in on, which is all `sign_in_page`
/// answers.
#[derive(Debug, Deserialize)]
#[serde(transparent)]
pub(crate) struct WebPage(pub(crate) String);

impl Answered for WebPage {
    fn checked(self, _: &mut Check<'_>) -> Result<Self, Refused> {
        if is_web_page(&self.0) {
            Ok(self)
        } else {
            Err(Refused::Page)
        }
    }
}

impl Answered for Vec<Requirement> {
    fn checked(self, _: &mut Check<'_>) -> Result<Self, Refused> {
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use azmusic_model::{CategoryId, LikeStatus};

    use super::*;

    fn fake() -> ProviderId {
        ProviderId::new("fake").unwrap()
    }

    fn artwork(addresses: &[&str]) -> Artwork {
        Artwork(
            addresses
                .iter()
                .map(|url| Thumbnail {
                    url: (*url).to_owned(),
                    width: Some(60),
                    height: Some(60),
                })
                .collect(),
        )
    }

    fn track(id: &str) -> Track {
        Track {
            id: id.parse().unwrap(),
            title: "A song".into(),
            artists: vec![ArtistRef {
                id: None,
                name: "Somebody".into(),
            }],
            album: None,
            duration: Some(Duration::from_secs(180)),
            artwork: artwork(&["https://img.example/a.jpg"]),
            explicit: false,
            like: LikeStatus::Indifferent,
        }
    }

    fn album(id: &str) -> Album {
        Album {
            id: id.parse().unwrap(),
            title: "An album".into(),
            artists: Vec::new(),
            year: None,
            artwork: Artwork::default(),
        }
    }

    fn artist(id: &str) -> Artist {
        Artist {
            id: id.parse().unwrap(),
            name: "Somebody".into(),
            artwork: Artwork::default(),
        }
    }

    fn playlist(id: &str) -> Playlist {
        Playlist {
            id: id.parse().unwrap(),
            title: "A list".into(),
            owner: None,
            track_count: None,
            artwork: Artwork::default(),
            editable: true,
        }
    }

    fn podcast(id: &str) -> Podcast {
        Podcast {
            id: id.parse().unwrap(),
            title: "A show".into(),
            author: None,
            description: None,
            artwork: Artwork::default(),
        }
    }

    fn episode(id: &str) -> Episode {
        Episode {
            track: track(id),
            published: None,
            description: None,
        }
    }

    fn category(id: &str) -> Category {
        Category {
            id: id.parse::<CategoryId>().unwrap(),
            title: "Calm".into(),
            color: None,
        }
    }

    /// One row of every kind, of the source `provider`.
    fn one_of_each(provider: &str) -> Vec<Item> {
        let id = |raw: &str| format!("{provider}:{raw}");
        vec![
            Item::Track(track(&id("t"))),
            Item::Album(album(&id("a"))),
            Item::Artist(artist(&id("r"))),
            Item::Playlist(playlist(&id("p"))),
            Item::Category(category(&id("c"))),
            Item::Podcast(podcast(&id("s"))),
            Item::Episode(episode(&id("e"))),
        ]
    }

    fn checked<T: Answered>(answer: T) -> (Result<T, Refused>, usize) {
        let provider = fake();
        let mut check = Check::new(&provider);
        let answer = answer.checked(&mut check);
        (answer, check.dropped)
    }

    #[test]
    fn a_row_of_another_source_is_dropped_whatever_kind_it_is() {
        let mut rows = one_of_each("fake");
        rows.extend(one_of_each("ytmusic"));
        rows.extend(one_of_each("offline"));
        rows.extend(one_of_each("fake"));
        let (kept, dropped) = checked(rows);
        let mut ours = one_of_each("fake");
        ours.extend(one_of_each("fake"));
        assert_eq!(kept, Ok(ours));
        assert_eq!(dropped, 14);
    }

    #[test]
    fn a_row_that_points_at_another_sources_artist_or_album_is_dropped() {
        let mut by_another = track("fake:1");
        by_another.artists.push(ArtistRef {
            id: Some("ytmusic:UC1".parse().unwrap()),
            name: "Somebody else".into(),
        });
        let mut on_another = track("fake:2");
        on_another.album = Some(AlbumRef {
            id: Some("local:1".parse().unwrap()),
            title: "Elsewhere".into(),
        });
        let mut ours = track("fake:3");
        ours.artists[0].id = Some("fake:r".parse().unwrap());
        ours.album = Some(AlbumRef {
            id: Some("fake:a".parse().unwrap()),
            title: "Here".into(),
        });
        let mut named_only = track("fake:4");
        named_only.album = Some(AlbumRef {
            id: None,
            title: "Nowhere".into(),
        });
        let mut album_by_another = album("fake:a");
        album_by_another.artists.push(ArtistRef {
            id: Some("jellyfin:1".parse().unwrap()),
            name: "Somebody else".into(),
        });

        let rows = vec![
            Item::Track(by_another),
            Item::Track(on_another),
            Item::Track(ours.clone()),
            Item::Track(named_only.clone()),
            Item::Album(album_by_another),
        ];
        let (kept, dropped) = checked(rows);
        assert_eq!(kept, Ok(vec![Item::Track(ours), Item::Track(named_only)]));
        assert_eq!(dropped, 3);
    }

    #[test]
    fn a_page_and_what_a_search_found_keep_their_other_rows() {
        let shelf = |rows: Vec<Item>| Shelf {
            title: "Picks".into(),
            items: rows,
        };
        let mixed = || {
            let mut rows = one_of_each("subsonic");
            rows.insert(3, Item::Track(track("fake:kept")));
            rows
        };
        let page = Page {
            title: "Home".into(),
            shelves: vec![shelf(mixed()), shelf(one_of_each("fake"))],
        };
        let (page, dropped) = checked(page);
        let page = page.unwrap();
        assert_eq!(page.shelves[0].items, [Item::Track(track("fake:kept"))]);
        assert_eq!(page.shelves[1].items, one_of_each("fake"));
        assert_eq!(dropped, 7);

        let found = SearchResults {
            top: Some(Item::Artist(artist("ytmusic:UC1"))),
            shelves: vec![shelf(mixed())],
        };
        let (found, dropped) = checked(found);
        let found = found.unwrap();
        assert_eq!(found.top, None);
        assert_eq!(found.shelves[0].items, [Item::Track(track("fake:kept"))]);
        assert_eq!(dropped, 8);

        let found = SearchResults {
            top: Some(Item::Artist(artist("fake:r"))),
            shelves: Vec::new(),
        };
        assert_eq!(checked(found.clone()), (Ok(found), 0));
    }

    #[test]
    fn the_thing_asked_for_must_be_the_add_ons_own_and_its_rows_are_sorted() {
        assert_eq!(checked(track("fake:1")), (Ok(track("fake:1")), 0));
        assert_eq!(checked(track("ytmusic:1")).0, Err(Refused::NotItsOwn));
        assert_eq!(checked(playlist("fake:p")).0, Ok(playlist("fake:p")));
        assert_eq!(checked(playlist("offline:p")).0, Err(Refused::NotItsOwn));

        let tracks = || vec![track("fake:1"), track("ytmusic:2"), track("fake:3")];
        let ours = || vec![track("fake:1"), track("fake:3")];
        assert_eq!(checked(tracks()), (Ok(ours()), 1));

        assert_eq!(
            checked((album("fake:a"), tracks())),
            (Ok((album("fake:a"), ours())), 1)
        );
        assert_eq!(
            checked((album("local:a"), tracks())).0,
            Err(Refused::NotItsOwn)
        );
        assert_eq!(
            checked((playlist("fake:p"), tracks())),
            (Ok((playlist("fake:p"), ours())), 1)
        );
        assert_eq!(
            checked((playlist("ytmusic:LM"), tracks())).0,
            Err(Refused::NotItsOwn)
        );

        let page = || Page {
            title: "Somebody".into(),
            shelves: vec![Shelf {
                title: "Songs".into(),
                items: tracks().into_iter().map(Item::Track).collect(),
            }],
        };
        let (answer, dropped) = checked((artist("fake:r"), page()));
        let (_, kept) = answer.unwrap();
        assert_eq!(kept.shelves[0].items.len(), 2);
        assert_eq!(dropped, 1);
        assert_eq!(
            checked((artist("subsonic:r"), page())).0,
            Err(Refused::NotItsOwn)
        );

        let episodes = || vec![episode("fake:1"), episode("jellyfin:2")];
        assert_eq!(
            checked((podcast("fake:s"), episodes())),
            (Ok((podcast("fake:s"), vec![episode("fake:1")])), 1)
        );
        assert_eq!(
            checked((podcast("ytmusic:MPSP1"), episodes())).0,
            Err(Refused::NotItsOwn)
        );
    }

    #[test]
    fn a_picture_that_is_not_at_an_https_address_is_no_picture() {
        let refused = [
            "http://img.example/a.jpg",
            "file:///home/somebody/.ssh/id_ed25519",
            "/etc/passwd",
            "image://provider/x",
            "qrc:/a.png",
            "data:image/png;base64,AAAA",
            "https://",
            "https://img.example/a b.jpg",
            "",
        ];
        let mut all = vec!["https://img.example/small.jpg"];
        all.extend(refused);
        all.push("https://img.example/large.jpg");
        let kept = artwork(&[
            "https://img.example/small.jpg",
            "https://img.example/large.jpg",
        ]);

        // On every kind of thing that has pictures.
        let mut a_track = track("fake:t");
        a_track.artwork = artwork(&all);
        let mut an_album = album("fake:a");
        an_album.artwork = artwork(&all);
        let mut an_artist = artist("fake:r");
        an_artist.artwork = artwork(&all);
        let mut a_playlist = playlist("fake:p");
        a_playlist.artwork = artwork(&all);
        let mut a_podcast = podcast("fake:s");
        a_podcast.artwork = artwork(&all);
        let mut an_episode = episode("fake:e");
        an_episode.track.artwork = artwork(&all);
        let rows = vec![
            Item::Track(a_track.clone()),
            Item::Album(an_album.clone()),
            Item::Artist(an_artist.clone()),
            Item::Playlist(a_playlist.clone()),
            Item::Podcast(a_podcast.clone()),
            Item::Episode(an_episode),
        ];
        let (rows, dropped) = checked(rows);
        assert_eq!(dropped, 0, "a row is kept without its picture");
        for row in rows.unwrap() {
            let pictures = match &row {
                Item::Track(track) => &track.artwork,
                Item::Album(album) => &album.artwork,
                Item::Artist(artist) => &artist.artwork,
                Item::Playlist(playlist) => &playlist.artwork,
                Item::Podcast(podcast) => &podcast.artwork,
                Item::Episode(episode) => &episode.track.artwork,
                Item::Category(_) => unreachable!("it has no picture"),
            };
            assert_eq!(pictures, &kept, "{row:?}");
        }

        // And on the thing a page is about.
        assert_eq!(checked(a_track).0.unwrap().artwork, kept);
        let (the_album, _) = checked((an_album, Vec::new())).0.unwrap();
        assert_eq!(the_album.artwork, kept);
        let empty = Page {
            title: String::new(),
            shelves: Vec::new(),
        };
        let (the_artist, _) = checked((an_artist, empty)).0.unwrap();
        assert_eq!(the_artist.artwork, kept);
        let (the_playlist, _) = checked((a_playlist, Vec::new())).0.unwrap();
        assert_eq!(the_playlist.artwork, kept);
        let (the_podcast, _) = checked((a_podcast, Vec::new())).0.unwrap();
        assert_eq!(the_podcast.artwork, kept);
    }

    #[test]
    fn a_face_that_is_not_at_an_https_address_is_no_face() {
        let account = |avatar: Option<&str>| Account {
            name: "Somebody".into(),
            avatar_url: avatar.map(str::to_owned),
            premium: None,
        };
        let comment = |avatar: Option<&str>| Comment {
            id: "c1".into(),
            author: "Somebody".into(),
            author_avatar: avatar.map(str::to_owned),
            by_artist: false,
            text: "Words.".into(),
            published: "today".into(),
            likes: "1".into(),
            replies: "0".into(),
        };
        let good = "https://img.example/face.jpg";
        assert_eq!(checked(account(Some(good))).0, Ok(account(Some(good))));
        assert_eq!(checked(account(None)).0, Ok(account(None)));
        for bad in ["file:///etc/passwd", "http://img.example/face.jpg", ""] {
            assert_eq!(checked(account(Some(bad))).0, Ok(account(None)), "{bad}");
            assert_eq!(
                checked(AuthState::SignedIn(account(Some(bad)))).0,
                Ok(AuthState::SignedIn(account(None)))
            );
            let comments = Comments {
                total: None,
                comments: vec![comment(Some(good)), comment(Some(bad))],
                more: None,
            };
            let kept = checked(comments).0.unwrap().comments;
            assert_eq!(kept, [comment(Some(good)), comment(None)]);
        }
        assert_eq!(checked(AuthState::SignedOut).0, Ok(AuthState::SignedOut));
        assert_eq!(checked(AuthState::Expired).0, Ok(AuthState::Expired));
    }

    fn in_pieces(init: &str, parts: &[&str]) -> StreamDescriptor {
        let mut stream = StreamDescriptor::from_url(init);
        stream.pieces = Some(StreamPieces {
            init: init.to_owned(),
            parts: parts
                .iter()
                .map(|url| StreamPiece {
                    url: (*url).to_owned(),
                    duration: Duration::from_secs(4),
                })
                .collect(),
        });
        stream
    }

    #[test]
    fn a_stream_is_at_https_or_on_this_computer_in_every_part() {
        for url in [
            "https://cdn.example/a.flac?token=t",
            "http://127.0.0.1:8080/a.flac",
            "http://localhost/a.flac",
            "http://[::1]:9/a",
        ] {
            let stream = StreamDescriptor::from_url(url);
            assert_eq!(checked(stream.clone()).0, Ok(stream), "{url}");
            let stream = in_pieces(url, &[url, url]);
            assert_eq!(checked(stream.clone()).0, Ok(stream), "{url}");
        }
        let good = "https://cdn.example/a";
        for url in [
            "file:///etc/passwd",
            "/etc/passwd",
            "edl://!mp4_dash,init=%4%/etc;%4%/etc",
            "lavfi://anullsrc",
            "av://lavfi:anullsrc",
            "memory://x",
            "fd://0",
            "appending://x",
            "http://cdn.example/a.flac",
            "http://127.0.0.1.evil.example/a",
            "http://localhost@evil.example/a",
            "http://127.0.0.1:80a/a",
            "http://[::1]evil.example/a",
            "https://",
            "https:///etc/passwd",
            "HTTPS://cdn.example/a",
            " https://cdn.example/a",
            "https://cdn.example/a b",
            "https://cdn.example/a\nb",
            "https://cdn.example/a\\b",
            "https://cdn.example/a\u{0}",
            "",
        ] {
            let at_one = StreamDescriptor::from_url(url);
            assert_eq!(checked(at_one).0, Err(Refused::Stream), "{url:?}");
            // As the beginning, and as any one part.
            assert_eq!(
                checked(in_pieces(url, &[good])).0,
                Err(Refused::Stream),
                "{url:?}"
            );
            let mut as_a_part = in_pieces(good, &[good, url, good]);
            assert_eq!(
                checked(as_a_part.clone()).0,
                Err(Refused::Stream),
                "{url:?}"
            );
            // And where the stream is said to be from, beside pieces
            // that are all allowed.
            as_a_part = in_pieces(good, &[good]);
            as_a_part.url = url.to_owned();
            assert_eq!(checked(as_a_part).0, Err(Refused::Stream), "{url:?}");
        }
    }

    #[test]
    fn a_header_of_a_stream_is_one_line() {
        let with = |name: &str, value: &str| {
            let mut stream = StreamDescriptor::from_url("https://cdn.example/a");
            stream.headers.insert(name.into(), value.into());
            stream
        };
        for (name, value) in [
            ("Authorization", "Bearer a.b-c"),
            ("X-Token", "a, b; c=\"d\""),
            ("user-agent", ""),
        ] {
            let stream = with(name, value);
            assert_eq!(checked(stream.clone()).0, Ok(stream), "{name}");
        }
        for (name, value) in [
            ("X-Token", "a\r\nHost: evil.example"),
            ("X-Token", "a\nb"),
            ("X-Token", "a\u{0}"),
            ("X-Token", "a\u{1b}[31m"),
            ("X-Token\r\nHost", "a"),
            ("X-Token: a\r\nHost", "b"),
            ("X Token", "a"),
            ("X:Token", "a"),
            ("Tökén", "a"),
            ("", "a"),
        ] {
            assert_eq!(
                checked(with(name, value)).0,
                Err(Refused::Stream),
                "{name:?} {value:?}"
            );
        }
    }

    #[test]
    fn a_page_to_sign_in_on_is_a_page_on_the_web() {
        let link = |url: &str| LinkSignIn {
            url: url.into(),
            code: None,
            expires_in: Duration::from_secs(300),
        };
        let good = "https://login.example/device?code=ABCD";
        assert_eq!(checked(link(good)).0, Ok(link(good)));
        assert_eq!(checked(WebPage(good.into())).0.unwrap().0, good);
        for bad in ["file:///x", "javascript:alert(1)", "http://login.example/"] {
            assert_eq!(checked(link(bad)).0, Err(Refused::Page), "{bad}");
            assert_eq!(
                checked(WebPage(bad.into())).0.unwrap_err(),
                Refused::Page,
                "{bad}"
            );
        }
    }
}
