// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The [`Provider`] trait.

use async_trait::async_trait;
use azmusic_model::{
    Album, AlbumId, Artist, ArtistId, CategoryId, Comments, Episode, Item, LikeStatus, Lyrics,
    Page, Playlist, PlaylistId, Podcast, PodcastId, ProviderId, SearchQuery, SearchResults,
    SearchSuggestion, Track, TrackId,
};
use serde::{Deserialize, Serialize};

use crate::{
    Capabilities, Capability, Imported, Listened, Playback, ProviderError, Requirement,
    ResolveOptions, Result, SaveTarget, SavedFile,
};

/// The signed-in user, as far as the service tells us.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    /// Display name.
    pub name: String,
    /// Avatar image URL.
    pub avatar_url: Option<String>,
    /// Whether the account has a paid plan. `None` when unknown.
    pub premium: Option<bool>,
}

/// Whether anyone is signed in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuthState {
    /// Nobody is signed in. Public browsing and playback may still work.
    SignedOut,
    /// Signed in as this account.
    SignedIn(Account),
    /// Credentials are stored but the service rejected them.
    Expired,
}

/// What the user gives a provider to sign in.
///
/// azmusic has no embedded browser, so sign-in is by material the user brings
/// from one: a cookie header copied or imported from their browser, or a
/// token for services that issue them.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Credentials {
    /// The cookies of a browser that is signed in to the service: the
    /// value of its `Cookie` request header, or the contents of a
    /// `cookies.txt` file exported from it.
    CookieHeader(String),
    /// A user name and password or app password.
    Password {
        /// Login name.
        username: String,
        /// Password or app password.
        password: String,
    },
    /// An API token.
    Token(String),
    /// A browser on this computer that is signed in to the service: the
    /// [`Browser::id`] of one of [`Provider::sign_in_browsers`]. The
    /// provider reads the service's cookies out of it by itself.
    Browser(String),
    /// A server of the user's own and, where it has accounts, an account
    /// on it: for a service people host themselves. Which of the three
    /// the provider wants is what [`Provider::server_sign_in`] says.
    Server {
        /// The server's address as the user typed it, such as
        /// `https://music.example.org` or `192.168.1.20:8096`. The
        /// provider decides what it accepts and tidies it.
        address: String,
        /// Login name. Empty where the provider does not ask for one
        /// ([`Needed::Unused`]) or the user left one that is
        /// [`Needed::Optional`] out.
        username: String,
        /// Password, empty on the same terms. A provider keeps the token
        /// the server gives for it and never the password itself, unless
        /// it says otherwise in [`ServerSignIn::password_kept`]: a kind
        /// of server that gives nothing to keep in a password's place
        /// leaves a provider only the password to keep.
        password: String,
    },
    /// The sign-in the provider began with [`Provider::sign_in_link`],
    /// which the user finishes in a web browser. Signing in with this
    /// waits until they have, or until the link runs out.
    Link,
    /// The address the user's browser ended at after the page from
    /// [`Provider::sign_in_page`], copied back by hand: for a service
    /// whose sign-in ends at an address of its own that no program here
    /// can listen at. It carries the code the sign-in is finished with,
    /// so it is as secret as a password until then.
    Address(String),
    /// One of the things [`Provider::sign_in_choices`] found: its
    /// [`SignInChoice::id`]. No secret; a provider takes only an id it
    /// gave out itself, whatever it is handed.
    Choice(String),
}

/// One of the ways a provider can be signed in to, for the window to
/// offer. A provider lists the ones it takes in
/// [`Provider::sign_in_methods`], the one to offer first at the front.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignInMethod {
    /// A browser on this computer that is signed in:
    /// [`Credentials::Browser`].
    Browser,
    /// Cookies copied or exported from a browser:
    /// [`Credentials::CookieHeader`].
    Cookies,
    /// A server's address, a user name and a password:
    /// [`Credentials::Server`].
    Server,
    /// A page to open and, as a rule, a short code to type there:
    /// [`Provider::sign_in_link`], then [`Credentials::Link`].
    Link,
    /// A page to open, and the address it ends at to copy back:
    /// [`Provider::sign_in_page`], then [`Credentials::Address`].
    PastedLink,
    /// One of a list the provider finds by looking, as servers on the
    /// user's network: [`Provider::sign_in_choices`], then
    /// [`Credentials::Choice`].
    Pick,
}

/// Whether one field of a sign-in is to be filled in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Needed {
    /// Nothing can be done without it.
    Required,
    /// Some servers want it and some do not: it may be left empty.
    Optional,
    /// The provider does not look at it, so it is not asked for.
    Unused,
}

/// What signing in to a server ([`SignInMethod::Server`]) takes beside
/// the server's address, and what becomes of the password: what
/// [`Provider::server_sign_in`] answers, for the window to draw its
/// fields from and to tell the user the truth with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ServerSignIn {
    /// The user name.
    pub user: Needed,
    /// The password.
    pub password: Needed,
    /// Whether the provider keeps the password itself for later
    /// sessions, where another keeps a token the server gave for it.
    /// The user is told so before they type one.
    pub password_kept: bool,
}

impl Default for ServerSignIn {
    /// A server with accounts that gives a token to keep: a user name,
    /// and a password that may be empty since an account may have none.
    fn default() -> Self {
        Self {
            user: Needed::Required,
            password: Needed::Optional,
            password_kept: false,
        }
    }
}

/// One of the things a provider found to sign in to
/// ([`SignInMethod::Pick`]): a server on the user's network, as a rule.
///
/// What it says comes from whatever answered the look, so a provider
/// hands it out as one line of plain text each and no longer than
/// [`SignInChoice::LONGEST`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignInChoice {
    /// What to give back as [`Credentials::Choice`].
    pub id: String,
    /// What it calls itself, for showing.
    pub name: String,
    /// What tells it from another of the same name, for showing: where
    /// it is, as a rule. May be empty.
    pub detail: String,
}

impl SignInChoice {
    /// The most characters of any one of its three texts.
    pub const LONGEST: usize = 256;

    /// The most of them one look may answer with.
    pub const MOST: usize = 64;
}

/// A sign-in the user finishes in a web browser, on any device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkSignIn {
    /// The page to open. Always `https`.
    pub url: String,
    /// What to type on that page, where the address does not carry it.
    pub code: Option<String>,
    /// How long the user has.
    pub expires_in: std::time::Duration,
}

/// The application a provider asks its service in the name of, for a
/// service that answers only programs registered with it.
///
/// Its id is no secret: the service prints it in the address of its own
/// sign-in page. It names who is asking, so a provider never uses one
/// that was given to somebody else's program.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Application {
    /// Whether azmusic came with the id of one. An id the user names is
    /// used in its place.
    pub built_in: bool,
    /// The page a user registers one on. Always `https`.
    pub page: String,
    /// How to register one and what to enter there, in words for the
    /// user.
    pub advice: String,
}

/// A web browser on this computer that a provider can read its service's
/// cookies out of, so that the user exports nothing by hand.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Browser {
    /// What to give back as [`Credentials::Browser`]. A provider takes
    /// only the ids it gave out itself, whatever it is handed.
    pub id: String,
    /// The browser's name, for showing.
    pub name: String,
}

impl std::fmt::Debug for Credentials {
    /// Never prints the secret.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::CookieHeader(_) => f.write_str("Credentials::CookieHeader(<redacted>)"),
            Self::Password { username, .. } => {
                write!(
                    f,
                    "Credentials::Password {{ username: {username:?}, password: <redacted> }}"
                )
            }
            Self::Token(_) => f.write_str("Credentials::Token(<redacted>)"),
            // Which browser is no secret; what is in it never gets here.
            Self::Browser(id) => write!(f, "Credentials::Browser({id:?})"),
            Self::Server {
                address, username, ..
            } => write!(
                f,
                "Credentials::Server {{ address: {address:?}, username: {username:?}, password: <redacted> }}"
            ),
            Self::Link => f.write_str("Credentials::Link"),
            Self::Address(_) => f.write_str("Credentials::Address(<redacted>)"),
            // Which of the things found is no secret either.
            Self::Choice(id) => write!(f, "Credentials::Choice({id:?})"),
        }
    }
}

/// What sort of place a source's music comes from, for the picture the
/// window puts beside its name ([`Provider::kind`]). It says nothing of
/// what the source can do: that is its capabilities.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum SourceKind {
    /// A music service on the internet, which is also what a provider
    /// that says nothing is taken for.
    #[default]
    Service,
    /// Folders on this computer.
    Folder,
    /// A music server of the user's own, or of somebody they know.
    Server,
    /// Devices found on the user's network.
    Network,
    /// Radio stations.
    Radio,
    /// Podcasts.
    Podcasts,
    /// A public archive.
    Archive,
    /// What azmusic has saved on this computer from the other sources.
    Saved,
    /// A program installed beside azmusic, whatever it plays.
    AddOn,
}

/// Some of a section of the user's library: how it begins, or a later part.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LibraryPart {
    /// What is in it, in the order of the service.
    pub items: Vec<Item>,
    /// What to hand back to the provider for what follows. `None` when
    /// this is the end. It means nothing to anyone else and stops working
    /// when the program ends.
    pub more: Option<String>,
}

/// A part of the user's library.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibrarySection {
    /// Saved and created playlists.
    Playlists,
    /// Saved tracks.
    Tracks,
    /// Saved albums.
    Albums,
    /// Followed artists.
    Artists,
    /// Liked tracks.
    Liked,
    /// Recently played.
    History,
    /// Saved podcasts. A provider lists it with
    /// [`Capability::Podcasts`].
    Podcasts,
    /// The songs the user uploaded to the service. A provider lists it
    /// with [`Capability::Uploads`].
    Uploads,
}

impl LibrarySection {
    /// Every part there is, in the order the window shows them in when
    /// a provider names no order of its own.
    pub const ALL: [Self; 8] = [
        Self::Playlists,
        Self::Tracks,
        Self::Albums,
        Self::Artists,
        Self::Liked,
        Self::History,
        Self::Podcasts,
        Self::Uploads,
    ];
}

/// Who may see a playlist.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaylistPrivacy {
    /// Its owner alone.
    #[default]
    Private,
    /// Anyone who is given its address.
    Unlisted,
    /// Anyone.
    Public,
}

/// What a playlist is made with.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewPlaylist {
    /// Its title.
    pub title: String,
    /// What it says about itself. May be empty.
    pub description: String,
    /// Who may see it.
    pub privacy: PlaylistPrivacy,
    /// The tracks it starts with, in order. May be empty.
    pub tracks: Vec<TrackId>,
}

/// What one of a service's web addresses points at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LinkTarget {
    /// One track.
    Track(TrackId),
    /// An album.
    Album(AlbumId),
    /// An artist.
    Artist(ArtistId),
    /// A playlist.
    Playlist(PlaylistId),
    /// A podcast: the show's page.
    Podcast(PodcastId),
}

/// One music service.
///
/// Implementations must be cheap to share: the core holds each provider in an
/// `Arc` and calls it from several tasks at once.
#[async_trait]
pub trait Provider: Send + Sync {
    /// The provider's stable id. It prefixes every item id it produces.
    fn id(&self) -> &ProviderId;

    /// Name shown to users, such as `YouTube Music`.
    fn display_name(&self) -> &str;

    /// What sort of source this is, for the picture beside its name.
    /// Answered without asking anything.
    fn kind(&self) -> SourceKind {
        SourceKind::Service
    }

    /// The optional features this provider supports.
    fn capabilities(&self) -> Capabilities;

    /// What one of the service's own web addresses points at, worked out
    /// from the address alone. `None` for an address that is not this
    /// service's or that names nothing the provider knows how to open.
    ///
    /// Addresses come from links other programs hand over, so treat `url`
    /// as untrusted.
    fn link_target(&self, _url: &str) -> Option<LinkTarget> {
        None
    }

    /// What the provider needs from the computer that azmusic does not
    /// bring along, and whether each is there: its stream resolver's
    /// program, say. Answered without asking the service anything.
    /// Nothing, unless the provider says otherwise.
    async fn requirements(&self) -> Vec<Requirement> {
        Vec::new()
    }

    /// What the user is to read and agree to before this source is
    /// switched on at all: a risk it carries that they should hear of
    /// first. Whole sentences in the provider's own words. The core keeps
    /// the source off, and asks it nothing, until the user has agreed to
    /// these very words; a provider that changes them is agreed to
    /// afresh. `None`, the default, for a source that needs no such
    /// thing.
    fn notice(&self) -> Option<String> {
        None
    }

    /// The web address of a track's own page at the service, for a link
    /// someone else can open. Worked out from the id alone. `None` when
    /// the service has no such pages.
    fn track_url(&self, _track: &TrackId) -> Option<String> {
        None
    }

    /// Makes a track playable. This is the one thing every provider must do.
    async fn playback(&self, track: &TrackId, options: &ResolveOptions) -> Result<Playback>;

    /// Saves a track's audio as a file, and its cover when one can be
    /// had, so that it plays later with no network. `target` says where
    /// and under which name: see [`SaveTarget`] for what a provider may
    /// write and what it must leave behind. `options` are as for
    /// [`Self::playback`]; the quality is the one to save at.
    ///
    /// This is asked for one track at a time and may take minutes. A
    /// provider that runs a program for it ends that program when the
    /// future is dropped.
    async fn save(
        &self,
        _track: &Track,
        _target: &SaveTarget,
        _options: &ResolveOptions,
    ) -> Result<SavedFile> {
        Err(ProviderError::Unsupported(Capability::Saving))
    }

    /// What the user is to be told before this provider saves a track
    /// for the first time, in a sentence or two: that saving asks the
    /// service as their account whatever else they chose, say. Whoever
    /// keeps the saved music shows it once and saves nothing from this
    /// provider until the user has agreed. `None`, unless the provider
    /// says otherwise, means there is nothing to agree to.
    fn save_notice(&self) -> Option<String> {
        None
    }

    /// What it means for the user to have audio asked for as their
    /// account ([`ResolveOptions::as_account`]), in a sentence or two:
    /// what is handed to whom, and what it is good for. The settings show
    /// it under the switch for that, with this source. `None`, unless the
    /// provider says otherwise, is for one that asks the same way
    /// whatever that says, and has no such switch. Answered without
    /// asking anything.
    ///
    /// The setting is one for all sources, so **only one source may have
    /// words for it**: who agrees to one's words would switch it on for
    /// the other as well. That one is YouTube Music, and an add-on is not
    /// asked.
    fn account_streams(&self) -> Option<String> {
        None
    }

    /// Who is signed in.
    async fn auth_state(&self) -> AuthState {
        AuthState::SignedOut
    }

    /// Signs in and stores the credentials for later sessions.
    async fn sign_in(&self, _credentials: Credentials) -> Result<Account> {
        Err(ProviderError::Unsupported(Capability::Auth))
    }

    /// Forgets the stored credentials.
    async fn sign_out(&self) -> Result<()> {
        Err(ProviderError::Unsupported(Capability::Auth))
    }

    /// The browsers on this computer the provider could read a sign-in
    /// out of ([`Credentials::Browser`]). Found out without opening any
    /// browser's store and without asking the service anything, so it
    /// can be asked whenever the sign-in window opens. None, unless the
    /// provider says otherwise.
    async fn sign_in_browsers(&self) -> Vec<Browser> {
        Vec::new()
    }

    /// Whether this provider plays from folders on this computer that
    /// the user names. Which folders is kept in the settings and told to
    /// the provider by whoever built it; this only says that there is
    /// such a list to keep. `false`, unless the provider says otherwise.
    fn plays_folders(&self) -> bool {
        false
    }

    /// The application this provider works in the name of, where its
    /// service wants one registered. Which id the user named is kept in
    /// the settings and told to the provider by whoever built it, as
    /// folders are; this only says that there is such an id to keep, and
    /// how to come by one. `None`, unless the provider says otherwise.
    fn application(&self) -> Option<Application> {
        None
    }

    /// The ways this provider can be signed in to, the one to offer
    /// first at the front. None, unless the provider says otherwise; a
    /// provider with [`Capability::Auth`] lists at least one.
    fn sign_in_methods(&self) -> Vec<SignInMethod> {
        Vec::new()
    }

    /// Begins a sign-in that the user finishes in a web browser
    /// ([`SignInMethod::Link`]) and says where. Signing in with
    /// [`Credentials::Link`] then waits for them. Beginning another
    /// sign-in, of either kind, gives up on the one before.
    async fn sign_in_link(&self) -> Result<LinkSignIn> {
        Err(ProviderError::Unsupported(Capability::Auth))
    }

    /// Begins a sign-in whose page ends at an address the user copies
    /// back ([`SignInMethod::PastedLink`]) and says the page to open,
    /// always `https`. Signing in with [`Credentials::Address`] then
    /// finishes it. Apart from [`Provider::sign_in_link`], because a
    /// provider may offer both and the two begin differently.
    async fn sign_in_page(&self) -> Result<String> {
        Err(ProviderError::Unsupported(Capability::Auth))
    }

    /// The home page.
    async fn home(&self) -> Result<Page> {
        Err(ProviderError::Unsupported(Capability::Home))
    }

    /// The explore page: new releases and what is popular, the same for
    /// every listener.
    async fn explore(&self) -> Result<Page> {
        Err(ProviderError::Unsupported(Capability::Explore))
    }

    /// The moods and genres the service sorts playlists under, in the
    /// groups it shows them in: a page whose shelves hold nothing but
    /// [`Item::Category`], each of which [`Self::category`] opens.
    async fn moods(&self) -> Result<Page> {
        Err(ProviderError::Unsupported(Capability::Moods))
    }

    /// One mood or genre: its name for a title, and shelves of playlists.
    async fn category(&self, _id: &CategoryId) -> Result<Page> {
        Err(ProviderError::Unsupported(Capability::Moods))
    }

    /// Searches the catalogue.
    async fn search(&self, _query: &SearchQuery) -> Result<SearchResults> {
        Err(ProviderError::Unsupported(Capability::Search))
    }

    /// Searches to offer for a partly typed one, the likeliest first.
    /// `prefix` is what has been typed so far, as it was typed; for
    /// nothing but spaces the answer is no suggestions, and nothing is
    /// asked of the service.
    async fn search_suggestions(&self, _prefix: &str) -> Result<Vec<SearchSuggestion>> {
        Err(ProviderError::Unsupported(Capability::SearchSuggestions))
    }

    /// One track's metadata.
    async fn track(&self, _id: &TrackId) -> Result<Track> {
        Err(ProviderError::Unsupported(Capability::TrackInfo))
    }

    /// An album and its tracks.
    async fn album(&self, _id: &AlbumId) -> Result<(Album, Vec<Track>)> {
        Err(ProviderError::Unsupported(Capability::Catalog))
    }

    /// An artist and the shelves on their page.
    async fn artist(&self, _id: &ArtistId) -> Result<(Artist, Page)> {
        Err(ProviderError::Unsupported(Capability::Catalog))
    }

    /// A playlist and its tracks.
    async fn playlist(&self, _id: &PlaylistId) -> Result<(Playlist, Vec<Track>)> {
        Err(ProviderError::Unsupported(Capability::Catalog))
    }

    /// One section of the signed-in user's library. One that goes on for
    /// very long may end early here, and then goes on in
    /// [`library_part`](Self::library_part).
    async fn library(&self, _section: LibrarySection) -> Result<Vec<Item>> {
        Err(ProviderError::Unsupported(Capability::Library))
    }

    /// The same in parts, for a list that takes too many requests to be
    /// read at once: how the section begins when `more` is `None`, and
    /// otherwise what follows an earlier answer, whose
    /// [`LibraryPart::more`] is handed back here.
    ///
    /// A provider that gives the whole of a section in `library` has
    /// nothing to do here. That is also how an add-on is asked: it hears
    /// of `library` alone.
    async fn library_part(
        &self,
        section: LibrarySection,
        more: Option<&str>,
    ) -> Result<LibraryPart> {
        match more {
            None => Ok(LibraryPart {
                items: self.library(section).await?,
                more: None,
            }),
            Some(_) => Err(ProviderError::NotFound(
                "the rest of that part of the library".into(),
            )),
        }
    }

    /// Likes, dislikes, or clears the rating of a track.
    async fn rate(&self, _track: &TrackId, _status: LikeStatus) -> Result<()> {
        Err(ProviderError::Unsupported(Capability::Rating))
    }

    /// Adds tracks to the end of a playlist.
    async fn playlist_add(&self, _playlist: &PlaylistId, _tracks: &[TrackId]) -> Result<()> {
        Err(ProviderError::Unsupported(Capability::PlaylistEditing))
    }

    /// Removes tracks from a playlist.
    async fn playlist_remove(&self, _playlist: &PlaylistId, _tracks: &[TrackId]) -> Result<()> {
        Err(ProviderError::Unsupported(Capability::PlaylistEditing))
    }

    /// Makes a playlist in the signed-in user's library and says what it
    /// became: its id above all, by which it can be opened and added to
    /// from then on. A title the service would not take is refused in
    /// words, before anything is sent.
    async fn playlist_create(&self, _new: &NewPlaylist) -> Result<Playlist> {
        Err(ProviderError::Unsupported(Capability::PlaylistEditing))
    }

    /// Gives a playlist of the user's own another title, another
    /// description, or both. `None` leaves one as it is.
    async fn playlist_edit(
        &self,
        _playlist: &PlaylistId,
        _title: Option<&str>,
        _description: Option<&str>,
    ) -> Result<()> {
        Err(ProviderError::Unsupported(Capability::PlaylistEditing))
    }

    /// Deletes a playlist of the user's own. It cannot be brought back.
    async fn playlist_delete(&self, _playlist: &PlaylistId) -> Result<()> {
        Err(ProviderError::Unsupported(Capability::PlaylistEditing))
    }

    /// Tells the service that the signed-in user has started playing a
    /// track, so that their history and what the service suggests follow.
    /// The core calls this once for each time a track starts, and only
    /// while the user has not switched it off.
    async fn report_played(&self, _track: &TrackId) -> Result<()> {
        Err(ProviderError::Unsupported(Capability::PlayReporting))
    }

    /// Lyrics the service itself has for a track. `Ok(None)` means it has
    /// none; lyrics plugins may still find some elsewhere.
    async fn lyrics(&self, _track: &TrackId) -> Result<Option<Lyrics>> {
        Err(ProviderError::Unsupported(Capability::Lyrics))
    }

    /// Some of what listeners wrote under a track: the first comments
    /// when `more` is `None`, and otherwise the ones after an earlier
    /// answer, whose [`Comments::more`] is handed back here. A track with
    /// no comments, or with comments switched off, is an empty answer.
    async fn comments(&self, _track: &TrackId, _more: Option<&str>) -> Result<Comments> {
        Err(ProviderError::Unsupported(Capability::Comments))
    }

    /// A podcast and its episodes, newest first unless the service orders
    /// them otherwise. A long show may come back cut short.
    async fn podcast(&self, _id: &PodcastId) -> Result<(Podcast, Vec<Episode>)> {
        Err(ProviderError::Unsupported(Capability::Podcasts))
    }

    /// Tracks to keep playing after `seed`, most relevant first.
    async fn radio(&self, _seed: &TrackId) -> Result<Vec<Track>> {
        Err(ProviderError::Unsupported(Capability::Radio))
    }

    /// What signing in to a server ([`SignInMethod::Server`]) takes
    /// beside its address, and whether the password itself is kept.
    /// Answered without asking anything. Unless the provider says
    /// otherwise: a user name, a password that may be empty, and a token
    /// kept in the password's place.
    fn server_sign_in(&self) -> ServerSignIn {
        ServerSignIn::default()
    }

    /// Looks for what there is to sign in to ([`SignInMethod::Pick`])
    /// and lists it, each to be given back as [`Credentials::Choice`].
    ///
    /// A look may be a search of the user's network, so this is called
    /// when the user opens the window to sign in or asks it to look
    /// again, and at no other time: not as azmusic starts, not on a
    /// timer, and not of a source that is off. Nothing found is an
    /// empty list, which is also the answer unless the provider says
    /// otherwise.
    async fn sign_in_choices(&self) -> Result<Vec<SignInChoice>> {
        Ok(Vec::new())
    }

    /// The parts its library has, in the order to show them in; the
    /// window opens the library on the first. A part that is listed is
    /// still shown only where [`Self::capabilities`] covers it. None
    /// means there is no library to show. Unless the provider says
    /// otherwise, every part there is ([`LibrarySection::ALL`]), which
    /// leaves it to the capabilities.
    fn library_sections(&self) -> Vec<LibrarySection> {
        LibrarySection::ALL.to_vec()
    }

    /// What this provider's [`Item::Category`] rows are, in a word or
    /// two for a heading: `Folders` for one whose categories are a
    /// server's folders. Plain text, a few dozen characters at most.
    /// `None`, unless the provider says otherwise, for the moods and
    /// genres of a music service, which the window has its own words
    /// for.
    fn categories_name(&self) -> Option<String> {
        None
    }

    /// Follows a podcast, or stops following it
    /// ([`Capability::Subscriptions`]). From then on the provider says
    /// so wherever it lists the show (`Podcast::subscribed`), and a
    /// library with podcasts lists the ones that are followed. Following
    /// one that is followed already, or letting go of one that is not,
    /// is no error.
    async fn set_subscribed(&self, _podcast: &PodcastId, _on: bool) -> Result<()> {
        Err(ProviderError::Unsupported(Capability::Subscriptions))
    }

    /// Where in a track the listener left off, for playback to go on
    /// from ([`Capability::Positions`]). `None` for a track they have
    /// not begun or have heard to its end. Asked once each time such a
    /// track is loaded, so it is answered from what the provider keeps,
    /// quickly.
    async fn resume_at(&self, _track: &TrackId) -> Result<Option<std::time::Duration>> {
        Err(ProviderError::Unsupported(Capability::Positions))
    }

    /// Notes how far into a track the listener got
    /// ([`Capability::Positions`]): every quarter of a minute at most
    /// while it plays, when playback leaves it, and when it has played
    /// to its end, after which [`Self::resume_at`] has nothing for it.
    async fn note_position(&self, _track: &TrackId, _heard: Listened) -> Result<()> {
        Err(ProviderError::Unsupported(Capability::Positions))
    }

    /// Follows the shows in a list another podcast program wrote, which
    /// is an OPML file's contents ([`Capability::SubscriptionImport`]).
    /// The list is a stranger's document. Nothing need be asked of the
    /// shows' servers for it.
    async fn import_subscriptions(&self, _list: &[u8]) -> Result<Imported> {
        Err(ProviderError::Unsupported(Capability::SubscriptionImport))
    }

    /// What the search field says while it is empty and this source is
    /// on show, where the source takes something other than words to
    /// look for: an address, say. One plain sentence. `None`, unless the
    /// provider says otherwise.
    fn search_hint(&self) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::FakeProvider;

    #[test]
    fn a_provider_that_says_nothing_is_a_server_with_accounts_and_every_part() {
        let provider = FakeProvider::new();
        assert_eq!(
            provider.server_sign_in(),
            ServerSignIn {
                user: Needed::Required,
                password: Needed::Optional,
                password_kept: false,
            }
        );
        assert_eq!(provider.library_sections(), LibrarySection::ALL);
        assert_eq!(provider.categories_name(), None);
        assert_eq!(provider.kind(), SourceKind::Service);
    }

    #[tokio::test]
    async fn a_provider_that_does_not_look_finds_nothing_and_takes_no_choice() {
        let provider = FakeProvider::new();
        assert_eq!(provider.sign_in_choices().await, Ok(Vec::new()));
        assert!(!provider.sign_in_methods().contains(&SignInMethod::Pick));
        assert!(
            provider
                .sign_in(Credentials::Choice("anything".into()))
                .await
                .is_err()
        );
        assert_eq!(provider.auth_state().await, AuthState::SignedOut);
    }

    #[test]
    fn a_choice_is_no_secret_and_a_password_still_is() {
        let choice = Credentials::Choice("uuid:1".into());
        assert_eq!(format!("{choice:?}"), "Credentials::Choice(\"uuid:1\")");
        let server = Credentials::Server {
            address: "192.168.1.20".into(),
            username: String::new(),
            password: "hunter2".into(),
        };
        assert!(!format!("{server:?}").contains("hunter2"));
    }
}
