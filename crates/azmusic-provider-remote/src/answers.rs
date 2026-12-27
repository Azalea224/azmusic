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
//! - **An id's own text is plain and short** ([`is_id`]): the core
//!   writes ids to its log as they are. A row with an id that is none
//!   goes the way of another source's.
//! - **A picture is at an `https` address**, or it is no picture: the
//!   window would as readily load one from a file.
//! - **A stream is at an `https` address**, or at plain `http` on this
//!   computer, in every part of it: the engine would as readily open a
//!   file or run another of its protocols.
//!
//! - **Words that are shown as a message or written to the log are plain
//!   and of a length** ([`plain`]): an error's, a note's, a
//!   requirement's, a notice's, an account's name, a code to type. The
//!   log is read in terminals and pasted into bug reports. Titles and
//!   names inside the catalogue are not part of this: the window shows
//!   them as plain text and nothing logs them.
//!
//! The walk goes by the types and never by searching text. Every struct
//! is taken apart field by field and every enum matched arm by arm, with
//! no `..` and no `_`, so that a field or a kind that is added to the
//! model does not compile here until someone has said what it is.

use azmusic_model::{
    Album, AlbumId, AlbumRef, Artist, ArtistId, ArtistRef, Artwork, Category, CategoryId, Comment,
    Comments, Episode, Item, Lyrics, Page, Playlist, PlaylistId, Podcast, PodcastId, ProviderId,
    SearchResults, SearchSuggestion, Shelf, Thumbnail, Track, TrackId,
};
use azmusic_provider::{
    Account, AuthState, Imported, LinkSignIn, OwnServer, ProviderError, Requirement, SavedFile,
    SignInChoice, StreamDescriptor, StreamPiece, StreamPieces,
};
use serde::Deserialize;

use crate::links::{is_picture, is_stream_address, is_web_page};

/// Why an answer that could be read is not passed on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refused {
    /// The thing that was asked for came back as another source's.
    NotItsOwn,
    /// The thing that was asked for came back under an id that is none:
    /// too long, or with something in it that spoils a line.
    NoId,
    /// A stream at an address the engine is not sent to, or with a
    /// header that is none.
    Stream,
    /// A page to open that is no page on the web.
    Page,
}

/// The most requirements one source may list.
const MOST_REQUIREMENTS: usize = 16;

/// The most bytes an id's own text may be, which is what follows the
/// source's name and the colon. The ids of the services azmusic knows
/// are a few dozen.
const ID_LIMIT: usize = 256;

/// Whether a character says which way the text around it runs: the
/// marks, embeddings, overrides and isolates of Unicode's two-way text.
/// Nothing shows of them but their effect, which in a terminal is a
/// line turned round: what was written last reads first.
const fn turns_a_line(c: char) -> bool {
    matches!(
        c,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

/// Whether a character has no place in one line of a log or a message:
/// it steers a terminal, ends the line (U+2028 and U+2029 do as well,
/// and are no control characters) or turns it round.
fn spoils_a_line(c: char) -> bool {
    c.is_control() || c == '\u{2028}' || c == '\u{2029}' || turns_a_line(c)
}

/// Whether the text of an id is one azmusic takes from an add-on: no
/// longer than [`ID_LIMIT`], and with nothing in it that
/// [spoils a line](spoils_a_line). An id is never tidied, since it has
/// to go back to the add-on as it came: it is taken or it is not.
///
/// The core writes ids to its log as they are, and the log is what
/// people paste into bug reports: a line's end in an id would be a
/// line there that nobody wrote. A plain space is let through, and so
/// is every letter of every writing.
pub(crate) fn is_id(text: &str) -> bool {
    text.len() <= ID_LIMIT && !text.contains(spoils_a_line)
}

/// An id of any kind: whose it is, and its own text.
trait AnId {
    fn whose(&self) -> &ProviderId;
    fn text(&self) -> &str;
}

macro_rules! an_id {
    ($($id:ty),* $(,)?) => {$(
        impl AnId for $id {
            fn whose(&self) -> &ProviderId {
                self.provider()
            }

            fn text(&self) -> &str {
                self.raw()
            }
        }
    )*};
}

an_id!(
    TrackId, AlbumId, ArtistId, PlaylistId, CategoryId, PodcastId
);

/// A kind of words an add-on says that azmusic shows as a message or
/// writes to its log, and how much of them it takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Words {
    /// What an error says, a note about a save, or one field of a
    /// requirement: 500 characters on one line.
    Message,
    /// What the user is told before a save, or agrees to before a
    /// source is switched on: 4,000 characters, and its paragraphs.
    Notice,
    /// Whose account it is: 200 characters on one line.
    Name,
    /// What to type on a page to sign in: 64 characters on one line.
    Code,
    /// A line of the program's own log, of which no more is read than
    /// 2,000 bytes: one line.
    Log,
    /// What the source's categories are called, above them and under
    /// each: 40 characters on one line.
    Heading,
    /// The name or the whereabouts of something found to sign in to:
    /// 256 characters on one line.
    Choice,
}

impl Words {
    /// The most characters of it that cross.
    const fn limit(self) -> usize {
        match self {
            Self::Message => 500,
            Self::Notice => 4000,
            Self::Name => 200,
            Self::Code => 64,
            Self::Log => 2000,
            Self::Heading => 40,
            Self::Choice => SignInChoice::LONGEST,
        }
    }

    /// Whether a line may end in it.
    const fn keeps_lines(self) -> bool {
        matches!(self, Self::Notice)
    }
}

/// Makes words of an add-on's own fit to show and to log: every control
/// character becomes a space, a line's end among them unless the kind
/// keeps its lines, and so does every mark that says which way text
/// runs, so that nothing steers a terminal the log is read in, makes
/// one line of it look like two or turns one round; and no more is kept
/// than the kind allows, with `…` where words were cut.
///
/// The one place such words are tidied: anything an add-on says that is
/// shown as a message or logged goes through here.
pub(crate) fn plain(words: &mut String, kind: Words) {
    let spoils = |c: char| spoils_a_line(c) && !(c == '\n' && kind.keeps_lines());
    let fits = words.chars().nth(kind.limit()).is_none();
    if fits && !words.contains(spoils) {
        return;
    }
    let mut tidy: String = words
        .chars()
        .take(kind.limit())
        .map(|c| if spoils(c) { ' ' } else { c })
        .collect();
    if !fits {
        tidy.push('…');
    }
    *words = tidy;
}

/// The same for words that may not be there.
fn plain_if_any(words: &mut Option<String>, kind: Words) {
    if let Some(words) = words {
        plain(words, kind);
    }
}

/// An error an add-on answered, with its words made [`plain`]. They go
/// on to the window and to the core's log.
pub(crate) fn said(mut error: ProviderError) -> ProviderError {
    match &mut error {
        ProviderError::NotFound(words)
        | ProviderError::Network(words)
        | ProviderError::Incompatible(words)
        | ProviderError::Unplayable(words)
        | ProviderError::NotForSaving(words)
        | ProviderError::Other(words) => plain(words, Words::Message),
        ProviderError::Unsupported(_)
        | ProviderError::AuthRequired
        | ProviderError::AuthExpired
        | ProviderError::RateLimited => {}
    }
    error
}

/// The walk over one answer.
pub(crate) struct Check<'a> {
    /// The add-on's own id: the only one an id in its answers may have.
    provider: &'a ProviderId,
    /// How many rows were dropped for carrying another source's id, or
    /// an id that is none.
    pub(crate) dropped: usize,
}

impl<'a> Check<'a> {
    pub(crate) fn new(provider: &'a ProviderId) -> Self {
        Self {
            provider,
            dropped: 0,
        }
    }

    /// Whether an id is one azmusic takes from this add-on: the
    /// add-on's own, and fit to be an id. Every id of every kind that
    /// an answer carries comes through here.
    fn id(&self, id: &impl AnId) -> Result<(), Refused> {
        if id.whose() != self.provider {
            Err(Refused::NotItsOwn)
        } else if !is_id(id.text()) {
            Err(Refused::NoId)
        } else {
            Ok(())
        }
    }

    /// The same for an id that may not be there.
    fn id_if_any(&self, id: Option<&impl AnId>) -> Result<(), Refused> {
        id.map_or(Ok(()), |id| self.id(id))
    }

    /// Whether every artist that is named with a page to open is one of
    /// this source's.
    fn artist_refs(&self, artists: &[ArtistRef]) -> Result<(), Refused> {
        artists.iter().try_for_each(|artist| {
            let ArtistRef { id, name: _ } = artist;
            self.id_if_any(id.as_ref())
        })
    }

    fn album_ref(&self, album: Option<&AlbumRef>) -> Result<(), Refused> {
        album.map_or(Ok(()), |album| {
            let AlbumRef { id, title: _ } = album;
            self.id_if_any(id.as_ref())
        })
    }

    /// Whether the track is this source's, with everything it points at.
    /// Its pictures are held to the rule either way.
    fn track(&self, track: &mut Track) -> Result<(), Refused> {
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
        self.id(id)?;
        self.artist_refs(artists)?;
        self.album_ref(album.as_ref())
    }

    fn album(&self, album: &mut Album) -> Result<(), Refused> {
        let Album {
            id,
            title: _,
            artists,
            year: _,
            artwork,
        } = album;
        pictures(artwork);
        self.id(id)?;
        self.artist_refs(artists)
    }

    fn artist(&self, artist: &mut Artist) -> Result<(), Refused> {
        let Artist {
            id,
            name: _,
            artwork,
        } = artist;
        pictures(artwork);
        self.id(id)
    }

    fn playlist(&self, playlist: &mut Playlist) -> Result<(), Refused> {
        let Playlist {
            id,
            title: _,
            owner: _,
            track_count: _,
            artwork,
            editable: _,
        } = playlist;
        pictures(artwork);
        self.id(id)
    }

    fn category(&self, category: &mut Category) -> Result<(), Refused> {
        let Category {
            id,
            title: _,
            color: _,
        } = category;
        self.id(&*id)
    }

    fn podcast(&self, podcast: &mut Podcast) -> Result<(), Refused> {
        let Podcast {
            id,
            title: _,
            author: _,
            description: _,
            artwork,
            // Whether the user follows it is the add-on's to say.
            subscribed: _,
        } = podcast;
        pictures(artwork);
        self.id(id)
    }

    fn episode(&self, episode: &mut Episode) -> Result<(), Refused> {
        let Episode {
            track,
            published: _,
            description: _,
        } = episode;
        self.track(track)
    }

    /// Whether a row is this source's, whatever kind of row it is.
    fn item(&self, item: &mut Item) -> Result<(), Refused> {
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
    fn keep<T>(
        &mut self,
        rows: &mut Vec<T>,
        is_ours: impl Fn(&Self, &mut T) -> Result<(), Refused>,
    ) {
        let before = rows.len();
        rows.retain_mut(|row| is_ours(self, row).is_ok());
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

/// The furthest into a track an add-on may say the listener got. What
/// plays here is hours long at most.
const FURTHEST_PLACE: std::time::Duration = std::time::Duration::from_secs(7 * 24 * 60 * 60);

impl Answered for Option<std::time::Duration> {
    /// Where to go on from in a track. The core seeks there: a place
    /// further in than anything lasts is no place, and the track then
    /// plays from its beginning.
    fn checked(self, _: &mut Check<'_>) -> Result<Self, Refused> {
        Ok(self.filter(|place| *place <= FURTHEST_PLACE))
    }
}

impl Answered for Imported {
    /// Three counts, which are shown as numbers in a sentence of
    /// azmusic's own.
    fn checked(self, _: &mut Check<'_>) -> Result<Self, Refused> {
        let Self {
            added: _,
            already: _,
            left_out: _,
        } = &self;
        Ok(self)
    }
}

impl Answered for Track {
    fn checked(mut self, check: &mut Check<'_>) -> Result<Self, Refused> {
        check.track(&mut self)?;
        Ok(self)
    }
}

impl Answered for Playlist {
    fn checked(mut self, check: &mut Check<'_>) -> Result<Self, Refused> {
        check.playlist(&mut self)?;
        Ok(self)
    }
}

impl Answered for (Album, Vec<Track>) {
    fn checked(mut self, check: &mut Check<'_>) -> Result<Self, Refused> {
        check.album(&mut self.0)?;
        check.tracks(&mut self.1);
        Ok(self)
    }
}

impl Answered for (Artist, Page) {
    fn checked(mut self, check: &mut Check<'_>) -> Result<Self, Refused> {
        check.artist(&mut self.0)?;
        check.page(&mut self.1);
        Ok(self)
    }
}

impl Answered for (Playlist, Vec<Track>) {
    fn checked(mut self, check: &mut Check<'_>) -> Result<Self, Refused> {
        check.playlist(&mut self.0)?;
        check.tracks(&mut self.1);
        Ok(self)
    }
}

impl Answered for (Podcast, Vec<Episode>) {
    fn checked(mut self, check: &mut Check<'_>) -> Result<Self, Refused> {
        check.podcast(&mut self.0)?;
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
        if top.as_mut().is_some_and(|top| check.item(top).is_err()) {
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
    /// A comment has an id of its own kind, which is no source's and is
    /// held to what any id's text is; its writer's picture is held to
    /// the rule.
    fn checked(mut self, check: &mut Check<'_>) -> Result<Self, Refused> {
        let Comments {
            total: _,
            comments,
            more: _,
        } = &mut self;
        let before = comments.len();
        comments.retain_mut(|comment| {
            let Comment {
                id,
                author: _,
                author_avatar,
                by_artist: _,
                text: _,
                published: _,
                likes: _,
                replies: _,
            } = comment;
            picture(author_avatar);
            is_id(id)
        });
        check.dropped += before - comments.len();
        Ok(self)
    }
}

impl Answered for Account {
    fn checked(mut self, _: &mut Check<'_>) -> Result<Self, Refused> {
        let Account {
            name,
            avatar_url,
            premium: _,
        } = &mut self;
        plain(name, Words::Name);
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
    ///
    /// An add-on may say that a stream is from a server of the user's
    /// own: that only has the engine take more care of it. That the
    /// server is to be asked past the system's proxy is believed of this
    /// computer alone, where every plain `http` address allowed here is.
    /// For any other host it would be the add-on's word against the
    /// system's setting, which may be there so that nothing goes out
    /// around it.
    ///
    /// One that says neither, as every add-on did before it could, is
    /// taken for the user's own and to be asked directly if all of it is
    /// on this computer: no proxy has any business with that, and the
    /// address may hold a key.
    fn checked(mut self, _: &mut Check<'_>) -> Result<Self, Refused> {
        let Self {
            url,
            headers,
            codec: _,
            bitrate_kbps: _,
            duration: _,
            expires_at: _,
            pieces,
            // An add-on may say that what it plays is a broadcast. It
            // makes no address any more allowed than it was.
            live: _,
            own_server,
        } = &mut self;
        let (url, headers, pieces) = (&*url, &*headers, &*pieces);
        let on_this_computer = |address: &str| address.starts_with("http://");
        let is_here = on_this_computer(url)
            && pieces.as_ref().is_none_or(|StreamPieces { init, parts }| {
                on_this_computer(init) && parts.iter().all(|part| on_this_computer(&part.url))
            });
        match own_server {
            Some(OwnServer { direct }) => *direct &= is_here,
            None if is_here => *own_server = Some(OwnServer { direct: true }),
            None => {}
        }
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
    /// The files are passed on as they are. Whether they are where the
    /// target said, regular files and not empty is the core's to judge
    /// (`SaveTarget::holds`), as with every provider: it believes
    /// nothing a save answers, and this end knows no more than it does.
    /// The note is shown and logged.
    fn checked(mut self, _: &mut Check<'_>) -> Result<Self, Refused> {
        let Self {
            audio: _,
            cover: _,
            note,
        } = &mut self;
        plain_if_any(note, Words::Message);
        Ok(self)
    }
}

impl Answered for LinkSignIn {
    /// The window opens it: a page on the web and nothing else. And it
    /// shows the code.
    fn checked(mut self, _: &mut Check<'_>) -> Result<Self, Refused> {
        let Self {
            url,
            code,
            expires_in: _,
        } = &mut self;
        plain_if_any(code, Words::Code);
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

impl Answered for Vec<SignInChoice> {
    /// What was found to sign in to is drawn as a list in the window,
    /// in words that came from whatever answered the add-on's look: a
    /// name and a whereabouts made [`plain`] and held to a length, and
    /// no more rows than a look may answer with. The id goes back to
    /// the add-on as it came, so it is taken or the row is not: it is
    /// held to what any id's text is, and an empty one picks nothing.
    fn checked(mut self, check: &mut Check<'_>) -> Result<Self, Refused> {
        self.truncate(SignInChoice::MOST);
        let before = self.len();
        self.retain_mut(|choice| {
            let SignInChoice { id, name, detail } = choice;
            plain(name, Words::Choice);
            plain(detail, Words::Choice);
            !id.is_empty() && is_id(id)
        });
        check.dropped += before - self.len();
        Ok(self)
    }
}

impl Answered for Vec<Requirement> {
    /// Every field of a requirement is shown in the window's notice.
    fn checked(mut self, _: &mut Check<'_>) -> Result<Self, Refused> {
        self.truncate(MOST_REQUIREMENTS);
        for requirement in &mut self {
            let Requirement {
                name,
                purpose,
                state: _,
                version,
                location,
                note,
                advice,
            } = requirement;
            plain(name, Words::Message);
            plain(purpose, Words::Message);
            plain_if_any(version, Words::Message);
            plain_if_any(note, Words::Message);
            plain(advice, Words::Message);
            // A path is shown too. One of an ordinary kind is left as it
            // is, bytes that are no text included.
            if let Some(path) = location {
                let mut shown = path.to_string_lossy().into_owned();
                let before = shown.clone();
                plain(&mut shown, Words::Message);
                if shown != before {
                    *path = shown.into();
                }
            }
        }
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
            subscribed: false,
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

    /// One row of every kind, each under the id `id`.
    fn each_kind_under(id: &str) -> Vec<Item> {
        vec![
            Item::Track(track(id)),
            Item::Album(album(id)),
            Item::Artist(artist(id)),
            Item::Playlist(playlist(id)),
            Item::Category(category(id)),
            Item::Podcast(podcast(id)),
            Item::Episode(episode(id)),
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

    /// Texts no id has: with a line's end, a control character, a line
    /// or paragraph separator or a mark that turns a line round in it,
    /// or a byte too long.
    fn no_ids() -> Vec<String> {
        let mut none: Vec<String> = [
            "a\nb",
            "a\r\nb",
            "a\tb",
            "a\u{0}b",
            "a\u{1b}[2Jb",
            "a\u{7f}b",
            "a\u{85}b",
            "a\u{2028}b",
            "a\u{2029}b",
            "a\u{202e}b",
            "a\u{202a}b",
            "a\u{2066}b",
            "a\u{2069}b",
            "a\u{200e}b",
            "a\u{200f}b",
            "a\u{61c}b",
            "\n",
        ]
        .map(str::to_owned)
        .into();
        none.push("a".repeat(257));
        // Counted in bytes: 129 letters of two.
        none.push("é".repeat(129));
        none
    }

    /// Texts that are ids, though not every service's look like them.
    fn ids() -> Vec<String> {
        let mut ids: Vec<String> = [
            "dQw4w9WgXcQ",
            "OLAK5uy_k1234567890abcdefghijklmnopqrstuvw",
            "pl:42",
            "with a space",
            "/music/An album/01 - A song.flac",
            "夜に駆ける",
            "a\u{a0}b",
            "~!@#$%^&*()_+{}|<>?",
        ]
        .map(str::to_owned)
        .into();
        ids.push("a".repeat(256));
        ids.push("é".repeat(128));
        ids
    }

    #[test]
    fn an_ids_own_text_is_plain_and_of_a_length() {
        for id in ids() {
            assert!(is_id(&id), "{id:?}");
        }
        for none in no_ids() {
            assert!(!is_id(&none), "{none:?}");
        }
    }

    #[test]
    fn a_row_with_an_id_that_is_none_is_dropped_whatever_kind_it_is() {
        for none in no_ids() {
            let mut rows = one_of_each("fake");
            rows.extend(each_kind_under(&format!("fake:{none}")));
            rows.push(Item::Track(track("fake:last")));
            let (kept, dropped) = checked(rows);
            let mut ours = one_of_each("fake");
            ours.push(Item::Track(track("fake:last")));
            assert_eq!(kept, Ok(ours), "{none:?}");
            assert_eq!(dropped, 7, "{none:?}");
        }
        // An id that only looks unusual is kept, of every kind.
        for id in ids() {
            let rows = each_kind_under(&format!("fake:{id}"));
            assert_eq!(checked(rows.clone()), (Ok(rows), 0), "{id:?}");
        }
    }

    #[test]
    fn a_row_that_points_at_an_artist_or_album_under_an_id_that_is_none_is_dropped() {
        for none in no_ids() {
            let mut by_nobody = track("fake:1");
            by_nobody.artists.push(ArtistRef {
                id: Some(format!("fake:{none}").parse().unwrap()),
                name: "Somebody".into(),
            });
            let mut on_nothing = track("fake:2");
            on_nothing.album = Some(AlbumRef {
                id: Some(format!("fake:{none}").parse().unwrap()),
                title: "An album".into(),
            });
            let mut album_by_nobody = album("fake:a");
            album_by_nobody.artists.push(ArtistRef {
                id: Some(format!("fake:{none}").parse().unwrap()),
                name: "Somebody".into(),
            });
            let mut an_episode = episode("fake:e");
            an_episode.track.album = on_nothing.album.clone();
            let rows = vec![
                Item::Track(by_nobody),
                Item::Track(track("fake:kept")),
                Item::Track(on_nothing),
                Item::Album(album_by_nobody),
                Item::Episode(an_episode),
            ];
            let (kept, dropped) = checked(rows);
            assert_eq!(kept, Ok(vec![Item::Track(track("fake:kept"))]), "{none:?}");
            assert_eq!(dropped, 4, "{none:?}");
        }
    }

    #[test]
    fn the_thing_asked_for_under_an_id_that_is_none_is_refused() {
        for none in no_ids() {
            let id = format!("fake:{none}");
            assert_eq!(checked(track(&id)).0, Err(Refused::NoId), "{none:?}");
            assert_eq!(checked(playlist(&id)).0, Err(Refused::NoId), "{none:?}");
            assert_eq!(
                checked((album(&id), vec![track("fake:1")])).0,
                Err(Refused::NoId)
            );
            let page = Page {
                title: String::new(),
                shelves: Vec::new(),
            };
            assert_eq!(checked((artist(&id), page)).0, Err(Refused::NoId));
            assert_eq!(
                checked((playlist(&id), vec![track("fake:1")])).0,
                Err(Refused::NoId)
            );
            assert_eq!(
                checked((podcast(&id), vec![episode("fake:1")])).0,
                Err(Refused::NoId)
            );

            // In what comes with the thing asked for, it is a row like
            // any other.
            let tracks = vec![track("fake:1"), track(&id), track("fake:3")];
            assert_eq!(
                checked((album("fake:a"), tracks)),
                (
                    Ok((album("fake:a"), vec![track("fake:1"), track("fake:3")])),
                    1
                )
            );
            let found = SearchResults {
                top: Some(Item::Artist(artist(&id))),
                shelves: Vec::new(),
            };
            let (found, dropped) = checked(found);
            assert_eq!(found.unwrap().top, None);
            assert_eq!(dropped, 1);
        }
        // Another source's comes first: that is what would do harm.
        let foreign = format!("ytmusic:{}", "a".repeat(300));
        assert_eq!(checked(track(&foreign)).0, Err(Refused::NotItsOwn));
    }

    #[test]
    fn a_comment_under_an_id_that_is_none_is_dropped() {
        let comment = |id: &str| Comment {
            id: id.to_owned(),
            author: "Somebody".into(),
            author_avatar: None,
            by_artist: false,
            text: "Words.".into(),
            published: "today".into(),
            likes: "1".into(),
            replies: "0".into(),
        };
        for none in no_ids() {
            let comments = Comments {
                total: Some("3".into()),
                comments: vec![comment("c1"), comment(&none), comment("c3")],
                more: Some("a token\nof any shape".into()),
            };
            let (kept, dropped) = checked(comments);
            let kept = kept.unwrap();
            assert_eq!(kept.comments, [comment("c1"), comment("c3")], "{none:?}");
            assert_eq!(kept.more.as_deref(), Some("a token\nof any shape"));
            assert_eq!(dropped, 1);
        }
    }

    #[test]
    fn a_mark_that_turns_a_line_round_is_taken_out_of_words() {
        // As a terminal would show it: "evil" where "live" was written.
        let turned = "the file is \u{202e}evil\u{202c} and safe";
        let mut words = turned.to_owned();
        plain(&mut words, Words::Message);
        assert_eq!(words, "the file is  evil  and safe");

        for mark in [
            '\u{61c}', '\u{200e}', '\u{200f}', '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}',
            '\u{202e}', '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}',
        ] {
            for kind in [
                Words::Message,
                Words::Notice,
                Words::Name,
                Words::Code,
                Words::Log,
            ] {
                let mut words = format!("a{mark}b");
                plain(&mut words, kind);
                assert_eq!(words, "a b", "{mark:?} in {kind:?}");
            }
        }
        // Writing that runs the other way by itself is left as it is.
        let mut name = "مرحبا שלום".to_owned();
        plain(&mut name, Words::Name);
        assert_eq!(name, "مرحبا שלום");
        // And a notice keeps its paragraphs still.
        let mut notice = "One.\n\nTwo\u{202e}.".to_owned();
        plain(&mut notice, Words::Notice);
        assert_eq!(notice, "One.\n\nTwo .");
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
            for stream in [StreamDescriptor::from_url(url), in_pieces(url, &[url, url])] {
                let mut taken = stream.clone();
                if url.starts_with("http:") {
                    taken.own_server = Some(OwnServer { direct: true });
                }
                assert_eq!(checked(stream).0, Ok(taken), "{url}");
            }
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
    fn a_stream_may_say_it_is_live_and_is_held_to_the_same_addresses() {
        let mut stream = StreamDescriptor::from_url("https://radio.example/stream");
        stream.live = true;
        assert_eq!(checked(stream.clone()).0, Ok(stream));
        // Being a broadcast lets no address through that was not allowed.
        let mut elsewhere = StreamDescriptor::from_url("http://radio.example/stream");
        elsewhere.live = true;
        assert_eq!(checked(elsewhere).0, Err(Refused::Stream));

        // An add-on built before there were live streams says nothing of
        // it, and its streams are not live.
        let old = r#"{"url":"https://cdn.example/a","headers":{},"codec":null,
            "bitrate_kbps":null,"duration":null,"expires_at":null}"#;
        let read: StreamDescriptor = serde_json::from_str(old).expect("it is read");
        assert!(!read.live);
        let sent =
            serde_json::to_value(StreamDescriptor { live: true, ..read }).expect("it is written");
        assert_eq!(sent["live"], true);
    }

    #[test]
    fn a_stream_may_say_it_is_from_the_user_s_own_server_and_goes_past_no_proxy_by_that() {
        let from = |mut stream: StreamDescriptor, direct: bool| {
            stream.own_server = Some(OwnServer { direct });
            stream
        };
        let (here, there) = ("http://127.0.0.1:8080/a", "https://cdn.example/a");
        let at = |url: &str| StreamDescriptor::from_url(url);
        for (stream, believed) in [
            (at(here), true),
            (in_pieces(here, &[here]), true),
            (at(there), false),
            (at("https://192.168.1.20/a"), false),
            (in_pieces(there, &[here]), false),
            (in_pieces(here, &[here, there]), false),
        ] {
            assert_eq!(
                checked(from(stream.clone(), true)).0,
                Ok(from(stream.clone(), believed)),
                "{}",
                stream.url
            );
            let not_direct = from(stream, false);
            assert_eq!(checked(not_direct.clone()).0, Ok(not_direct));
        }
        // One from this computer that says nothing is taken for the user's
        // own, as from every add-on built before there was this to say.
        for stream in [at(here), in_pieces(here, &[here])] {
            assert_eq!(checked(stream.clone()).0, Ok(from(stream, true)));
        }
        for stream in [
            at(there),
            in_pieces(there, &[here]),
            in_pieces(here, &[here, there]),
        ] {
            assert_eq!(checked(stream.clone()).0, Ok(stream));
        }
        // It lets no address through that was not allowed.
        assert_eq!(
            checked(from(at("http://192.168.1.20/a"), true)).0,
            Err(Refused::Stream)
        );
        // An add-on built before there was this to say says nothing.
        let old = r#"{"url":"https://cdn.example/a","headers":{},"codec":null,
            "bitrate_kbps":null,"duration":null,"expires_at":null}"#;
        let read: StreamDescriptor = serde_json::from_str(old).expect("it is read");
        assert_eq!(read.own_server, None);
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

    fn tidied(words: &str, kind: Words) -> String {
        let mut words = words.to_owned();
        plain(&mut words, kind);
        words
    }

    #[test]
    fn words_that_are_shown_or_logged_are_plain_and_of_a_length() {
        let ordinary = "The song could not be fetched: it is not out yet. “Später” — 後で";
        for kind in [Words::Message, Words::Notice, Words::Name, Words::Code] {
            let short: String = ordinary.chars().take(kind.limit().min(60)).collect();
            assert_eq!(tidied(&short, kind), short);
            assert_eq!(tidied("", kind), "");
        }
        // Nothing that steers a terminal or ends a line.
        assert_eq!(
            tidied(
                "one\ntwo\r\nthree\tfour\u{1b}[31m\u{7}\u{0}\u{9b}x",
                Words::Message
            ),
            "one two  three four [31m   x"
        );
        assert_eq!(
            tidied("fake line\u{2028}2026-12-26 ERROR\u{2029}x", Words::Message),
            "fake line 2026-12-26 ERROR x"
        );
        // A notice keeps its paragraphs, and nothing else of the kind.
        assert_eq!(
            tidied("One.\n\nTwo.\r\n\u{1b}[2J\u{2028}Three.", Words::Notice),
            "One.\n\nTwo. \n [2J Three."
        );
        // No more than the kind allows, counted in characters.
        for kind in [Words::Message, Words::Notice, Words::Name, Words::Code] {
            let limit = kind.limit();
            let exactly = "é".repeat(limit);
            assert_eq!(tidied(&exactly, kind), exactly);
            let cut = tidied(&"é".repeat(limit + 1), kind);
            assert_eq!(cut.chars().count(), limit + 1);
            assert_eq!(cut, format!("{exactly}…"));
            let long = tidied(&"a\n".repeat(1_000_000), kind);
            assert_eq!(long.chars().count(), limit + 1);
            assert_eq!(long.contains('\n'), kind == Words::Notice);
        }
        assert_eq!(Words::Message.limit(), 500);
        assert_eq!(Words::Notice.limit(), 4000);
    }

    #[test]
    fn an_errors_words_are_made_plain_whichever_error_it_is() {
        let spoilt = format!("no\u{1b}[31m\n{}", "a".repeat(600));
        let plain_words = tidied(&spoilt, Words::Message);
        assert_eq!(plain_words.chars().count(), 501);
        assert!(!plain_words.contains(['\n', '\u{1b}']));
        for (error, wanted) in [
            (
                ProviderError::NotFound(spoilt.clone()),
                ProviderError::NotFound(plain_words.clone()),
            ),
            (
                ProviderError::Network(spoilt.clone()),
                ProviderError::Network(plain_words.clone()),
            ),
            (
                ProviderError::Incompatible(spoilt.clone()),
                ProviderError::Incompatible(plain_words.clone()),
            ),
            (
                ProviderError::Unplayable(spoilt.clone()),
                ProviderError::Unplayable(plain_words.clone()),
            ),
            (
                ProviderError::Other(spoilt.clone()),
                ProviderError::Other(plain_words.clone()),
            ),
            (ProviderError::AuthRequired, ProviderError::AuthRequired),
            (ProviderError::AuthExpired, ProviderError::AuthExpired),
            (ProviderError::RateLimited, ProviderError::RateLimited),
            (
                ProviderError::Unsupported(azmusic_provider::Capability::Lyrics),
                ProviderError::Unsupported(azmusic_provider::Capability::Lyrics),
            ),
        ] {
            assert_eq!(said(error), wanted);
        }
    }

    #[test]
    fn a_note_a_requirement_a_name_and_a_code_are_made_plain() {
        let spoilt = format!("line one\nline two\u{1b}]0;title\u{7}{}", "a".repeat(600));
        let wanted = tidied(&spoilt, Words::Message);
        assert_ne!(spoilt, wanted);

        let saved = SavedFile {
            audio: "/music/abc.flac".into(),
            cover: None,
            note: Some(spoilt.clone()),
        };
        let kept = checked(saved).0.unwrap();
        assert_eq!(kept.note.as_deref(), Some(wanted.as_str()));
        assert_eq!(kept.audio, std::path::Path::new("/music/abc.flac"));

        let requirement = Requirement {
            name: spoilt.clone(),
            purpose: spoilt.clone(),
            state: azmusic_provider::RequirementState::Missing,
            version: Some(spoilt.clone()),
            location: Some(format!("/usr/bin/{spoilt}").into()),
            note: Some(spoilt.clone()),
            advice: spoilt.clone(),
        };
        let ordinary = Requirement {
            name: "a-helper".into(),
            purpose: "playing".into(),
            state: azmusic_provider::RequirementState::Ok,
            version: None,
            location: Some("/usr/bin/a-helper".into()),
            note: None,
            advice: String::new(),
        };
        let mut many = vec![requirement, ordinary.clone()];
        many.extend(std::iter::repeat_n(ordinary.clone(), 100));
        let kept = checked(many).0.unwrap();
        assert_eq!(kept.len(), 16);
        assert_eq!(kept[1], ordinary);
        let first = &kept[0];
        for words in [&first.name, &first.purpose, &first.advice] {
            assert_eq!(words, &wanted);
        }
        assert_eq!(first.version.as_deref(), Some(wanted.as_str()));
        assert_eq!(first.note.as_deref(), Some(wanted.as_str()));
        let location = first.location.as_ref().unwrap().to_str().unwrap();
        assert!(
            !location.contains(['\n', '\u{1b}', '\u{7}']),
            "{location:?}"
        );
        assert_eq!(location.chars().count(), 501);

        let account = Account {
            name: format!("Some\nbody\u{1b}[1m{}", "a".repeat(300)),
            avatar_url: None,
            premium: None,
        };
        let name = checked(AuthState::SignedIn(account.clone())).0.unwrap();
        let AuthState::SignedIn(named) = name else {
            panic!("somebody is signed in");
        };
        assert_eq!(named.name, tidied(&account.name, Words::Name));
        assert_eq!(named.name.chars().count(), 201);
        assert!(named.name.starts_with("Some body [1m"));

        let link = LinkSignIn {
            url: "https://login.example/device".into(),
            code: Some(format!("AB\nCD{}", "E".repeat(100))),
            expires_in: Duration::from_secs(300),
        };
        let code = checked(link).0.unwrap().code.unwrap();
        assert!(code.starts_with("AB CDE"));
        assert_eq!(code.chars().count(), 65);
    }

    #[test]
    fn what_was_found_to_sign_in_to_is_plain_of_a_length_and_has_an_id() {
        let choice = |id: &str, name: &str, detail: &str| SignInChoice {
            id: id.into(),
            name: name.into(),
            detail: detail.into(),
        };
        let spoilt = format!("Attic\nserver\u{1b}[2J\u{202e}{}", "a".repeat(400));
        let found = vec![
            choice(
                "uuid:1",
                "Music box",
                "http://192.168.1.20:8200/rootDesc.xml",
            ),
            choice("uuid:2", &spoilt, &spoilt),
            // An id that would spoil a line of the log, one that is too
            // long, and none at all: the row is dropped. It is never
            // tidied, since it has to go back as it came.
            choice("uuid:3\nINFO signed in", "A", ""),
            choice(&"u".repeat(300), "B", ""),
            choice("", "C", ""),
            // Nothing to show is still something to pick.
            choice("uuid:4", "", ""),
        ];
        let (kept, dropped) = checked(found);
        let kept = kept.unwrap();
        assert_eq!(dropped, 3);
        assert_eq!(
            kept[0],
            choice(
                "uuid:1",
                "Music box",
                "http://192.168.1.20:8200/rootDesc.xml"
            )
        );
        assert_eq!(kept[1].id, "uuid:2");
        for words in [&kept[1].name, &kept[1].detail] {
            assert_eq!(words, &tidied(&spoilt, Words::Choice));
            assert!(words.starts_with("Attic server [2J a"), "{words:?}");
            assert_eq!(words.chars().count(), SignInChoice::LONGEST + 1);
        }
        assert_eq!(kept[2], choice("uuid:4", "", ""));
        assert_eq!(kept.len(), 3);

        // And no more of them than one look may answer with.
        let many: Vec<SignInChoice> = (0..500)
            .map(|n| choice(&format!("uuid:{n}"), "A server", ""))
            .collect();
        assert_eq!(checked(many).0.unwrap().len(), SignInChoice::MOST);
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
