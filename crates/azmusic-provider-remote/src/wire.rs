// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! What is said over the link: lines of JSON, one message a line.
//!
//! Decision record 14 is the description; this is its spelling. A message
//! is an object, and which message it is shows by the keys it has:
//!
//! | azmusic to the add-on            | the add-on to azmusic             |
//! |----------------------------------|-----------------------------------|
//! | `{"id", "call", "args"}`         | `{"hello": {…}}`                  |
//! | `{"cancel": 7}`                  | `{"changed": {…}}`                |
//! | `{"answer": 3, "ok" or "err"}`   | `{"ask": 3, "secret": {…}}`       |
//! |                                  | `{"id": 7, "ok" or "err"}`        |
//!
//! Nothing here prints what a message carries: a call can hold a password
//! and an answer a secret, so `Debug` names the message and its number
//! and nothing else.

use std::fmt;

use azmusic_model::{
    AlbumId, ArtistId, CategoryId, LikeStatus, PlaylistId, PodcastId, SearchQuery, Track, TrackId,
};
use azmusic_provider::{
    Capabilities, Capability, Credentials, LibrarySection, Listened, Needed, NewPlaylist,
    ProviderError, ResolveOptions, SaveTarget, ServerSignIn, SignInMethod,
};
use serde::de::IntoDeserializer;
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use serde_json::value::RawValue;

/// The version of the link this crate speaks: `protocol` in an add-on's
/// `source.toml`, and what [`PROTOCOL_VARIABLE`] is set to.
pub const PROTOCOL: u32 = 1;

/// The environment variable azmusic starts an add-on's program with. Its
/// value is the version of the link azmusic speaks.
pub const PROTOCOL_VARIABLE: &str = "AZMUSIC_SOURCE_PROTOCOL";

/// The longest line either end may send, the line's end included, in
/// bytes. Whoever reads a longer one gives up on the link.
///
/// azmusic holds a line it reads about twice over for a moment and no
/// more: as the bytes that came, and as the text of what an answer
/// carries, which is read straight into what the method answers and
/// never by way of a tree of JSON values, several times the size.
pub const LINE_LIMIT: usize = 16 * 1024 * 1024;

/// The longest secret azmusic keeps for an add-on, in bytes. A sign-in
/// is a token or a few of them; one longer than this is refused, by the
/// add-on's end before it is sent and by azmusic's when it arrives.
pub const SECRET_LIMIT: usize = 64 * 1024;

/// One method of the provider interface, asked for over the link. It is
/// named after the method and its arguments are the method's own.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "call", content = "args", rename_all = "snake_case")]
pub enum Call {
    /// Answered with a `StreamDescriptor`, never with a player.
    Playback {
        track: TrackId,
        options: ResolveOptions,
    },
    Save {
        track: Box<Track>,
        target: SaveTarget,
        options: ResolveOptions,
    },
    AuthState {},
    SignIn {
        credentials: Credentials,
    },
    SignOut {},
    SignInLink {},
    /// Answered with the page's address.
    SignInPage {},
    Requirements {},
    Home {},
    Explore {},
    Moods {},
    Category {
        id: CategoryId,
    },
    Search {
        query: SearchQuery,
    },
    SearchSuggestions {
        prefix: String,
    },
    Track {
        id: TrackId,
    },
    Album {
        id: AlbumId,
    },
    Artist {
        id: ArtistId,
    },
    Playlist {
        id: PlaylistId,
    },
    Library {
        section: LibrarySection,
    },
    Rate {
        track: TrackId,
        status: LikeStatus,
    },
    PlaylistAdd {
        playlist: PlaylistId,
        tracks: Vec<TrackId>,
    },
    PlaylistRemove {
        playlist: PlaylistId,
        tracks: Vec<TrackId>,
    },
    PlaylistCreate {
        new: NewPlaylist,
    },
    PlaylistEdit {
        playlist: PlaylistId,
        title: Option<String>,
        description: Option<String>,
    },
    PlaylistDelete {
        playlist: PlaylistId,
    },
    ReportPlayed {
        track: TrackId,
    },
    Lyrics {
        track: TrackId,
    },
    Comments {
        track: TrackId,
        more: Option<String>,
    },
    Podcast {
        id: PodcastId,
    },
    Radio {
        seed: TrackId,
    },
    /// Answered with what there is to pick from. A look may search the
    /// user's network: azmusic sends this when the user asks, only.
    SignInChoices {},
    SetSubscribed {
        podcast: PodcastId,
        on: bool,
    },
    /// Answered with how far in to go on from, or `null`.
    ResumeAt {
        track: TrackId,
    },
    NotePosition {
        track: TrackId,
        heard: Listened,
    },
    /// The bytes of the list, as they are in its file, written on the
    /// link as one text in base64: as a list of numbers they would be
    /// four times as long, and a value each to whoever reads the line.
    ImportSubscriptions {
        #[serde(with = "in_base64")]
        list: Vec<u8>,
    },
}

/// Bytes as one text in base64, the ordinary kind with its padding.
mod in_base64 {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use serde::de::Error;
    use serde::{Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(bytes: &[u8], to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(&STANDARD.encode(bytes))
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(from)?;
        STANDARD
            .decode(text.as_bytes())
            .map_err(|_| D::Error::custom("bytes that are not written in base64"))
    }
}

impl Call {
    /// The method's name, as it is written on the link. This much of a
    /// call may be logged.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Playback { .. } => "playback",
            Self::Save { .. } => "save",
            Self::AuthState {} => "auth_state",
            Self::SignIn { .. } => "sign_in",
            Self::SignOut {} => "sign_out",
            Self::SignInLink {} => "sign_in_link",
            Self::SignInPage {} => "sign_in_page",
            Self::Requirements {} => "requirements",
            Self::Home {} => "home",
            Self::Explore {} => "explore",
            Self::Moods {} => "moods",
            Self::Category { .. } => "category",
            Self::Search { .. } => "search",
            Self::SearchSuggestions { .. } => "search_suggestions",
            Self::Track { .. } => "track",
            Self::Album { .. } => "album",
            Self::Artist { .. } => "artist",
            Self::Playlist { .. } => "playlist",
            Self::Library { .. } => "library",
            Self::Rate { .. } => "rate",
            Self::PlaylistAdd { .. } => "playlist_add",
            Self::PlaylistRemove { .. } => "playlist_remove",
            Self::PlaylistCreate { .. } => "playlist_create",
            Self::PlaylistEdit { .. } => "playlist_edit",
            Self::PlaylistDelete { .. } => "playlist_delete",
            Self::ReportPlayed { .. } => "report_played",
            Self::Lyrics { .. } => "lyrics",
            Self::Comments { .. } => "comments",
            Self::Podcast { .. } => "podcast",
            Self::Radio { .. } => "radio",
            Self::SignInChoices {} => "sign_in_choices",
            Self::SetSubscribed { .. } => "set_subscribed",
            Self::ResumeAt { .. } => "resume_at",
            Self::NotePosition { .. } => "note_position",
            Self::ImportSubscriptions { .. } => "import_subscriptions",
        }
    }
}

impl fmt::Debug for Call {
    /// The method's name and none of its arguments.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Call({})", self.name())
    }
}

/// What a provider answers without waiting, as an add-on says it in
/// `hello` and `changed`, and as its `source.toml` says it before the
/// program has run.
///
/// Read with some patience: a capability, a way to sign in or a kind of
/// link that this azmusic has not heard of is passed over, so that an
/// add-on built for a newer one still loads.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "RawDescription")]
pub struct Description {
    /// The optional features the provider has.
    pub capabilities: Capabilities,
    /// The ways it is signed in to, the one to offer first at the front.
    pub sign_in_methods: Vec<SignInMethod>,
    /// What the user is told before the first save, if anything.
    pub save_notice: Option<String>,
    /// The address of a track's own page, with `{id}` where the track's
    /// id goes. Always `https`.
    pub track_url: Option<String>,
    /// The addresses of the service's own pages.
    pub links: Vec<LinkPattern>,
    /// What signing in to a server takes beside its address, and what
    /// becomes of the password. Where it does not say: a user name, a
    /// password that may be empty, and nothing of the password kept.
    pub server_sign_in: ServerSignIn,
    /// The parts its library has, in the order to show them in. `None`
    /// where it does not say, which is every part there is, as far as
    /// the capabilities cover them.
    pub library_sections: Option<Vec<LibrarySection>>,
    /// What its categories are, in a word or two: `Folders`. `None` for
    /// moods and genres.
    pub categories_name: Option<String>,
    /// What the search field says while it is empty, if the source has
    /// something to say there.
    pub search_hint: Option<String>,
}

/// One kind of address of a service's own pages: on this host, with a
/// path that starts so, and what follows the path is the id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkPattern {
    /// The host, in lowercase, such as `tidal.com`.
    pub host: String,
    /// How the path starts, such as `/browse/track/`.
    pub path: String,
    /// What such an address points at.
    pub kind: LinkKind,
}

/// What an address of a [`LinkPattern`] points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkKind {
    /// One track.
    Track,
    /// An album.
    Album,
    /// An artist.
    Artist,
    /// A playlist.
    Playlist,
}

/// A [`Description`] as it arrives, before what is not known is dropped.
#[derive(Deserialize)]
struct RawDescription {
    #[serde(default)]
    capabilities: Vec<String>,
    #[serde(default)]
    sign_in_methods: Vec<String>,
    #[serde(default)]
    save_notice: Option<String>,
    #[serde(default)]
    track_url: Option<String>,
    #[serde(default)]
    links: Vec<RawLink>,
    #[serde(default)]
    server_sign_in: Option<RawServerSignIn>,
    #[serde(default)]
    library_sections: Option<Vec<String>>,
    #[serde(default)]
    categories_name: Option<String>,
    #[serde(default)]
    search_hint: Option<String>,
}

/// A [`ServerSignIn`] as it arrives. What is left out, or is said in a
/// word this azmusic has not heard of, is as [`ServerSignIn::default`]
/// has it.
#[derive(Deserialize)]
struct RawServerSignIn {
    #[serde(default)]
    user: Option<String>,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    password_kept: Option<bool>,
}

impl From<RawServerSignIn> for ServerSignIn {
    fn from(raw: RawServerSignIn) -> Self {
        let unsaid = Self::default();
        let needed = |said: Option<String>, unsaid: Needed| {
            said.and_then(|name| known::<Needed>(&name))
                .unwrap_or(unsaid)
        };
        Self {
            user: needed(raw.user, unsaid.user),
            password: needed(raw.password, unsaid.password),
            password_kept: raw.password_kept.unwrap_or(unsaid.password_kept),
        }
    }
}

#[derive(Deserialize)]
struct RawLink {
    host: String,
    path: String,
    kind: String,
}

/// One of an enum's names, or `None` for a name it does not have.
fn known<'de, T: Deserialize<'de>>(name: &str) -> Option<T> {
    let name: serde::de::value::StrDeserializer<'_, serde::de::value::Error> =
        name.into_deserializer();
    T::deserialize(name).ok()
}

impl From<RawDescription> for Description {
    fn from(raw: RawDescription) -> Self {
        Self {
            capabilities: raw
                .capabilities
                .iter()
                .filter_map(|name| known::<Capability>(name))
                .collect(),
            sign_in_methods: raw
                .sign_in_methods
                .iter()
                .filter_map(|name| known(name))
                .collect(),
            save_notice: raw.save_notice,
            track_url: raw.track_url,
            links: raw
                .links
                .into_iter()
                .filter_map(|link| {
                    Some(LinkPattern {
                        kind: known(&link.kind)?,
                        host: link.host,
                        path: link.path,
                    })
                })
                .collect(),
            server_sign_in: raw.server_sign_in.map(Into::into).unwrap_or_default(),
            library_sections: raw
                .library_sections
                .map(|names| names.iter().filter_map(|name| known(name)).collect()),
            categories_name: raw.categories_name,
            search_hint: raw.search_hint,
        }
    }
}

/// What an add-on asks about the one secret azmusic keeps for it:
/// `{"get": null}`, `{"set": "…"}` or `{"delete": null}`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretAsk {
    /// What is kept. Answered with the secret, or `null` for none.
    Get(()),
    /// Keep this, in place of what was kept. No longer than
    /// [`SECRET_LIMIT`].
    Set(String),
    /// Forget what is kept.
    Delete(()),
}

impl fmt::Debug for SecretAsk {
    /// Never prints the secret.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Get(()) => "SecretAsk::Get",
            Self::Set(_) => "SecretAsk::Set(<redacted>)",
            Self::Delete(()) => "SecretAsk::Delete",
        })
    }
}

/// A message from azmusic to an add-on.
#[derive(Clone, PartialEq, Deserialize)]
#[serde(try_from = "RawToAddOn")]
pub enum ToAddOn {
    /// `{"id": 7, "call": "search", "args": {…}}`: one method of the
    /// provider interface.
    Call {
        /// The number the answer carries.
        id: u64,
        /// The method and its arguments.
        call: Call,
    },
    /// `{"cancel": 7}`: the answer to that call is no longer wanted.
    Cancel {
        /// The call's number.
        cancel: u64,
    },
    /// `{"answer": 3, "ok": …}` or `{"answer": 3, "err": "…"}`: the
    /// answer to something the add-on asked.
    Answer {
        /// The number of what was asked.
        answer: u64,
        /// The secret that is kept, where that was asked and there is
        /// one; or why not, in words for the user.
        result: Result<Option<String>, String>,
    },
}

/// A message from an add-on to azmusic.
#[derive(Clone, PartialEq, Deserialize)]
#[serde(try_from = "RawToAzmusic")]
pub enum ToAzmusic {
    /// `{"hello": {…}}`: what the provider is. Once, first.
    Hello(Description),
    /// `{"changed": {…}}`: the same, whenever any of it changes.
    Changed(Description),
    /// `{"ask": 3, "secret": {…}}`: about the secret azmusic keeps.
    Ask {
        /// The number the answer carries.
        ask: u64,
        /// What is asked.
        secret: SecretAsk,
    },
    /// `{"id": 7, "ok": …}` or `{"id": 7, "err": …}`: the answer to a
    /// call.
    Answer {
        /// The call's number.
        id: u64,
        /// What the method answered, as serde writes it.
        result: Result<Value, ProviderError>,
    },
}

/// A message from an add-on as azmusic's end reads it: [`ToAzmusic`],
/// but for an answer, whose payload stays the text it came as until
/// whoever asked reads it as what the method answers.
#[derive(Clone)]
pub(crate) enum FromAddOn {
    /// `{"hello": {…}}`.
    Hello(Description),
    /// `{"changed": {…}}`.
    Changed(Description),
    /// `{"ask": 3, "secret": {…}}`.
    Ask { ask: u64, secret: SecretAsk },
    /// `{"id": 7, "ok": …}` or `{"id": 7, "err": …}`.
    Answer {
        id: u64,
        result: Result<Box<RawValue>, ProviderError>,
    },
}

impl fmt::Debug for FromAddOn {
    /// Which message, and nothing it carries.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Hello(_) => f.write_str("FromAddOn::Hello"),
            Self::Changed(_) => f.write_str("FromAddOn::Changed"),
            Self::Ask { ask, secret } => write!(f, "FromAddOn::Ask({ask}, {secret:?})"),
            Self::Answer { id, result } => {
                let how = if result.is_ok() { "ok" } else { "err" };
                write!(f, "FromAddOn::Answer({id}, {how})")
            }
        }
    }
}

impl fmt::Debug for ToAddOn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Call { id, call } => write!(f, "ToAddOn::Call({id}, {})", call.name()),
            Self::Cancel { cancel } => write!(f, "ToAddOn::Cancel({cancel})"),
            Self::Answer { answer, result } => {
                let how = if result.is_ok() { "ok" } else { "err" };
                write!(f, "ToAddOn::Answer({answer}, {how})")
            }
        }
    }
}

impl fmt::Debug for ToAzmusic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Hello(_) => f.write_str("ToAzmusic::Hello"),
            Self::Changed(_) => f.write_str("ToAzmusic::Changed"),
            Self::Ask { ask, secret } => write!(f, "ToAzmusic::Ask({ask}, {secret:?})"),
            Self::Answer { id, result } => {
                let how = if result.is_ok() { "ok" } else { "err" };
                write!(f, "ToAzmusic::Answer({id}, {how})")
            }
        }
    }
}

/// A call as it is written: its number beside the method and arguments.
#[derive(Serialize)]
struct CallOut<'a> {
    id: u64,
    #[serde(flatten)]
    call: &'a Call,
}

/// A map of the entries given.
fn map_of<S: Serializer>(
    serializer: S,
    number: (&str, u64),
    rest: (&str, &impl Serialize),
) -> Result<S::Ok, S::Error> {
    let mut map = serializer.serialize_map(Some(2))?;
    map.serialize_entry(number.0, &number.1)?;
    map.serialize_entry(rest.0, rest.1)?;
    map.end()
}

impl Serialize for ToAddOn {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Call { id, call } => CallOut { id: *id, call }.serialize(serializer),
            Self::Cancel { cancel } => {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_entry("cancel", cancel)?;
                map.end()
            }
            Self::Answer { answer, result } => match result {
                Ok(secret) => map_of(serializer, ("answer", *answer), ("ok", secret)),
                Err(why) => map_of(serializer, ("answer", *answer), ("err", why)),
            },
        }
    }
}

impl Serialize for ToAzmusic {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Hello(description) => {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_entry("hello", description)?;
                map.end()
            }
            Self::Changed(description) => {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_entry("changed", description)?;
                map.end()
            }
            Self::Ask { ask, secret } => map_of(serializer, ("ask", *ask), ("secret", secret)),
            Self::Answer { id, result } => match result {
                Ok(value) => map_of(serializer, ("id", *id), ("ok", value)),
                Err(error) => map_of(serializer, ("id", *id), ("err", error)),
            },
        }
    }
}

/// A value that is there even when it is `null`, which `Option` alone
/// would read as left out.
fn present<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(deserializer).map(Some)
}

/// The same, for a value that is kept as the text it came as.
fn present_as_text<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Box<RawValue>>, D::Error> {
    Box::<RawValue>::deserialize(deserializer).map(Some)
}

/// What a kept piece of a message says, read as what it should be.
fn read_text<T: serde::de::DeserializeOwned>(text: &RawValue) -> Option<T> {
    serde_json::from_str(text.get()).ok()
}

/// Every key a message to an add-on can have.
#[derive(Deserialize)]
struct RawToAddOn {
    id: Option<u64>,
    call: Option<String>,
    args: Option<Value>,
    cancel: Option<u64>,
    answer: Option<u64>,
    #[serde(default, deserialize_with = "present")]
    ok: Option<Value>,
    err: Option<Value>,
}

/// Every key a message to azmusic can have. What a key carries is kept
/// as the text it came as: a line may be long, and each part of it is
/// read once, as what it should be.
#[derive(Deserialize)]
struct RawToAzmusic {
    hello: Option<Box<RawValue>>,
    changed: Option<Box<RawValue>>,
    ask: Option<u64>,
    secret: Option<Box<RawValue>>,
    id: Option<u64>,
    #[serde(default, deserialize_with = "present_as_text")]
    ok: Option<Box<RawValue>>,
    err: Option<Box<RawValue>>,
}

/// A line that is no message this end understands, and as much of what it
/// was about as could still be read: enough to tell whoever waits for it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum Unread {
    /// Not a message at all.
    #[error("not a message of the link")]
    Noise,
    /// A call whose method is not known, or whose arguments are not the
    /// method's.
    #[error("call {id} is not one this end knows")]
    Call { id: u64, method: String },
    /// An answer to a call, in no shape an answer has.
    #[error("the answer to call {0} cannot be read")]
    Answer(u64),
    /// Something asked about the secret, in no shape that has.
    #[error("what was asked as {0} cannot be read")]
    Ask(u64),
    /// An answer about the secret, in no shape that has.
    #[error("the answer to what was asked as {0} cannot be read")]
    Answered(u64),
}

impl TryFrom<RawToAddOn> for ToAddOn {
    type Error = Unread;

    fn try_from(raw: RawToAddOn) -> Result<Self, Unread> {
        if let (Some(id), Some(method)) = (raw.id, raw.call) {
            // A method with no arguments may leave them out.
            let args = match raw.args {
                None | Some(Value::Null) => Value::Object(serde_json::Map::new()),
                Some(args) => args,
            };
            let mut whole = serde_json::Map::new();
            whole.insert("call".into(), Value::String(method.clone()));
            whole.insert("args".into(), args);
            return match serde_json::from_value(Value::Object(whole)) {
                Ok(call) => Ok(Self::Call { id, call }),
                Err(_) => Err(Unread::Call { id, method }),
            };
        }
        if let Some(cancel) = raw.cancel {
            return Ok(Self::Cancel { cancel });
        }
        if let Some(answer) = raw.answer {
            let result = match (raw.ok, raw.err) {
                (_, Some(Value::String(why))) => Err(why),
                (Some(Value::Null), None) => Ok(None),
                (Some(Value::String(secret)), None) => Ok(Some(secret)),
                _ => return Err(Unread::Answered(answer)),
            };
            return Ok(Self::Answer { answer, result });
        }
        Err(Unread::Noise)
    }
}

impl TryFrom<RawToAzmusic> for FromAddOn {
    type Error = Unread;

    fn try_from(raw: RawToAzmusic) -> Result<Self, Unread> {
        if let Some(hello) = raw.hello {
            return read_text(&hello).map(Self::Hello).ok_or(Unread::Noise);
        }
        if let Some(changed) = raw.changed {
            return read_text(&changed).map(Self::Changed).ok_or(Unread::Noise);
        }
        if let Some(ask) = raw.ask {
            return raw
                .secret
                .and_then(|secret| read_text(&secret))
                .map(|secret| Self::Ask { ask, secret })
                .ok_or(Unread::Ask(ask));
        }
        if let Some(id) = raw.id {
            let result = match (raw.ok, raw.err) {
                (_, Some(error)) => Err(read_text(&error).ok_or(Unread::Answer(id))?),
                (Some(value), None) => Ok(value),
                (None, None) => return Err(Unread::Answer(id)),
            };
            return Ok(Self::Answer { id, result });
        }
        Err(Unread::Noise)
    }
}

impl TryFrom<RawToAzmusic> for ToAzmusic {
    type Error = Unread;

    fn try_from(raw: RawToAzmusic) -> Result<Self, Unread> {
        Ok(match FromAddOn::try_from(raw)? {
            FromAddOn::Hello(description) => Self::Hello(description),
            FromAddOn::Changed(description) => Self::Changed(description),
            FromAddOn::Ask { ask, secret } => Self::Ask { ask, secret },
            FromAddOn::Answer { id, result } => Self::Answer {
                id,
                result: match result {
                    Ok(text) => Ok(read_text(&text).ok_or(Unread::Answer(id))?),
                    Err(error) => Err(error),
                },
            },
        })
    }
}

/// Reads one line as a message to an add-on.
pub(crate) fn read_for_add_on(line: &[u8]) -> Result<ToAddOn, Unread> {
    serde_json::from_slice::<RawToAddOn>(line)
        .map_err(|_| Unread::Noise)?
        .try_into()
}

/// Reads one line as a message to azmusic.
pub(crate) fn read_for_azmusic(line: &[u8]) -> Result<FromAddOn, Unread> {
    serde_json::from_slice::<RawToAzmusic>(line)
        .map_err(|_| Unread::Noise)?
        .try_into()
}

/// The answer to a call as it is written, for an add-on that has what
/// the method answered as text already and need not build it twice.
struct AnswerOut<'a> {
    id: u64,
    result: &'a Result<Box<RawValue>, ProviderError>,
}

impl Serialize for AnswerOut<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.result {
            Ok(value) => map_of(serializer, ("id", self.id), ("ok", value)),
            Err(error) => map_of(serializer, ("id", self.id), ("err", error)),
        }
    }
}

/// The line the answer to call `id` is sent as: what
/// [`ToAzmusic::Answer`] is written as. `None` for one longer than a
/// line may be.
pub(crate) fn answer_line(
    id: u64,
    result: &Result<Box<RawValue>, ProviderError>,
) -> Option<String> {
    line_of(&AnswerOut { id, result })
}

/// A message as the line it is sent as, without the line's end. `None`
/// for one that cannot be written or is longer than a line may be.
pub(crate) fn line_of(message: &impl Serialize) -> Option<String> {
    serde_json::to_string(message)
        .ok()
        .filter(|line| line.len() < LINE_LIMIT)
}

#[cfg(test)]
mod tests {
    use azmusic_provider::AudioQuality;
    use serde_json::json;

    use super::*;

    fn track() -> TrackId {
        "tidal:1".parse().expect("an id")
    }

    /// A line read as the message an add-on sent, whole.
    fn read_whole(line: &[u8]) -> Result<ToAzmusic, Unread> {
        serde_json::from_slice::<RawToAzmusic>(line)
            .map_err(|_| Unread::Noise)?
            .try_into()
    }

    #[test]
    fn a_call_is_written_as_the_record_has_it() {
        let call = ToAddOn::Call {
            id: 7,
            call: Call::Search {
                query: SearchQuery::new("a song"),
            },
        };
        assert_eq!(
            serde_json::to_value(&call).unwrap(),
            json!({"id": 7, "call": "search", "args": {"query": {"text": "a song", "filter": null}}})
        );
        let call = ToAddOn::Call {
            id: 8,
            call: Call::Home {},
        };
        assert_eq!(
            serde_json::to_value(&call).unwrap(),
            json!({"id": 8, "call": "home", "args": {}})
        );
    }

    #[test]
    fn what_is_told_of_a_place_is_written_in_plain_words() {
        let call = ToAddOn::Call {
            id: 9,
            call: Call::NotePosition {
                track: track(),
                heard: Listened::SoFar(std::time::Duration::from_secs(90)),
            },
        };
        assert_eq!(
            serde_json::to_value(&call).unwrap(),
            json!({"id": 9, "call": "note_position", "args": {
                "track": "tidal:1",
                "heard": {"so_far": {"secs": 90, "nanos": 0}},
            }})
        );
        let ended = Call::NotePosition {
            track: track(),
            heard: Listened::ToTheEnd,
        };
        assert_eq!(
            serde_json::to_value(&ended).unwrap()["args"]["heard"],
            json!("to_the_end")
        );
    }

    #[test]
    fn every_message_comes_back_as_it_was_sent() {
        let to_add_on = [
            ToAddOn::Call {
                id: 1,
                call: Call::Playback {
                    track: track(),
                    options: ResolveOptions {
                        quality: AudioQuality::High,
                        ..ResolveOptions::default()
                    },
                },
            },
            ToAddOn::Call {
                id: 2,
                call: Call::PlaylistEdit {
                    playlist: "tidal:p".parse().unwrap(),
                    title: Some("Road".into()),
                    description: None,
                },
            },
            ToAddOn::Call {
                id: 3,
                call: Call::SignIn {
                    credentials: Credentials::Address("https://a.example/?code=1".into()),
                },
            },
            ToAddOn::Call {
                id: 4,
                call: Call::SignIn {
                    credentials: Credentials::Choice("uuid:1".into()),
                },
            },
            ToAddOn::Call {
                id: 5,
                call: Call::SignInChoices {},
            },
            ToAddOn::Call {
                id: 9,
                call: Call::SetSubscribed {
                    podcast: "tidal:show".parse().unwrap(),
                    on: true,
                },
            },
            ToAddOn::Call {
                id: 10,
                call: Call::ResumeAt { track: track() },
            },
            ToAddOn::Call {
                id: 6,
                call: Call::NotePosition {
                    track: track(),
                    heard: Listened::LeftAt(std::time::Duration::from_secs(754)),
                },
            },
            ToAddOn::Call {
                id: 7,
                call: Call::NotePosition {
                    track: track(),
                    heard: Listened::ToTheEnd,
                },
            },
            ToAddOn::Call {
                id: 8,
                call: Call::ImportSubscriptions {
                    list: b"<opml/>".to_vec(),
                },
            },
            ToAddOn::Cancel { cancel: 7 },
            ToAddOn::Answer {
                answer: 3,
                result: Ok(None),
            },
            ToAddOn::Answer {
                answer: 4,
                result: Ok(Some("kept".into())),
            },
            ToAddOn::Answer {
                answer: 5,
                result: Err("the keyring is locked".into()),
            },
        ];
        for message in to_add_on {
            let line = line_of(&message).expect("it fits on a line");
            assert!(!line.contains('\n'), "{line}");
            assert_eq!(read_for_add_on(line.as_bytes()), Ok(message), "{line}");
        }

        // A list is one text, whatever its bytes, and nothing else is
        // taken for one.
        let list = ToAddOn::Call {
            id: 1,
            call: Call::ImportSubscriptions {
                list: vec![0, 159, 255, b'<', b'\n'],
            },
        };
        let line = line_of(&list).expect("it fits on a line");
        assert!(line.contains(r#""list":"AJ//PAo=""#), "{line}");
        assert_eq!(read_for_add_on(line.as_bytes()), Ok(list));
        for not_one in [r#"[60,111]"#, r#""not base64!""#, "7"] {
            let line =
                format!(r#"{{"id":1,"call":"import_subscriptions","args":{{"list":{not_one}}}}}"#);
            assert!(read_for_add_on(line.as_bytes()).is_err(), "{line}");
        }

        let description = Description {
            capabilities: Capabilities::none()
                .with(Capability::Search)
                .with(Capability::Library),
            sign_in_methods: vec![
                SignInMethod::PastedLink,
                SignInMethod::Link,
                SignInMethod::Pick,
            ],
            save_notice: Some("Saving asks as you.".into()),
            track_url: Some("https://tidal.com/browse/track/{id}".into()),
            links: vec![LinkPattern {
                host: "tidal.com".into(),
                path: "/browse/track/".into(),
                kind: LinkKind::Track,
            }],
            server_sign_in: ServerSignIn {
                user: Needed::Optional,
                password: Needed::Optional,
                password_kept: true,
            },
            library_sections: Some(vec![LibrarySection::Liked, LibrarySection::Albums]),
            categories_name: Some("Folders".into()),
            search_hint: Some("Paste an address".into()),
        };
        let to_azmusic = [
            ToAzmusic::Hello(description.clone()),
            ToAzmusic::Changed(Description::default()),
            ToAzmusic::Ask {
                ask: 3,
                secret: SecretAsk::Get(()),
            },
            ToAzmusic::Ask {
                ask: 4,
                secret: SecretAsk::Set("kept".into()),
            },
            ToAzmusic::Ask {
                ask: 5,
                secret: SecretAsk::Delete(()),
            },
            ToAzmusic::Answer {
                id: 7,
                result: Ok(Value::Null),
            },
            ToAzmusic::Answer {
                id: 8,
                result: Ok(json!([1, {"a": "b"}])),
            },
            ToAzmusic::Answer {
                id: 9,
                result: Err(ProviderError::NotFound("tidal:1".into())),
            },
            ToAzmusic::Answer {
                id: 10,
                result: Err(ProviderError::Unsupported(Capability::Lyrics)),
            },
        ];
        for message in to_azmusic {
            let line = line_of(&message).expect("it fits on a line");
            assert!(!line.contains('\n'), "{line}");
            assert_eq!(read_whole(line.as_bytes()), Ok(message), "{line}");
        }
    }

    #[test]
    fn the_records_own_examples_are_read() {
        assert_eq!(
            read_for_add_on(br#"{"cancel": 7}"#),
            Ok(ToAddOn::Cancel { cancel: 7 })
        );
        assert_eq!(
            read_for_add_on(br#"{"answer": 3, "err": "no"}"#),
            Ok(ToAddOn::Answer {
                answer: 3,
                result: Err("no".into())
            })
        );
        assert_eq!(
            read_whole(br#"{"ask": 3, "secret": {"get": null}}"#),
            Ok(ToAzmusic::Ask {
                ask: 3,
                secret: SecretAsk::Get(())
            })
        );
        assert_eq!(
            read_whole(br#"{"ask": 3, "secret": {"set": "s"}}"#),
            Ok(ToAzmusic::Ask {
                ask: 3,
                secret: SecretAsk::Set("s".into())
            })
        );
        assert_eq!(
            read_whole(br#"{"ask": 3, "secret": {"delete": null}}"#),
            Ok(ToAzmusic::Ask {
                ask: 3,
                secret: SecretAsk::Delete(())
            })
        );
        // A method with nothing to be told may leave the arguments out.
        assert_eq!(
            read_for_add_on(br#"{"id": 1, "call": "sign_out"}"#),
            Ok(ToAddOn::Call {
                id: 1,
                call: Call::SignOut {}
            })
        );
        assert_eq!(
            read_for_add_on(br#"{"id": 2, "call": "sign_in_choices"}"#),
            Ok(ToAddOn::Call {
                id: 2,
                call: Call::SignInChoices {}
            })
        );
        assert_eq!(
            read_for_add_on(
                br#"{"id": 3, "call": "sign_in", "args": {"credentials": {"Choice": "uuid:1"}}}"#
            ),
            Ok(ToAddOn::Call {
                id: 3,
                call: Call::SignIn {
                    credentials: Credentials::Choice("uuid:1".into())
                }
            })
        );
    }

    #[test]
    fn a_description_is_written_in_the_words_of_source_toml() {
        let description = Description {
            capabilities: Capabilities::none()
                .with(Capability::Search)
                .with(Capability::PlaylistEditing),
            sign_in_methods: vec![SignInMethod::PastedLink, SignInMethod::Link],
            save_notice: None,
            track_url: None,
            links: vec![LinkPattern {
                host: "tidal.com".into(),
                path: "/browse/album/".into(),
                kind: LinkKind::Album,
            }],
            server_sign_in: ServerSignIn::default(),
            library_sections: Some(vec![LibrarySection::Tracks, LibrarySection::Liked]),
            categories_name: None,
            search_hint: None,
        };
        assert_eq!(
            serde_json::to_value(&description).unwrap(),
            json!({
                "capabilities": ["search", "playlist_editing"],
                "sign_in_methods": ["pasted_link", "link"],
                "save_notice": null,
                "track_url": null,
                "links": [{"host": "tidal.com", "path": "/browse/album/", "kind": "album"}],
                "server_sign_in": {
                    "user": "required",
                    "password": "optional",
                    "password_kept": false,
                },
                "library_sections": ["tracks", "liked"],
                "categories_name": null,
                "search_hint": null,
            })
        );
    }

    #[test]
    fn what_a_newer_add_on_says_of_itself_is_read_as_far_as_it_is_known() {
        let read: Description = serde_json::from_value(json!({
            "capabilities": ["search", "teleporting"],
            "sign_in_methods": ["by_thought", "link", "pick"],
            "links": [
                {"host": "a.example", "path": "/t/", "kind": "track"},
                {"host": "a.example", "path": "/v/", "kind": "video"},
            ],
            "server_sign_in": {"user": "unused", "password": "sung", "fingerprint": true},
            "library_sections": ["liked", "dreamt", "albums"],
            "categories_name": "Folders",
            "something_new": true,
        }))
        .expect("it is read");
        assert_eq!(
            read,
            Description {
                capabilities: Capabilities::none().with(Capability::Search),
                sign_in_methods: vec![SignInMethod::Link, SignInMethod::Pick],
                save_notice: None,
                track_url: None,
                links: vec![LinkPattern {
                    host: "a.example".into(),
                    path: "/t/".into(),
                    kind: LinkKind::Track,
                }],
                // A word that is not known leaves that field as it is
                // when nothing is said.
                server_sign_in: ServerSignIn {
                    user: Needed::Unused,
                    password: Needed::Optional,
                    password_kept: false,
                },
                library_sections: Some(vec![LibrarySection::Liked, LibrarySection::Albums]),
                categories_name: Some("Folders".into()),
                search_hint: None,
            }
        );
        // An add-on from before any of this says none of it: a server
        // with accounts, every part of the library, moods and genres.
        let unsaid = serde_json::from_value::<Description>(json!({})).unwrap();
        assert_eq!(unsaid, Description::default());
        assert_eq!(unsaid.server_sign_in, ServerSignIn::default());
        assert_eq!(unsaid.library_sections, None);
        assert_eq!(unsaid.categories_name, None);
    }

    #[test]
    fn what_cannot_be_read_still_says_whom_to_tell() {
        assert_eq!(read_for_add_on(b"not json"), Err(Unread::Noise));
        assert_eq!(read_for_add_on(b"[1, 2]"), Err(Unread::Noise));
        assert_eq!(read_for_add_on(b"{}"), Err(Unread::Noise));
        assert_eq!(
            read_for_add_on(br#"{"id": 4, "call": "teleport", "args": {}}"#),
            Err(Unread::Call {
                id: 4,
                method: "teleport".into()
            })
        );
        assert_eq!(
            read_for_add_on(br#"{"id": 4, "call": "track", "args": {"id": 12}}"#),
            Err(Unread::Call {
                id: 4,
                method: "track".into()
            })
        );
        assert_eq!(
            read_for_add_on(br#"{"answer": 2, "ok": 12}"#),
            Err(Unread::Answered(2))
        );
        assert_eq!(
            read_for_add_on(br#"{"answer": 2}"#),
            Err(Unread::Answered(2))
        );

        assert_eq!(read_whole(b"\xff\xfe"), Err(Unread::Noise));
        assert_eq!(read_whole(br#"{"hello": "there"}"#), Err(Unread::Noise));
        assert_eq!(read_whole(br#"{"id": 9}"#), Err(Unread::Answer(9)));
        assert_eq!(
            read_whole(br#"{"id": 9, "err": "words alone"}"#),
            Err(Unread::Answer(9))
        );
        assert_eq!(
            read_whole(br#"{"ask": 5, "secret": {"steal": null}}"#),
            Err(Unread::Ask(5))
        );
        assert_eq!(read_whole(br#"{"ask": 5}"#), Err(Unread::Ask(5)));
    }

    #[test]
    fn an_answer_of_nothing_is_an_answer() {
        assert_eq!(
            read_whole(br#"{"id": 9, "ok": null}"#),
            Ok(ToAzmusic::Answer {
                id: 9,
                result: Ok(Value::Null)
            })
        );
    }

    #[test]
    fn an_answer_is_kept_as_the_text_it_came_as() {
        let line = br#"{"id": 9, "ok": {"a": [1, 2,  "b"]}, "more": 1}"#;
        let Ok(FromAddOn::Answer { id: 9, result }) = read_for_azmusic(line) else {
            panic!("an answer");
        };
        assert_eq!(result.unwrap().get(), r#"{"a": [1, 2,  "b"]}"#);
        // Nothing is an answer too, and an error is read at once.
        let Ok(FromAddOn::Answer { result, .. }) = read_for_azmusic(br#"{"id": 9, "ok": null}"#)
        else {
            panic!("an answer");
        };
        assert_eq!(result.unwrap().get(), "null");
        let Ok(FromAddOn::Answer { result, .. }) =
            read_for_azmusic(br#"{"id": 9, "ok": 1, "err": "RateLimited"}"#)
        else {
            panic!("an answer");
        };
        assert_eq!(result.unwrap_err(), ProviderError::RateLimited);
        assert_eq!(
            read_for_azmusic(br#"{"id": 9, "err": 12}"#).unwrap_err(),
            Unread::Answer(9)
        );
        assert_eq!(
            read_for_azmusic(br#"{"id": 9}"#).unwrap_err(),
            Unread::Answer(9)
        );
        assert_eq!(
            read_for_azmusic(br#"{"id": 9, "ok": }"#).unwrap_err(),
            Unread::Noise
        );
    }

    #[test]
    fn an_answer_written_from_text_is_the_answer_written_from_values() {
        for (text, value) in [
            ("null", Value::Null),
            (r#"[1,{"a":"b"}]"#, json!([1, {"a": "b"}])),
        ] {
            let text: Box<RawValue> = serde_json::from_str(text).unwrap();
            assert_eq!(
                answer_line(7, &Ok(text)),
                line_of(&ToAzmusic::Answer {
                    id: 7,
                    result: Ok(value)
                })
            );
        }
        let error = ProviderError::NotFound("tidal:1".into());
        assert_eq!(
            answer_line(7, &Err(error.clone())),
            line_of(&ToAzmusic::Answer {
                id: 7,
                result: Err(error)
            })
        );
        let long: Box<RawValue> = serde_json::value::to_raw_value(&"a".repeat(LINE_LIMIT)).unwrap();
        assert_eq!(answer_line(1, &Ok(long)), None);
    }

    #[test]
    fn debug_says_which_message_and_nothing_it_carries() {
        let shown = format!(
            "{:?} {:?} {:?} {:?}",
            ToAddOn::Call {
                id: 1,
                call: Call::SignIn {
                    credentials: Credentials::Token("hunter2".into())
                }
            },
            ToAddOn::Answer {
                answer: 2,
                result: Ok(Some("hunter2".into()))
            },
            ToAzmusic::Ask {
                ask: 3,
                secret: SecretAsk::Set("hunter2".into())
            },
            ToAzmusic::Answer {
                id: 4,
                result: Ok(json!("hunter2"))
            },
        );
        let heard = [
            br#"{"id": 4, "ok": "hunter2"}"#.as_slice(),
            br#"{"ask": 3, "secret": {"set": "hunter2"}}"#,
            br#"{"hello": {"save_notice": "hunter2"}}"#,
        ];
        for line in heard {
            let shown = format!("{:?}", read_for_azmusic(line).unwrap());
            assert!(!shown.contains("hunter2"), "{shown}");
        }
        assert!(!shown.contains("hunter2"), "{shown}");
        assert!(shown.contains("sign_in"), "{shown}");
    }

    #[test]
    fn a_message_too_long_for_a_line_is_not_written() {
        let long = ToAzmusic::Answer {
            id: 1,
            result: Ok(Value::String("a".repeat(LINE_LIMIT))),
        };
        assert_eq!(line_of(&long), None);
    }
}
