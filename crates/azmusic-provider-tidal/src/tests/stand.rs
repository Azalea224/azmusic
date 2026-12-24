// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! A stand-in for Tidal on `127.0.0.1`: its token endpoint and as much of
//! its API as the provider asks, answering in the shapes Tidal's API
//! description gives (the version of 22 December 2026). It has never been
//! compared with the real service. The music and the people are made up.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// The application the stand-in knows.
pub(crate) const CLIENT_ID: &str = "made-up-client";
pub(crate) const CLIENT_SECRET: &str = "made-up-secret";
/// The code its sign-in page would send the browser back with.
pub(crate) const CODE: &str = "made-up-code";

type Key = (String, String);

fn key(kind: &str, id: &str) -> Key {
    (kind.to_owned(), id.to_owned())
}

/// One thing a relationship points at.
#[derive(Clone)]
struct Link {
    kind: String,
    id: String,
    meta: Value,
}

fn link(kind: &str, id: &str) -> Link {
    Link {
        kind: kind.to_owned(),
        id: id.to_owned(),
        meta: Value::Null,
    }
}

/// One resource: its attributes and what it points at.
#[derive(Clone, Default)]
struct Thing {
    attributes: Value,
    relationships: BTreeMap<String, Vec<Link>>,
}

/// What a manifest request is answered with.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Manifest {
    /// The whole track, in the clear.
    Full,
    /// Thirty seconds.
    Preview,
    /// The whole track, copy-protected.
    Protected,
    /// A refusal with this code.
    Refused(&'static str),
    /// An address that is not a web address.
    OddAddress,
}

/// One request as the stand-in heard it.
#[derive(Clone, Debug)]
pub(crate) struct Asked {
    pub(crate) method: String,
    pub(crate) path: String,
    pub(crate) query: Vec<(String, String)>,
    pub(crate) bearer: Option<String>,
    pub(crate) basic: Option<String>,
    pub(crate) body: String,
}

impl Asked {
    /// Every value a query gives under `name`.
    pub(crate) fn all(&self, name: &str) -> Vec<&str> {
        self.query
            .iter()
            .filter(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
            .collect()
    }

    pub(crate) fn one(&self, name: &str) -> Option<&str> {
        self.all(name).first().copied()
    }

    /// A field of a form body.
    pub(crate) fn field(&self, name: &str) -> Option<String> {
        url::form_urlencoded::parse(self.body.as_bytes())
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
    }
}

/// What the stand-in knows and has been told.
pub(crate) struct World {
    things: HashMap<Key, Thing>,
    /// Every request, in order.
    pub(crate) asked: Vec<Asked>,
    /// The challenge the sign-in was begun with, and where the browser
    /// was to be sent back: a code is only exchanged with both right.
    pub(crate) challenge: String,
    pub(crate) redirect_uri: String,
    /// How long the tokens it gives say they last, in seconds.
    pub(crate) lifetime: u64,
    /// Whether a refresh token is still taken.
    pub(crate) refuse_refresh: bool,
    /// The user tokens that are taken, and how many were given.
    valid: BTreeSet<String>,
    given: u32,
    /// How many rows a page of a list holds.
    pub(crate) page: usize,
    pub(crate) manifest: Manifest,
    /// Answers given instead of the usual ones, by `METHOD /path`.
    pub(crate) instead: HashMap<String, (u16, String)>,
    made: u32,
}

/// A track with its artist and album.
fn track(title: &str, artist: &str, album: &str) -> Thing {
    Thing {
        attributes: json!({
            "title": title, "duration": "PT3M5S", "explicit": false, "isrc": "ZZMDE2600001",
            "popularity": 0.5, "mediaTags": ["LOSSLESS"], "accessType": "PUBLIC",
        }),
        relationships: BTreeMap::from([
            ("artists".to_owned(), vec![link("artists", artist)]),
            ("albums".to_owned(), vec![link("albums", album)]),
            ("similarTracks".to_owned(), Vec::new()),
        ]),
    }
}

fn artwork(name: &str) -> Thing {
    Thing {
        attributes: json!({ "mediaType": "IMAGE", "files": [
            { "href": format!("https://pictures.invalid/{name}/640.jpg"), "meta": { "width": 640, "height": 640 } },
            { "href": format!("https://pictures.invalid/{name}/160.jpg"), "meta": { "width": 160, "height": 160 } },
        ] }),
        relationships: BTreeMap::new(),
    }
}

impl World {
    fn new() -> Self {
        let mut things = HashMap::new();
        let mut put = |kind: &str, id: &str, thing: Thing| {
            things.insert(key(kind, id), thing);
        };
        for (id, title) in [
            ("101", "Low Tide"),
            ("102", "Salt Lines"),
            ("103", "Harbour Lights"),
        ] {
            put("tracks", id, track(title, "301", "201"));
        }
        put("tracks", "104", track("Glass Weather", "302", "202"));
        put("tracks", "105", track("Paper Moons", "302", "202"));
        // What is similar to the first track: itself too, which a radio
        // must leave out.
        if let Some(first) = things.get_mut(&key("tracks", "101")) {
            first.relationships.insert(
                "similarTracks".to_owned(),
                vec![
                    link("tracks", "104"),
                    link("tracks", "101"),
                    link("tracks", "105"),
                ],
            );
            first.attributes["version"] = "Live".into();
        }
        let mut put = |kind: &str, id: &str, thing: Thing| {
            things.insert(key(kind, id), thing);
        };
        for (id, title, artist, tracks) in [
            ("201", "Tidewater", "301", vec!["101", "102", "103"]),
            ("202", "Glass Weather", "302", vec!["104", "105"]),
        ] {
            put(
                "albums",
                id,
                Thing {
                    attributes: json!({
                        "title": title, "albumType": "ALBUM", "releaseDate": "2019-03-08",
                        "duration": "PT40M", "explicit": false, "numberOfItems": tracks.len(),
                    }),
                    relationships: BTreeMap::from([
                        ("artists".to_owned(), vec![link("artists", artist)]),
                        (
                            "coverArt".to_owned(),
                            vec![link("artworks", &format!("cover-{id}"))],
                        ),
                        (
                            "items".to_owned(),
                            tracks
                                .iter()
                                .enumerate()
                                .map(|(index, track)| Link {
                                    meta: json!({ "trackNumber": index + 1, "volumeNumber": 1 }),
                                    ..link("tracks", track)
                                })
                                .collect(),
                        ),
                    ]),
                },
            );
            put(
                "artworks",
                &format!("cover-{id}"),
                artwork(&format!("cover-{id}")),
            );
        }
        for (id, name, albums, tracks) in [
            (
                "301",
                "Marrow Field",
                vec!["201"],
                vec!["101", "102", "103"],
            ),
            ("302", "The Quiet Lamps", vec!["202"], vec!["104", "105"]),
        ] {
            put(
                "artists",
                id,
                Thing {
                    attributes: json!({ "name": name, "popularity": 0.4 }),
                    relationships: BTreeMap::from([
                        (
                            "profileArt".to_owned(),
                            vec![link("artworks", &format!("face-{id}"))],
                        ),
                        (
                            "albums".to_owned(),
                            albums.iter().map(|album| link("albums", album)).collect(),
                        ),
                        (
                            "tracks".to_owned(),
                            tracks.iter().map(|track| link("tracks", track)).collect(),
                        ),
                    ]),
                },
            );
            put(
                "artworks",
                &format!("face-{id}"),
                artwork(&format!("face-{id}")),
            );
        }
        put(
            "videos",
            "901",
            Thing {
                attributes: json!({ "title": "A video", "duration": "PT4M", "explicit": false }),
                relationships: BTreeMap::from([
                    ("artists".to_owned(), vec![link("artists", "301")]),
                    ("albums".to_owned(), Vec::new()),
                ]),
            },
        );
        // A playlist of Tidal's own, with a video in it.
        put(
            "playlists",
            "ed-1",
            playlist("Evening Shore", "EDITORIAL", &[]),
        );
        put("playlists", "own-1", playlist("Walks", "USER", &["u-1"]));
        put("artworks", "cover-ed-1", artwork("cover-ed-1"));
        let mut world = Self {
            things,
            asked: Vec::new(),
            challenge: String::new(),
            redirect_uri: String::new(),
            lifetime: 86_400,
            refuse_refresh: false,
            valid: BTreeSet::new(),
            given: 0,
            page: 2,
            manifest: Manifest::Full,
            instead: HashMap::new(),
            made: 0,
        };
        world
            .rel("playlists", "ed-1", "coverArt")
            .push(link("artworks", "cover-ed-1"));
        for (track, kind) in [
            ("101", "tracks"),
            ("901", "videos"),
            ("104", "tracks"),
            ("105", "tracks"),
        ] {
            world.add_to_playlist("ed-1", kind, track);
        }
        world.add_to_playlist("own-1", "tracks", "102");
        world.things.insert(
            key("users", "u-1"),
            Thing {
                attributes: json!({
                    "username": "wren.okafor", "firstName": "Wren", "lastName": "Okafor",
                    "country": "NO", "developerAccessTier": "THIRD_PARTY",
                }),
                relationships: BTreeMap::new(),
            },
        );
        // The user's collection: a saved playlist and a folder beside it,
        // five liked tracks, an album and an artist.
        for (kind, items) in [
            (
                "userCollectionPlaylists",
                vec![
                    link("playlists", "ed-1"),
                    link("folders", "f-1"),
                    link("playlists", "own-1"),
                ],
            ),
            (
                "userCollectionTracks",
                ["105", "104", "103", "102"]
                    .map(|id| link("tracks", id))
                    .to_vec(),
            ),
            ("userCollectionAlbums", vec![link("albums", "202")]),
            ("userCollectionArtists", vec![link("artists", "301")]),
        ] {
            world.things.insert(
                key(kind, "me"),
                Thing {
                    attributes: json!({}),
                    relationships: BTreeMap::from([("items".to_owned(), items)]),
                },
            );
        }
        world
    }

    fn rel(&mut self, kind: &str, id: &str, name: &str) -> &mut Vec<Link> {
        self.things
            .entry(key(kind, id))
            .or_default()
            .relationships
            .entry(name.to_owned())
            .or_default()
    }

    fn add_to_playlist(&mut self, playlist: &str, kind: &str, id: &str) {
        self.made += 1;
        let place = format!("place-{}", self.made);
        self.rel("playlists", playlist, "items").push(Link {
            meta: json!({ "itemId": place, "addedAt": "2026-01-02T03:04:05Z" }),
            ..link(kind, id)
        });
    }

    /// Stops taking every user token given so far, as Tidal does when
    /// one has run out or been withdrawn.
    pub(crate) fn withdraw_tokens(&mut self) {
        self.valid.clear();
    }

    /// The requests made of the API (not of the token endpoint).
    pub(crate) fn api_calls(&self) -> Vec<&Asked> {
        self.asked
            .iter()
            .filter(|asked| asked.path.starts_with("/v2/"))
            .collect()
    }

    /// The requests made of the token endpoint with this grant.
    pub(crate) fn grants(&self, grant: &str) -> Vec<&Asked> {
        self.asked
            .iter()
            .filter(|asked| {
                asked.path == "/token" && asked.field("grant_type").as_deref() == Some(grant)
            })
            .collect()
    }

    /// The ids the user has liked, newest first.
    pub(crate) fn liked(&self) -> Vec<String> {
        self.things[&key("userCollectionTracks", "me")].relationships["items"]
            .iter()
            .map(|link| link.id.clone())
            .collect()
    }
}

fn playlist(name: &str, kind: &str, owners: &[&str]) -> Thing {
    Thing {
        attributes: json!({
            "name": name, "playlistType": kind, "accessType": "PUBLIC", "bounded": true,
            "createdAt": "2026-01-02T03:04:05Z", "lastModifiedAt": "2026-01-02T03:04:05Z",
            "numberOfFollowers": 0, "externalLinks": [],
        }),
        relationships: BTreeMap::from([
            ("items".to_owned(), Vec::new()),
            ("coverArt".to_owned(), Vec::new()),
            (
                "owners".to_owned(),
                owners.iter().map(|owner| link("users", owner)).collect(),
            ),
        ]),
    }
}

/// An answer: a status and a JSON body.
type Answer = (u16, String);

fn fine(body: Value) -> Answer {
    (200, body.to_string())
}

fn refusal(status: u16, code: &str, detail: &str) -> Answer {
    (
        status,
        json!({ "errors": [{ "code": code, "detail": detail, "status": status.to_string() }] })
            .to_string(),
    )
}

/// The include paths of a request, each split at its dots.
fn paths(asked: &Asked, name: &str) -> Vec<Vec<String>> {
    asked
        .all(name)
        .iter()
        .flat_map(|list| list.split(','))
        .filter(|path| !path.is_empty())
        .map(|path| path.split('.').map(str::to_owned).collect())
        .collect()
}

impl World {
    /// One page of a relationship: the links, and the cursor after them.
    fn page_of(&self, links: &[Link], cursor: Option<&str>) -> (Vec<Link>, Option<String>) {
        let from: usize = cursor.and_then(|cursor| cursor.parse().ok()).unwrap_or(0);
        let page: Vec<Link> = links.iter().skip(from).take(self.page).cloned().collect();
        let next = (from + self.page < links.len()).then(|| (from + self.page).to_string());
        (page, next)
    }

    fn links(address: &str, next: Option<&str>) -> Value {
        let mut links = json!({ "self": address });
        if let Some(next) = next {
            let mark = if address.contains('?') { '&' } else { '?' };
            links["next"] = format!("{address}{mark}page%5Bcursor%5D={next}").into();
            links["meta"] = json!({ "nextCursor": next });
        }
        links
    }

    /// Notes which relationships of which things a set of include paths
    /// reaches, walking from `from`.
    fn reach(
        &self,
        from: &Key,
        paths: &[Vec<String>],
        shown: &mut BTreeMap<Key, BTreeSet<String>>,
    ) {
        let Some(thing) = self.things.get(from) else {
            return;
        };
        let names: BTreeSet<&String> = paths.iter().filter_map(|path| path.first()).collect();
        for name in names {
            let Some(links) = thing.relationships.get(name) else {
                continue;
            };
            shown.entry(from.clone()).or_default().insert(name.clone());
            let rest: Vec<Vec<String>> = paths
                .iter()
                .filter(|path| path.first() == Some(name) && path.len() > 1)
                .map(|path| path[1..].to_vec())
                .collect();
            for link in self.page_of(links, None).0 {
                let target = key(&link.kind, &link.id);
                shown.entry(target.clone()).or_default();
                self.reach(&target, &rest, shown);
            }
        }
    }

    /// A thing as a resource object, with the relationships named.
    fn resource(&self, at: &Key, names: &BTreeSet<String>) -> Value {
        let thing = &self.things[at];
        let mut resource = json!({ "id": at.1, "type": at.0, "attributes": thing.attributes });
        for name in names {
            let Some(links) = thing.relationships.get(name) else {
                continue;
            };
            let (page, next) = self.page_of(links, None);
            let address = format!("/{}/{}/relationships/{name}", at.0, at.1);
            resource["relationships"][name] = json!({
                "data": page.iter().map(identifier).collect::<Vec<_>>(),
                "links": Self::links(&address, next.as_deref()),
            });
        }
        resource
    }

    /// A document for `primary`, with what `asked` wants included.
    fn document(&self, primary: &[Key], single: bool, asked: &Asked) -> Value {
        let mut shown = BTreeMap::new();
        let include = paths(asked, "include");
        let mut linkage = paths(asked, "includeLinkage");
        linkage.iter_mut().for_each(|path| path.truncate(1));
        for at in primary {
            self.reach(at, &include, &mut shown);
            // Linkage alone: the relationship, and nothing it points at.
            let mut alone = BTreeMap::new();
            self.reach(at, &linkage, &mut alone);
            if let Some(names) = alone.remove(at) {
                shown.entry(at.clone()).or_default().extend(names);
            }
        }
        let none = BTreeSet::new();
        let data: Vec<Value> = primary
            .iter()
            .filter(|at| self.things.contains_key(*at))
            .map(|at| self.resource(at, shown.get(at).unwrap_or(&none)))
            .collect();
        let included: Vec<Value> = shown
            .iter()
            .filter(|(at, _)| !primary.contains(at) && self.things.contains_key(*at))
            .map(|(at, names)| self.resource(at, names))
            .collect();
        let mut document = json!({
            "data": if single { data.into_iter().next().unwrap_or(Value::Null) } else { data.into() },
            "links": { "self": asked.path },
        });
        if !included.is_empty() {
            document["included"] = included.into();
        }
        document
    }

    /// A page of one relationship, as its own address answers.
    fn relationship(&self, of: &Key, name: &str, asked: &Asked) -> Answer {
        let Some(links) = self
            .things
            .get(of)
            .and_then(|thing| thing.relationships.get(name))
        else {
            return refusal(404, "NOT_FOUND", "Resource not found");
        };
        let (page, next) = self.page_of(links, asked.one("page[cursor]"));
        // Include paths start at the root, so here with this
        // relationship's own name.
        let rest: Vec<Vec<String>> = paths(asked, "include")
            .into_iter()
            .filter(|path| path.first().map(String::as_str) == Some(name))
            .map(|path| path[1..].to_vec())
            .collect();
        let mut shown = BTreeMap::new();
        if !paths(asked, "include").is_empty() {
            for link in &page {
                let target = key(&link.kind, &link.id);
                shown.entry(target.clone()).or_default();
                self.reach(&target, &rest, &mut shown);
            }
        }
        let included: Vec<Value> = shown
            .iter()
            .filter(|(at, _)| self.things.contains_key(*at))
            .map(|(at, names)| self.resource(at, names))
            .collect();
        let address = format!("/{}/{}/relationships/{name}", of.0, of.1);
        let mut document = json!({
            "data": page.iter().map(identifier).collect::<Vec<_>>(),
            "links": Self::links(&address, next.as_deref()),
        });
        if !included.is_empty() {
            document["included"] = included.into();
        }
        fine(document)
    }

    fn token(&mut self, asked: &Asked) -> Answer {
        let field = |name: &str| asked.field(name).unwrap_or_default();
        let wrong = |why: &str| {
            (
                400,
                json!({ "error": why, "error_description": "No." }).to_string(),
            )
        };
        match field("grant_type").as_str() {
            "authorization_code" => {
                let proof = crate::oauth::challenge(&field("code_verifier"));
                if field("client_id") != CLIENT_ID
                    || field("code") != CODE
                    || field("redirect_uri") != self.redirect_uri
                    || proof != self.challenge
                {
                    return wrong("invalid_grant");
                }
                self.give(true)
            }
            "refresh_token" => {
                if self.refuse_refresh || field("refresh_token") != "made-up-refresh-token" {
                    return wrong("invalid_grant");
                }
                self.give(false)
            }
            "client_credentials" => {
                let both = openssl::base64::encode_block(
                    format!("{CLIENT_ID}:{CLIENT_SECRET}").as_bytes(),
                );
                if asked.basic.as_deref() != Some(both.as_str()) {
                    return (401, json!({ "error": "invalid_client" }).to_string());
                }
                fine(
                    json!({ "access_token": "made-up-app-token", "token_type": "Bearer", "expires_in": 86_400 }),
                )
            }
            _ => wrong("unsupported_grant_type"),
        }
    }

    /// A new user token, and with a code a refresh token too.
    fn give(&mut self, with_refresh: bool) -> Answer {
        self.given += 1;
        let token = format!("made-up-user-token-{}", self.given);
        self.valid.insert(token.clone());
        let mut answer = json!({
            "access_token": token, "token_type": "Bearer", "expires_in": self.lifetime,
            "scope": "user.read collection.read",
        });
        if with_refresh {
            answer["refresh_token"] = "made-up-refresh-token".into();
        }
        fine(answer)
    }

    fn api(&mut self, asked: &Asked) -> Answer {
        let user = match asked.bearer.as_deref() {
            Some(token) if self.valid.contains(token) => true,
            Some("made-up-app-token") => false,
            _ => return refusal(401, "UNAUTHORIZED", "The token is not valid"),
        };
        let path = asked.path.trim_start_matches("/v2");
        let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
        let needs_user = parts.first().is_some_and(|kind| kind.starts_with("user"))
            || asked.method != "GET"
            || asked.one("filter[owners.id]").is_some();
        if needs_user && !user {
            return refusal(403, "FORBIDDEN", "This needs a user");
        }
        let body: Value = serde_json::from_str(&asked.body).unwrap_or(Value::Null);
        let named: Vec<Link> = body["data"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|entry| Link {
                kind: entry["type"].as_str().unwrap_or_default().to_owned(),
                id: entry["id"].as_str().unwrap_or_default().to_owned(),
                meta: entry["meta"].clone(),
            })
            .collect();
        match (asked.method.as_str(), parts.as_slice()) {
            ("GET", ["searchResults"]) => {
                let Some(query) = asked.one("filter[query]").filter(|query| !query.is_empty())
                else {
                    return refusal(400, "INVALID_REQUEST", "filter[query] is required");
                };
                // Everything matches every search.
                let mut found = Thing {
                    attributes: json!({ "query": query, "trackingId": "made-up" }),
                    ..Thing::default()
                };
                for kind in ["tracks", "albums", "artists", "playlists", "videos"] {
                    let mut ids: Vec<&Key> = self.things.keys().filter(|at| at.0 == kind).collect();
                    ids.sort();
                    found.relationships.insert(
                        kind.to_owned(),
                        ids.iter().map(|at| link(kind, &at.1)).collect(),
                    );
                }
                let at = key("searchResults", query);
                self.things.insert(at.clone(), found);
                let page = std::mem::replace(&mut self.page, 20);
                let document = self.document(std::slice::from_ref(&at), false, asked);
                self.page = page;
                self.things.remove(&at);
                fine(document)
            }
            ("GET", ["users", "me"]) => fine(self.document(&[key("users", "u-1")], true, asked)),
            ("GET", ["trackManifests", id]) => self.manifest_of(id, asked),
            ("GET", ["playlists"]) => {
                let mut own: Vec<Key> = self
                    .things
                    .iter()
                    .filter(|(at, thing)| {
                        at.0 == "playlists"
                            && thing.relationships["owners"]
                                .iter()
                                .any(|owner| owner.id == "u-1")
                    })
                    .map(|(at, _)| at.clone())
                    .collect();
                own.sort();
                fine(self.document(&own, false, asked))
            }
            ("POST", ["playlists"]) => {
                let Some(name) = body["data"]["attributes"]["name"].as_str() else {
                    return refusal(400, "INVALID_REQUEST", "A playlist needs a name");
                };
                self.made += 1;
                let id = format!("0a1b2c3d-0000-4000-8000-{:012}", self.made);
                self.things
                    .insert(key("playlists", &id), playlist(name, "USER", &["u-1"]));
                (
                    201,
                    self.document(&[key("playlists", &id)], true, asked)
                        .to_string(),
                )
            }
            ("PATCH", ["playlists", id]) => {
                let Some(thing) = self.things.get_mut(&key("playlists", id)) else {
                    return refusal(404, "NOT_FOUND", "Resource not found");
                };
                for (name, value) in body["data"]["attributes"].as_object().into_iter().flatten() {
                    thing.attributes[name] = value.clone();
                }
                fine(
                    json!({ "data": { "id": id, "type": "playlists" }, "links": { "self": path } }),
                )
            }
            ("DELETE", ["playlists", id]) => match self.things.remove(&key("playlists", id)) {
                Some(_) => fine(json!({ "links": { "self": path } })),
                None => refusal(404, "NOT_FOUND", "Resource not found"),
            },
            ("POST", ["playlists", id, "relationships", "items"]) => {
                if !self.things.contains_key(&key("playlists", id)) {
                    return refusal(404, "NOT_FOUND", "Resource not found");
                }
                for added in &named {
                    self.add_to_playlist(id, &added.kind, &added.id);
                }
                fine(
                    json!({ "data": named.iter().map(identifier).collect::<Vec<_>>(), "links": { "self": path } }),
                )
            }
            ("DELETE", ["playlists", id, "relationships", "items"]) => {
                // A place is named by its own id; the track's alone
                // takes nothing out.
                self.rel("playlists", id, "items").retain(|there| {
                    !named.iter().any(|gone| {
                        gone.id == there.id && gone.meta["itemId"] == there.meta["itemId"]
                    })
                });
                fine(json!({ "links": { "self": path } }))
            }
            ("POST", ["userCollectionTracks", "me", "relationships", "items"]) => {
                let liked = self.rel("userCollectionTracks", "me", "items");
                for added in named {
                    liked.retain(|there| there.id != added.id);
                    liked.insert(0, added);
                }
                fine(json!({ "data": [], "links": { "self": path } }))
            }
            ("DELETE", ["userCollectionTracks", "me", "relationships", "items"]) => {
                let liked = self.rel("userCollectionTracks", "me", "items");
                let before = liked.len();
                liked.retain(|there| !named.iter().any(|gone| gone.id == there.id));
                if liked.len() == before {
                    return refusal(404, "NOT_FOUND", "Not in the collection");
                }
                fine(json!({ "links": { "self": path } }))
            }
            ("GET", [kind, id, "relationships", name]) => {
                self.relationship(&key(kind, id), name, asked)
            }
            ("GET", [kind, id]) if self.things.contains_key(&key(kind, id)) => {
                fine(self.document(&[key(kind, id)], true, asked))
            }
            _ => refusal(404, "NOT_FOUND", "Resource not found"),
        }
    }

    fn manifest_of(&self, id: &str, asked: &Asked) -> Answer {
        if !self.things.contains_key(&key("tracks", id)) {
            return refusal(404, "NOT_FOUND", "Resource not found");
        }
        // Every parameter the description marks as required.
        for required in ["adaptive", "formats", "manifestType", "uriScheme", "usage"] {
            if asked.one(required).is_none() {
                return refusal(400, "INVALID_REQUEST", "A required parameter is missing");
            }
        }
        let format = asked.one("formats").unwrap_or("AACLC");
        let mut attributes = json!({
            "trackPresentation": "FULL", "formats": [format], "hash": "made-up",
            "uri": format!("https://audio.invalid/{id}/{format}.m3u8"),
        });
        match self.manifest {
            Manifest::Full => {}
            Manifest::Preview => {
                attributes["trackPresentation"] = "PREVIEW".into();
                attributes["previewReason"] = "FULL_REQUIRES_HIGHER_ACCESS_TIER".into();
            }
            Manifest::Protected => {
                attributes["drmData"] = json!({
                    "drmSystem": "WIDEVINE", "licenseUrl": "https://licences.invalid/w",
                    "certificateUrl": "https://licences.invalid/c", "initData": ["AAAA"],
                });
            }
            Manifest::Refused(code) => return refusal(403, code, "No."),
            Manifest::OddAddress => attributes["uri"] = "file:///etc/hostname".into(),
        }
        fine(json!({
            "data": { "id": id, "type": "trackManifests", "attributes": attributes },
            "links": { "self": asked.path },
        }))
    }

    fn answer(&mut self, asked: &Asked) -> Answer {
        if let Some(instead) = self
            .instead
            .get(&format!("{} {}", asked.method, asked.path))
        {
            return instead.clone();
        }
        if asked.path == "/token" {
            self.token(asked)
        } else if asked.path.starts_with("/v2/") {
            self.api(asked)
        } else {
            (404, String::new())
        }
    }
}

fn identifier(link: &Link) -> Value {
    let mut identifier = json!({ "id": link.id, "type": link.kind });
    if !link.meta.is_null() {
        identifier["meta"] = link.meta.clone();
    }
    identifier
}

/// The stand-in, listening.
pub(crate) struct Stand {
    port: u16,
    world: Arc<Mutex<World>>,
}

impl Stand {
    pub(crate) async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let port = listener.local_addr().expect("an address").port();
        let world = Arc::new(Mutex::new(World::new()));
        tokio::spawn({
            let world = world.clone();
            async move {
                while let Ok((stream, _)) = listener.accept().await {
                    tokio::spawn(serve(stream, world.clone()));
                }
            }
        });
        Self { port, world }
    }

    pub(crate) fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().expect("lock")
    }

    pub(crate) fn endpoints(&self) -> crate::Endpoints {
        let here = format!("http://127.0.0.1:{}", self.port);
        crate::Endpoints {
            api: format!("{here}/v2"),
            authorize: format!("{here}/authorize"),
            token: format!("{here}/token"),
        }
    }
}

async fn serve(mut stream: TcpStream, world: Arc<Mutex<World>>) {
    let mut request = Vec::new();
    let mut buffer = [0u8; 4096];
    let head_end = loop {
        if let Some(at) = request.windows(4).position(|window| window == b"\r\n\r\n") {
            break at + 4;
        }
        match stream.read(&mut buffer).await {
            Ok(0) | Err(_) => return,
            Ok(read) => request.extend_from_slice(&buffer[..read]),
        }
    };
    let head = String::from_utf8_lossy(&request[..head_end]).into_owned();
    let header = |name: &str| {
        head.lines().skip(1).find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case(name)
                .then(|| value.trim().to_owned())
        })
    };
    let length: usize = header("content-length")
        .and_then(|length| length.parse().ok())
        .unwrap_or(0);
    while request.len() < head_end + length {
        match stream.read(&mut buffer).await {
            Ok(0) | Err(_) => return,
            Ok(read) => request.extend_from_slice(&buffer[..read]),
        }
    }
    let mut line = head.lines().next().unwrap_or_default().split(' ');
    let method = line.next().unwrap_or_default().to_owned();
    let target = line.next().unwrap_or("/");
    let url = url::Url::parse(&format!("http://stand{target}")).expect("a target");
    let authorization = header("authorization").unwrap_or_default();
    let asked = Asked {
        method,
        path: url.path().to_owned(),
        query: url.query_pairs().into_owned().collect(),
        bearer: authorization.strip_prefix("Bearer ").map(str::to_owned),
        basic: authorization.strip_prefix("Basic ").map(str::to_owned),
        body: String::from_utf8_lossy(&request[head_end..]).into_owned(),
    };
    let (status, body) = {
        let mut world = world.lock().expect("lock");
        world.asked.push(asked.clone());
        world.answer(&asked)
    };
    let head = format!(
        "HTTP/1.1 {status} X\r\nContent-Type: application/vnd.api+json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(body.as_bytes()).await;
    let _ = stream.shutdown().await;
}

/// What a web browser does with an address on this computer: asks for it
/// and shows what comes back. The status and the page's words.
pub(crate) async fn browse(address: &str) -> Option<(u16, String)> {
    let url = url::Url::parse(address).ok()?;
    let mut stream = TcpStream::connect((url.host_str()?, url.port()?))
        .await
        .ok()?;
    let target = match url.query() {
        Some(query) => format!("{}?{query}", url.path()),
        None => url.path().to_owned(),
    };
    let request = format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.ok()?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await.ok()?;
    let status = answer.split(' ').nth(1)?.parse().ok()?;
    let page = answer.split_once("\r\n\r\n")?.1.to_owned();
    Some((status, page))
}
