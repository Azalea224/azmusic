// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The provider against a stand-in for Tidal on `127.0.0.1`. Nothing here
//! reaches the network, and nothing here has met Tidal: the stand-in was
//! written from the same description as the provider.

mod stand;

use std::sync::Arc;
use std::time::Duration;

use azmusic_model::{Item, LikeStatus, SearchFilter, SearchQuery, TrackId};
use azmusic_provider::testkit::{check_account, check_conformance, check_requirements};
use azmusic_provider::{
    AudioQuality, AuthState, Capability, Credentials, LibrarySection, LinkTarget, MemorySecrets,
    Playback, Provider, ProviderError, RequirementState, ResolveOptions, SecretStore,
    SessionCommand, SessionEvent,
};

use super::*;
use crate::hifi::tests::stand as window;
use stand::{CLIENT_ID, CLIENT_SECRET, CODE, Manifest, Stand, browse};

/// A provider for the stand-in's application, with nowhere but memory to
/// keep a sign-in. The browser comes back to any port, since several
/// tests sign in at once.
fn provider(stand: &Stand) -> (TidalProvider, Arc<MemorySecrets>) {
    let secrets = Arc::new(MemorySecrets::new());
    let mut provider = TidalProvider::new(Some(CLIENT_ID.to_owned()), secrets.clone())
        .with_redirect(Redirect::parse("http://127.0.0.1/callback").unwrap())
        .with_endpoints(stand.endpoints());
    // Never the developer's.
    provider.saves = Streamrip::only("/nowhere".as_ref(), "/nowhere".as_ref(), Duration::ZERO);
    (provider, secrets)
}

/// The same with a stand-in for TIDAL Hi-Fi to play in.
fn player(stand: &Stand, window: &window::Stand) -> TidalProvider {
    let mut provider = provider(stand).0;
    let hifi = Hifi::new(&window.address(), PlayerPlaces::default());
    provider.plays = Plays::InHifi(hifi.with_second(window.second));
    provider
}

fn track_id(raw: &str) -> TrackId {
    format!("tidal:{raw}").parse().expect("an id")
}

/// One value of an address's query.
fn parameter(address: &str, name: &str) -> Option<String> {
    url::Url::parse(address)
        .ok()?
        .query_pairs()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
}

/// Begins a sign-in and tells the stand-in what it was begun with, as
/// Tidal's sign-in page would have been told. The address the browser is
/// to come back to, and the `state` it is to bring.
async fn begin(provider: &TidalProvider, stand: &Stand) -> (String, String) {
    let link = provider.sign_in_link().await.expect("a sign-in begins");
    let back = parameter(&link.url, "redirect_uri").expect("where to come back to");
    let state = parameter(&link.url, "state").expect("a state");
    let mut world = stand.world();
    world.challenge = parameter(&link.url, "code_challenge").expect("a challenge");
    world.redirect_uri = back.clone();
    (back, state)
}

/// The whole of a sign-in that goes well: begun, the browser sent back
/// with the code, and finished.
async fn sign_in(provider: &TidalProvider, stand: &Stand) {
    let (back, state) = begin(provider, stand).await;
    let (status, _) = browse(&format!("{back}?code={CODE}&state={state}"))
        .await
        .expect("the redirect is answered");
    assert_eq!(status, 200);
    provider
        .sign_in(Credentials::Link)
        .await
        .expect("the sign-in finishes");
}

/// Waits until nothing listens at `address` any more.
async fn closed(address: &str) -> bool {
    for _ in 0..50 {
        if browse(address).await.is_none() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    false
}

#[tokio::test]
async fn without_an_application_id_it_says_so_and_asks_nothing() {
    let stand = Stand::start().await;
    let secrets = Arc::new(MemorySecrets::new());
    // Even a sign-in kept by a build that had an id is left alone.
    secrets.save(PROVIDER_ID, "{}").await.unwrap();
    for no_id in [None, Some("   ".to_owned())] {
        let provider = TidalProvider::new(no_id, secrets.clone())
            .with_client_secret(Some(CLIENT_SECRET.to_owned()))
            .with_playback(true)
            .with_endpoints(stand.endpoints());

        let requirements = provider.requirements().await;
        check_requirements(&requirements);
        assert_eq!(requirements.len(), 1);
        assert_eq!(requirements[0].state, RequirementState::Missing);

        assert_eq!(provider.auth_state().await, AuthState::SignedOut);
        let said = |error: ProviderError| error.to_string();
        let begun = said(provider.sign_in_link().await.unwrap_err());
        assert!(begun.contains("no Tidal application id"), "{begun}");
        let finished = said(provider.sign_in(Credentials::Link).await.unwrap_err());
        assert!(finished.contains("no Tidal application id"), "{finished}");
        let searched = said(provider.search(&SearchQuery::new("a")).await.unwrap_err());
        assert!(searched.contains("no Tidal application id"), "{searched}");
        let library = said(provider.library(LibrarySection::Tracks).await.unwrap_err());
        assert!(library.contains("no Tidal application id"), "{library}");
        let played = provider
            .playback(&track_id("101"), &ResolveOptions::default())
            .await
            .unwrap_err();
        assert!(said(played).contains("no Tidal application id"));
    }
    assert!(stand.world().asked.is_empty(), "nothing was asked");
}

#[tokio::test]
async fn signing_in_goes_through_the_browser_and_is_kept() {
    let stand = Stand::start().await;
    let (provider, secrets) = provider(&stand);

    let link = provider.sign_in_link().await.unwrap();
    assert_eq!(link.code, None);
    assert_eq!(link.expires_in, SIGN_IN_TIME);
    assert!(link.url.starts_with(&stand.endpoints().authorize));
    let of = |name: &str| parameter(&link.url, name).unwrap_or_default();
    assert_eq!(of("response_type"), "code");
    assert_eq!(of("client_id"), CLIENT_ID);
    assert_eq!(of("code_challenge_method"), "S256");
    assert_eq!(of("code_challenge").len(), 43);
    assert_eq!(
        of("scope"),
        "user.read collection.read collection.write playlists.read playlists.write search.read"
    );
    let back = of("redirect_uri");
    assert!(
        back.starts_with("http://127.0.0.1:") && back.ends_with("/callback"),
        "{back}"
    );
    let state = of("state");
    assert!(state.len() >= 32);
    {
        let mut world = stand.world();
        world.challenge = of("code_challenge");
        world.redirect_uri = back.clone();
    }

    // Anything but the redirect with the right state is turned away, and
    // the sign-in goes on waiting.
    let (status, page) = browse(&format!("{back}?code={CODE}&state=someone-elses"))
        .await
        .unwrap();
    assert_eq!(status, 400);
    assert!(
        page.contains("not the sign-in azmusic is waiting for"),
        "{page}"
    );
    assert_eq!(browse(&format!("{back}?code={CODE}")).await.unwrap().0, 400);
    let elsewhere = back.replace("/callback", "/favicon.ico");
    assert_eq!(browse(&elsewhere).await.unwrap().0, 404);
    assert!(stand.world().asked.is_empty(), "no code was sent anywhere");

    let (status, page) = browse(&format!("{back}?code={CODE}&state={state}"))
        .await
        .unwrap();
    assert_eq!(status, 200);
    assert!(page.contains("Signed in"), "{page}");

    let account = provider.sign_in(Credentials::Link).await.unwrap();
    assert_eq!(account.name, "Wren Okafor");
    assert_eq!(
        provider.auth_state().await,
        AuthState::SignedIn(account.clone())
    );
    assert!(
        closed(&back).await,
        "the listener is gone once it has heard"
    );

    // The code went to the token endpoint with the proof key, in the
    // body; the stand-in checked both against what the page was given.
    {
        let world = stand.world();
        let exchanges = world.grants("authorization_code");
        assert_eq!(exchanges.len(), 1);
        assert!(exchanges[0].query.is_empty());
        assert_eq!(
            exchanges[0].field("redirect_uri").as_deref(),
            Some(back.as_str())
        );
        assert_eq!(exchanges[0].bearer, None);
        // Then who that is was asked with the new token, in a header.
        let calls = world.api_calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].path, "/v2/users/me");
        assert_eq!(calls[0].bearer.as_deref(), Some("made-up-user-token-1"));
        for asked in &world.asked {
            assert!(
                asked
                    .query
                    .iter()
                    .all(|(_, value)| !value.contains("made-up-")),
                "a token or a code in an address: {asked:?}"
            );
        }
    }

    // Both tokens are kept, in the secret store alone.
    let kept = secrets.load(PROVIDER_ID).await.unwrap().unwrap();
    assert!(kept.contains("made-up-user-token-1") && kept.contains("made-up-refresh-token"));
    assert!(!format!("{provider:?}").contains("made-up-"));

    // The next run finds the sign-in without asking Tidal anything.
    let before = stand.world().asked.len();
    let next = TidalProvider::new(Some(CLIENT_ID.to_owned()), secrets.clone())
        .with_endpoints(stand.endpoints());
    assert_eq!(next.auth_state().await, AuthState::SignedIn(account));
    assert_eq!(stand.world().asked.len(), before);

    next.sign_out().await.unwrap();
    assert_eq!(secrets.load(PROVIDER_ID).await.unwrap(), None);
    assert_eq!(next.auth_state().await, AuthState::SignedOut);
}

#[tokio::test]
async fn another_application_has_a_sign_in_of_its_own() {
    let stand = Stand::start().await;
    let secrets = Arc::new(MemorySecrets::new());
    // Built with no application, and given one by the user.
    let provider = TidalProvider::new(None, secrets.clone()).with_endpoints(stand.endpoints());
    assert!(!provider.set_client_id(Some("  ".to_owned())).await);
    assert!(provider.sign_in_link().await.is_err());
    assert!(provider.set_client_id(Some(CLIENT_ID.to_owned())).await);
    assert!(!provider.set_client_id(Some(CLIENT_ID.to_owned())).await);
    assert!(provider.requirements().await.is_empty());
    sign_in(&provider, &stand).await;
    assert!(matches!(
        provider.auth_state().await,
        AuthState::SignedIn(_)
    ));

    // Nobody is signed in to the next one, a sign-in begun for the one
    // before is given up, and Tidal is not asked to renew anything.
    let link = provider.sign_in_link().await.unwrap();
    let back = parameter(&link.url, "redirect_uri").unwrap();
    let before = stand.world().asked.len();
    assert!(provider.set_client_id(Some("another".to_owned())).await);
    assert!(closed(&back).await);
    assert!(provider.sign_in(Credentials::Link).await.is_err());
    assert_eq!(provider.auth_state().await, AuthState::SignedOut);
    assert_eq!(stand.world().asked.len(), before);

    // Going back to the first finds its sign-in again.
    assert!(provider.set_client_id(Some(CLIENT_ID.to_owned())).await);
    assert!(matches!(
        provider.auth_state().await,
        AuthState::SignedIn(_)
    ));

    // Taking the user's away goes back to the one that was built in.
    let built = TidalProvider::new(Some(CLIENT_ID.to_owned()), secrets);
    assert!(built.set_client_id(Some("another".to_owned())).await);
    assert!(built.set_client_id(None).await);
    assert_eq!(built.client_id().unwrap(), CLIENT_ID);
}

#[tokio::test]
async fn a_sign_in_nobody_finishes_runs_out() {
    let stand = Stand::start().await;
    let (provider, secrets) = provider(&stand);
    let provider = provider.with_sign_in_time(Duration::from_millis(150));
    let (back, _) = begin(&provider, &stand).await;

    let error = provider.sign_in(Credentials::Link).await.unwrap_err();
    assert!(
        error.to_string().contains("not finished in time"),
        "{error}"
    );
    assert_eq!(provider.auth_state().await, AuthState::SignedOut);
    assert_eq!(secrets.load(PROVIDER_ID).await.unwrap(), None);
    assert!(
        closed(&back).await,
        "the listener is gone when the time is up"
    );
    assert!(stand.world().asked.is_empty());

    // And there is then nothing to finish.
    let error = provider.sign_in(Credentials::Link).await.unwrap_err();
    assert!(error.to_string().contains("begin one first"), "{error}");
}

#[tokio::test]
async fn beginning_another_sign_in_gives_up_on_the_one_before() {
    let stand = Stand::start().await;
    let (provider, _) = provider(&stand);
    let provider = Arc::new(provider);

    let (first, first_state) = begin(&provider, &stand).await;
    let waiting = tokio::spawn({
        let provider = provider.clone();
        async move { provider.sign_in(Credentials::Link).await }
    });
    // Let the wait begin before the next sign-in does.
    tokio::time::sleep(Duration::from_millis(50)).await;

    let (second, second_state) = begin(&provider, &stand).await;
    let error = waiting.await.unwrap().unwrap_err();
    assert!(
        error
            .to_string()
            .contains("given up before it was finished"),
        "{error}"
    );
    assert!(closed(&first).await, "the first listener is gone");
    assert_ne!(first_state, second_state);

    // The newer one is finished as usual.
    browse(&format!("{second}?code={CODE}&state={second_state}"))
        .await
        .unwrap();
    provider.sign_in(Credentials::Link).await.unwrap();
    assert!(matches!(
        provider.auth_state().await,
        AuthState::SignedIn(_)
    ));

    // Signing out gives up on one that is being waited for, too: it
    // must not sign anyone in afterwards.
    let (third, _) = begin(&provider, &stand).await;
    let waiting = tokio::spawn({
        let provider = provider.clone();
        async move { provider.sign_in(Credentials::Link).await }
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    provider.sign_out().await.unwrap();
    assert!(waiting.await.unwrap().is_err());
    assert!(closed(&third).await);
    assert_eq!(provider.auth_state().await, AuthState::SignedOut);
}

#[tokio::test]
async fn a_registered_port_is_the_one_listened_on() {
    let stand = Stand::start().await;
    // A port that is free now: bound for a moment to learn its number.
    let port = {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        listener.local_addr().unwrap().port()
    };
    let redirect = Redirect::parse(&format!("http://localhost:{port}/tidal/back")).unwrap();
    let (provider, _) = provider(&stand);
    let provider = provider.with_redirect(redirect);

    // Twice over: the second sign-in takes the port from the first.
    begin(&provider, &stand).await;
    let (back, state) = begin(&provider, &stand).await;
    assert_eq!(back, format!("http://localhost:{port}/tidal/back"));
    let here = back.replace("localhost", "127.0.0.1");
    browse(&format!("{here}?code={CODE}&state={state}"))
        .await
        .unwrap();
    provider.sign_in(Credentials::Link).await.unwrap();
}

#[tokio::test]
async fn a_sign_in_tidal_or_the_user_refuses_keeps_nothing() {
    let stand = Stand::start().await;
    let (provider, secrets) = provider(&stand);

    // The user says no on Tidal's page.
    let (back, state) = begin(&provider, &stand).await;
    let (status, page) = browse(&format!(
        "{back}?error=access_denied&error_description=The+user+said+no&state={state}"
    ))
    .await
    .unwrap();
    assert_eq!(status, 200);
    assert!(page.contains("did not sign you in"), "{page}");
    let error = provider.sign_in(Credentials::Link).await.unwrap_err();
    assert!(error.to_string().contains("access_denied"), "{error}");

    // Tidal does not take the code.
    let (back, state) = begin(&provider, &stand).await;
    browse(&format!("{back}?code=not-the-code&state={state}"))
        .await
        .unwrap();
    let error = provider.sign_in(Credentials::Link).await.unwrap_err();
    let said = error.to_string();
    assert!(
        said.contains("did not accept the sign-in (invalid_grant)"),
        "{said}"
    );
    assert!(!said.contains("not-the-code"));

    assert_eq!(provider.auth_state().await, AuthState::SignedOut);
    assert_eq!(secrets.load(PROVIDER_ID).await.unwrap(), None);
    assert!(stand.world().api_calls().is_empty());

    // Anything but the link is not a way in.
    for other in [
        Credentials::Token("made-up".into()),
        Credentials::CookieHeader("a=b".into()),
        Credentials::Browser("firefox".into()),
    ] {
        assert!(provider.sign_in(other).await.is_err());
    }
}

#[tokio::test]
async fn a_token_about_to_run_out_is_renewed_before_it_is_used() {
    let stand = Stand::start().await;
    let (provider, secrets) = provider(&stand);
    // Tokens that last half a minute are stale as soon as they are given.
    stand.world().lifetime = 30;
    sign_in(&provider, &stand).await;
    stand.world().lifetime = 86_400;

    provider.search(&SearchQuery::new("tide")).await.unwrap();
    {
        let world = stand.world();
        let renewals = world.grants("refresh_token");
        assert_eq!(renewals.len(), 1);
        assert_eq!(renewals[0].field("client_id").as_deref(), Some(CLIENT_ID));
        let search = world.api_calls().into_iter().last().unwrap();
        assert_eq!(search.bearer.as_deref(), Some("made-up-user-token-2"));
    }
    // The new token is kept, and the refresh token with it.
    let kept = secrets.load(PROVIDER_ID).await.unwrap().unwrap();
    assert!(kept.contains("made-up-user-token-2") && kept.contains("made-up-refresh-token"));

    // It lasts, so nothing is renewed again.
    provider.search(&SearchQuery::new("tide")).await.unwrap();
    assert_eq!(stand.world().grants("refresh_token").len(), 1);
}

#[tokio::test]
async fn a_token_tidal_stops_taking_is_renewed_once_and_the_request_made_again() {
    let stand = Stand::start().await;
    let (provider, _) = provider(&stand);
    sign_in(&provider, &stand).await;
    stand.world().withdraw_tokens();

    let found = provider.search(&SearchQuery::new("tide")).await.unwrap();
    assert!(!found.shelves.is_empty());
    let world = stand.world();
    assert_eq!(world.grants("refresh_token").len(), 1);
    let searches: Vec<_> = world
        .api_calls()
        .into_iter()
        .filter(|asked| asked.path == "/v2/searchResults")
        .map(|asked| asked.bearer.clone().unwrap())
        .collect();
    assert_eq!(searches, ["made-up-user-token-1", "made-up-user-token-2"]);
}

#[tokio::test]
async fn a_refresh_tidal_refuses_is_an_expired_sign_in() {
    let stand = Stand::start().await;
    let (provider, secrets) = provider(&stand);
    sign_in(&provider, &stand).await;
    {
        let mut world = stand.world();
        world.withdraw_tokens();
        world.refuse_refresh = true;
    }

    let error = provider
        .search(&SearchQuery::new("tide"))
        .await
        .unwrap_err();
    assert!(matches!(error, ProviderError::AuthExpired), "{error:?}");
    assert_eq!(provider.auth_state().await, AuthState::Expired);
    // It stays that way without Tidal being asked again and again.
    let error = provider.library(LibrarySection::Tracks).await.unwrap_err();
    assert!(matches!(error, ProviderError::AuthExpired), "{error:?}");
    assert_eq!(stand.world().grants("refresh_token").len(), 1);

    // A kept sign-in that has run out and cannot be renewed shows as
    // expired when the next run first asks who is signed in.
    let mut kept: serde_json::Value =
        serde_json::from_str(&secrets.load(PROVIDER_ID).await.unwrap().unwrap()).unwrap();
    kept["expires_at"] = 1.into();
    secrets.save(PROVIDER_ID, &kept.to_string()).await.unwrap();
    let next = TidalProvider::new(Some(CLIENT_ID.to_owned()), secrets.clone())
        .with_endpoints(stand.endpoints());
    assert_eq!(next.auth_state().await, AuthState::Expired);

    // Signing in again puts it right.
    stand.world().refuse_refresh = false;
    sign_in(&next, &stand).await;
    assert!(matches!(next.auth_state().await, AuthState::SignedIn(_)));
}

#[tokio::test]
async fn a_sign_in_survives_tidal_being_out_of_reach() {
    let stand = Stand::start().await;
    let (provider, secrets) = provider(&stand);
    sign_in(&provider, &stand).await;
    let mut kept: serde_json::Value =
        serde_json::from_str(&secrets.load(PROVIDER_ID).await.unwrap().unwrap()).unwrap();
    kept["expires_at"] = 1.into();
    secrets.save(PROVIDER_ID, &kept.to_string()).await.unwrap();

    // Nothing listens where this provider looks for Tidal.
    let nowhere = Endpoints {
        api: "http://127.0.0.1:9/v2".into(),
        authorize: "http://127.0.0.1:9/authorize".into(),
        token: "http://127.0.0.1:9/token".into(),
    };
    let next =
        TidalProvider::new(Some(CLIENT_ID.to_owned()), secrets.clone()).with_endpoints(nowhere);
    assert!(matches!(next.auth_state().await, AuthState::SignedIn(_)));
    let error = next.search(&SearchQuery::new("tide")).await.unwrap_err();
    assert!(error.is_transient(), "{error:?}");
    // Fixed words: no address, and so nothing an address could hold.
    assert_eq!(
        error.to_string(),
        "network problem: Tidal could not be reached"
    );
    assert!(secrets.load(PROVIDER_ID).await.unwrap().is_some());
}

#[tokio::test]
async fn a_search_reads_songs_albums_artists_and_playlists() {
    let stand = Stand::start().await;
    let (provider, _) = provider(&stand);
    sign_in(&provider, &stand).await;

    let found = provider.search(&SearchQuery::new("  tide ")).await.unwrap();
    assert_eq!(found.top, None);
    let titles: Vec<&str> = found
        .shelves
        .iter()
        .map(|shelf| shelf.title.as_str())
        .collect();
    assert_eq!(titles, ["Songs", "Albums", "Artists", "Playlists"]);

    let Item::Track(track) = &found.shelves[0].items[0] else {
        panic!("a song first");
    };
    assert_eq!(track.id, track_id("101"));
    // Tidal keeps a version beside the title and shows the two together.
    assert_eq!(track.title, "Low Tide (Live)");
    assert_eq!(track.artist_line(), "Marrow Field");
    assert_eq!(
        track.artists[0].id.as_ref().unwrap().to_string(),
        "tidal:301"
    );
    let album = track.album.as_ref().unwrap();
    assert_eq!(
        (album.title.as_str(), album.id.as_ref().unwrap().raw()),
        ("Tidewater", "201")
    );
    assert_eq!(track.duration, Some(Duration::from_secs(185)));
    assert_eq!(
        track.artwork.best_for(200).unwrap().url,
        "https://pictures.invalid/cover-201/640.jpg"
    );
    assert_eq!(found.shelves[0].items.len(), 5, "the video is not a song");

    let Item::Album(album) = &found.shelves[1].items[0] else {
        panic!("an album");
    };
    assert_eq!(
        (album.title.as_str(), album.year),
        ("Tidewater", Some(2019))
    );
    assert_eq!(album.artists[0].name, "Marrow Field");
    assert!(!album.artwork.0.is_empty());
    let Item::Artist(artist) = &found.shelves[2].items[1] else {
        panic!("an artist");
    };
    assert_eq!(artist.name, "The Quiet Lamps");
    assert!(!artist.artwork.0.is_empty());
    assert!(
        matches!(&found.shelves[3].items[0], Item::Playlist(playlist) if playlist.title == "Evening Shore")
    );

    {
        let world = stand.world();
        let asked = world.api_calls().into_iter().last().unwrap();
        assert_eq!(asked.one("filter[query]"), Some("tide"));
        // The account's country, since someone is signed in.
        assert_eq!(asked.one("countryCode"), Some("NO"));
        let include = asked.one("include").unwrap();
        let names: std::collections::BTreeSet<String> = include
            .split(',')
            .flat_map(|path| {
                let parts: Vec<&str> = path.split('.').collect();
                (1..=parts.len()).map(move |end| parts[..end].join("."))
            })
            .collect();
        assert!(
            names.len() <= 10,
            "more than a request may include: {names:?}"
        );
        assert!(include.split(',').all(|path| path.split('.').count() <= 3));
    }

    // One kind at a time, and the kinds Tidal does not have.
    for (filter, title) in [
        (SearchFilter::Tracks, "Songs"),
        (SearchFilter::Albums, "Albums"),
        (SearchFilter::Artists, "Artists"),
        (SearchFilter::Playlists, "Playlists"),
    ] {
        let query = SearchQuery {
            text: "tide".into(),
            filter: Some(filter),
        };
        let found = provider.search(&query).await.unwrap();
        assert_eq!(found.shelves.len(), 1, "{filter:?}");
        assert_eq!(found.shelves[0].title, title);
    }
    let before = stand.world().asked.len();
    for nothing in [
        SearchQuery {
            text: "tide".into(),
            filter: Some(SearchFilter::Podcasts),
        },
        SearchQuery {
            text: "tide".into(),
            filter: Some(SearchFilter::Episodes),
        },
        SearchQuery::new("   "),
    ] {
        assert_eq!(
            provider.search(&nothing).await.unwrap(),
            SearchResults::default()
        );
    }
    assert_eq!(
        stand.world().asked.len(),
        before,
        "and nothing was asked for those"
    );
}

#[tokio::test]
async fn the_catalogue_pages_open_and_long_lists_are_read_to_the_end() {
    let stand = Stand::start().await;
    let (provider, _) = provider(&stand);
    sign_in(&provider, &stand).await;
    let calls = |stand: &Stand| stand.world().api_calls().len();

    // An album of three tracks, two to a page: the page and one more.
    let before = calls(&stand);
    let (album, tracks) = provider.album(&"tidal:201".parse().unwrap()).await.unwrap();
    assert_eq!(calls(&stand) - before, 2);
    assert_eq!(
        (album.title.as_str(), album.year),
        ("Tidewater", Some(2019))
    );
    let titles: Vec<&str> = tracks.iter().map(|track| track.title.as_str()).collect();
    assert_eq!(titles, ["Low Tide (Live)", "Salt Lines", "Harbour Lights"]);
    for track in &tracks {
        assert_eq!(track.album.as_ref().unwrap().id.as_ref(), Some(&album.id));
        assert_eq!(track.artwork, album.artwork);
        assert_eq!(track.artist_line(), "Marrow Field");
    }
    {
        let world = stand.world();
        let more = world.api_calls().into_iter().last().unwrap();
        assert_eq!(more.path, "/v2/albums/201/relationships/items");
        assert_eq!(more.one("page[cursor]"), Some("2"));
        assert_eq!(more.one("include"), Some("items.artists"));
    }

    let (artist, page) = provider
        .artist(&"tidal:301".parse().unwrap())
        .await
        .unwrap();
    assert_eq!(artist.name, "Marrow Field");
    assert_eq!(page.title, "Marrow Field");
    let shelves: Vec<(&str, usize)> = page
        .shelves
        .iter()
        .map(|shelf| (shelf.title.as_str(), shelf.items.len()))
        .collect();
    assert_eq!(shelves, [("Songs", 2), ("Albums", 1)]);
    {
        let world = stand.world();
        let songs = world.api_calls().into_iter().last().unwrap();
        assert_eq!(songs.one("collapseBy"), Some("FINGERPRINT"));
    }

    // A playlist of Tidal's: four rows over two pages, one of them a
    // video, which is passed over. Not the user's to change.
    let (playlist, tracks) = provider
        .playlist(&"tidal:ed-1".parse().unwrap())
        .await
        .unwrap();
    assert_eq!(playlist.title, "Evening Shore");
    assert!(!playlist.editable);
    assert_eq!(playlist.owner, None);
    assert!(!playlist.artwork.0.is_empty());
    let ids: Vec<&str> = tracks.iter().map(|track| track.id.raw()).collect();
    assert_eq!(ids, ["101", "104", "105"]);
    assert_eq!(tracks[1].album.as_ref().unwrap().title, "Glass Weather");
    assert!(!tracks[1].artwork.0.is_empty());
    // One of their own is.
    let (own, _) = provider
        .playlist(&"tidal:own-1".parse().unwrap())
        .await
        .unwrap();
    assert!(own.editable);

    let track = provider.track(&track_id("104")).await.unwrap();
    assert_eq!(
        (track.title.as_str(), track.artist_line().as_str()),
        ("Glass Weather", "The Quiet Lamps")
    );

    let radio = provider.radio(&track_id("101")).await.unwrap();
    let ids: Vec<&str> = radio.iter().map(|track| track.id.raw()).collect();
    assert_eq!(ids, ["104"], "the first page, without the seed");

    // What is not there, and what is not Tidal's.
    for missing in ["tidal:999", "tidal:not/an/id", "elsewhere:201"] {
        let error = provider.album(&missing.parse().unwrap()).await.unwrap_err();
        assert!(
            matches!(error, ProviderError::NotFound(_)),
            "{missing}: {error:?}"
        );
    }
}

#[tokio::test]
async fn the_library_is_read_page_after_page() {
    let stand = Stand::start().await;
    let (provider, _) = provider(&stand);
    sign_in(&provider, &stand).await;
    provider
        .rate(&track_id("101"), LikeStatus::Liked)
        .await
        .unwrap();

    // Five liked tracks, two to a page: three requests.
    let before = stand.world().api_calls().len();
    let liked = provider.library(LibrarySection::Liked).await.unwrap();
    let ids: Vec<&str> = liked
        .iter()
        .map(|item| item.track().expect("a track").id.raw())
        .collect();
    assert_eq!(ids, ["101", "105", "104", "103", "102"]);
    assert!(
        liked
            .iter()
            .all(|item| item.track().unwrap().like == LikeStatus::Liked)
    );
    assert!(
        liked
            .iter()
            .all(|item| !item.track().unwrap().artists.is_empty())
    );
    {
        let world = stand.world();
        let pages = &world.api_calls()[before..];
        assert_eq!(pages.len(), 3);
        let cursors: Vec<Option<&str>> =
            pages.iter().map(|page| page.one("page[cursor]")).collect();
        assert_eq!(cursors, [None, Some("2"), Some("4")]);
        for page in pages {
            assert_eq!(page.path, "/v2/userCollectionTracks/me/relationships/items");
            assert_eq!(page.one("sort"), Some("-addedAt"));
            // What is the user's own is not asked for as a country.
            assert_eq!(page.one("countryCode"), None);
        }
    }
    assert_eq!(
        provider.library(LibrarySection::Tracks).await.unwrap(),
        liked
    );

    // The user's own playlists first, then the saved ones; the folder
    // among them is no row, and one that is both is listed once.
    let playlists = provider.library(LibrarySection::Playlists).await.unwrap();
    let rows: Vec<(&str, bool)> = playlists
        .iter()
        .map(|item| match item {
            Item::Playlist(playlist) => (playlist.title.as_str(), playlist.editable),
            other => panic!("not a playlist: {other:?}"),
        })
        .collect();
    assert_eq!(rows, [("Walks", true), ("Evening Shore", false)]);

    let albums = provider.library(LibrarySection::Albums).await.unwrap();
    assert!(
        matches!(&albums[..], [Item::Album(album)] if album.title == "Glass Weather" && !album.artists.is_empty())
    );
    let artists = provider.library(LibrarySection::Artists).await.unwrap();
    assert!(matches!(&artists[..], [Item::Artist(artist)] if artist.name == "Marrow Field"));

    for (section, capability) in [
        (LibrarySection::History, Capability::History),
        (LibrarySection::Podcasts, Capability::Podcasts),
        (LibrarySection::Uploads, Capability::Uploads),
    ] {
        let error = provider.library(section).await.unwrap_err();
        assert!(matches!(error, ProviderError::Unsupported(got) if got == capability));
    }

    // A dislike is the like taken back; Tidal keeps none.
    provider
        .rate(&track_id("101"), LikeStatus::Disliked)
        .await
        .unwrap();
    assert!(!stand.world().liked().contains(&"101".to_owned()));
    // Taking back what was never liked is no error.
    provider
        .rate(&track_id("101"), LikeStatus::Indifferent)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_list_that_never_ends_is_cut_short() {
    let stand = Stand::start().await;
    let (provider, _) = provider(&stand);
    sign_in(&provider, &stand).await;
    // Every page says the same page follows.
    let stuck = serde_json::json!({
        "data": [{ "id": "102", "type": "tracks" }],
        "included": [{ "id": "102", "type": "tracks", "attributes": { "title": "Salt Lines" } }],
        "links": { "self": "/x", "meta": { "nextCursor": "again" } },
    });
    stand.world().instead.insert(
        "GET /v2/userCollectionTracks/me/relationships/items".into(),
        (200, stuck.to_string()),
    );
    let liked = provider.library(LibrarySection::Liked).await.unwrap();
    // The first page, and the one its cursor names, which names itself.
    assert_eq!(liked.len(), 2);
}

#[tokio::test]
async fn playback_is_off_unless_the_builder_allows_it() {
    let stand = Stand::start().await;
    let (provider, _) = provider(&stand);
    sign_in(&provider, &stand).await;
    let before = stand.world().asked.len();

    let error = provider
        .playback(&track_id("101"), &ResolveOptions::default())
        .await
        .unwrap_err();
    let ProviderError::Unplayable(why) = &error else {
        panic!("{error:?}");
    };
    assert!(why.contains("only through Tidal's own player"), "{why}");
    assert_eq!(stand.world().asked.len(), before, "Tidal was not asked");
    // And the sign-in did not ask the user to allow playing.
    let link = provider.sign_in_link().await.unwrap();
    assert!(!parameter(&link.url, "scope").unwrap().contains("playback"));
}

#[tokio::test]
async fn only_a_whole_unprotected_stream_is_played() {
    let stand = Stand::start().await;
    let (provider, _) = provider(&stand);
    let provider = provider.with_playback(true);
    let link = provider.sign_in_link().await.unwrap();
    assert!(
        parameter(&link.url, "scope")
            .unwrap()
            .ends_with(" playback")
    );
    sign_in(&provider, &stand).await;
    let play = |quality| {
        let provider = &provider;
        async move {
            let options = ResolveOptions {
                quality,
                ..ResolveOptions::default()
            };
            provider.playback(&track_id("101"), &options).await
        }
    };

    // The whole track in the clear: an address the engine opens itself.
    let Playback::Stream(stream) = play(AudioQuality::High).await.unwrap() else {
        panic!("a stream");
    };
    assert_eq!(stream.url, "https://audio.invalid/101/FLAC.m3u8");
    assert_eq!(stream.codec.as_deref(), Some("flac"));
    assert!(
        stream.headers.is_empty(),
        "the token is not handed to the engine"
    );
    {
        let world = stand.world();
        let asked = world.api_calls().into_iter().last().unwrap();
        assert_eq!(asked.path, "/v2/trackManifests/101");
        assert_eq!(asked.all("formats"), ["FLAC", "AACLC", "HEAACV1"]);
        assert_eq!(asked.one("manifestType"), Some("HLS"));
        assert_eq!(asked.one("uriScheme"), Some("HTTPS"));
        assert_eq!(asked.one("usage"), Some("PLAYBACK"));
        assert_eq!(asked.one("adaptive"), Some("false"));
    }
    play(AudioQuality::Low).await.unwrap();
    assert_eq!(
        stand
            .world()
            .api_calls()
            .into_iter()
            .last()
            .unwrap()
            .all("formats"),
        ["HEAACV1"]
    );

    // Copy-protected: never played, whatever else the answer says.
    stand.world().manifest = Manifest::Protected;
    let error = play(AudioQuality::Normal).await.unwrap_err();
    assert!(
        matches!(&error, ProviderError::Unplayable(why) if why.contains("copy-protected")),
        "{error:?}"
    );

    // A preview is not the track.
    stand.world().manifest = Manifest::Preview;
    let error = play(AudioQuality::Normal).await.unwrap_err();
    assert!(
        matches!(&error, ProviderError::Unplayable(why) if why.contains("only a preview") && why.contains("does not let this application")),
        "{error:?}"
    );

    // Tidal's refusals, in words.
    for (code, words) in [
        ("GEO_RESTRICTED", "where you are"),
        ("CONCURRENT_PLAYBACK", "another app or device"),
        ("PURCHASE_REQUIRED", "bought"),
        (
            "CLIENT_NOT_ENTITLED",
            "does not let this application play it (CLIENT_NOT_ENTITLED",
        ),
    ] {
        stand.world().manifest = Manifest::Refused(code);
        let error = play(AudioQuality::Normal).await.unwrap_err();
        assert!(
            matches!(&error, ProviderError::Unplayable(why) if why.contains(words)),
            "{error:?}"
        );
    }

    // An address that is not a web address never reaches the engine.
    stand.world().manifest = Manifest::OddAddress;
    let error = play(AudioQuality::Normal).await.unwrap_err();
    assert!(matches!(error, ProviderError::Incompatible(_)), "{error:?}");

    stand.world().manifest = Manifest::Full;
    for missing in ["tidal:999", "elsewhere:101", "tidal:1/../2"] {
        let error = provider
            .playback(&missing.parse().unwrap(), &ResolveOptions::default())
            .await
            .unwrap_err();
        assert!(
            matches!(error, ProviderError::NotFound(_)),
            "{missing}: {error:?}"
        );
    }
}

#[tokio::test]
async fn what_tidal_says_no_with_becomes_the_matching_error() {
    let stand = Stand::start().await;
    let (provider, _) = provider(&stand);
    sign_in(&provider, &stand).await;
    let answer = |status: u16, body: &str| {
        stand
            .world()
            .instead
            .insert("GET /v2/tracks/101".into(), (status, body.to_owned()));
    };
    let ask = || async { provider.track(&track_id("101")).await.unwrap_err() };

    answer(
        429,
        r#"{"errors":[{"code":"TOO_MANY_REQUESTS","status":"429"}]}"#,
    );
    assert!(matches!(ask().await, ProviderError::RateLimited));
    answer(503, "");
    let error = ask().await;
    assert!(matches!(error, ProviderError::Network(_)) && error.is_transient());
    answer(404, r#"{"errors":[{"code":"NOT_FOUND","status":"404"}]}"#);
    assert!(matches!(ask().await, ProviderError::NotFound(_)));
    answer(
        400,
        r#"{"errors":[{"code":"INVALID_REQUEST","detail":"include is too deep","status":"400"}]}"#,
    );
    let error = ask().await;
    assert!(
        matches!(&error, ProviderError::Incompatible(why) if why.contains("INVALID_REQUEST: include is too deep")),
        "{error:?}"
    );
    answer(403, r#"{"errors":[{"code":"FORBIDDEN","status":"403"}]}"#);
    assert!(matches!(ask().await, ProviderError::Other(why) if why.contains("FORBIDDEN")));
    answer(200, "<html>not what was asked for</html>");
    assert!(matches!(ask().await, ProviderError::Incompatible(_)));
    // A track the answer does not hold after all.
    answer(
        200,
        r#"{"data":{"id":"7","type":"tracks","attributes":{"title":"Another"}}}"#,
    );
    assert!(matches!(ask().await, ProviderError::Incompatible(_)));
    // Should Tidal ever repeat the token in its words, they are dropped.
    answer(
        400,
        r#"{"errors":[{"code":"INVALID_REQUEST","detail":"bad token made-up-user-token-1","status":"400"}]}"#,
    );
    assert!(!ask().await.to_string().contains("made-up-user-token"));
}

#[tokio::test]
async fn links_to_tidal_are_read_and_written() {
    let provider = TidalProvider::new(None, Arc::new(MemorySecrets::new()));
    let target = |url: &str| provider.link_target(url);
    assert_eq!(
        target("https://tidal.com/browse/track/75413016"),
        Some(LinkTarget::Track(track_id("75413016")))
    );
    assert_eq!(
        target("https://listen.tidal.com/album/251380836?u"),
        Some(LinkTarget::Album("tidal:251380836".parse().unwrap()))
    );
    assert_eq!(
        target("https://tidal.com/artist/1566/u"),
        Some(LinkTarget::Artist("tidal:1566".parse().unwrap()))
    );
    assert_eq!(
        target("http://www.tidal.com/browse/playlist/550e8400-e29b-41d4-a716-446655440000"),
        Some(LinkTarget::Playlist(
            "tidal:550e8400-e29b-41d4-a716-446655440000"
                .parse()
                .unwrap()
        ))
    );
    for other in [
        "https://tidal.com/",
        "https://tidal.com/browse",
        "https://tidal.com/video/1",
        "https://tidal.com/track/a%2Fb",
        "https://tidal.com.example.org/track/1",
        "https://example.org/track/1",
        "file:///track/1",
        "track/1",
    ] {
        assert_eq!(target(other), None, "{other}");
    }
    assert_eq!(
        provider.track_url(&track_id("75413016")).as_deref(),
        Some("https://tidal.com/browse/track/75413016")
    );
    assert_eq!(provider.track_url(&"elsewhere:1".parse().unwrap()), None);
    assert_eq!(provider.track_url(&track_id("1/2")), None);
}

#[tokio::test]
async fn without_the_secret_everything_waits_for_a_sign_in() {
    let stand = Stand::start().await;
    let (provider, _) = provider(&stand);
    let provider = provider.with_playback(true);
    let needs_account = |error: ProviderError| matches!(error, ProviderError::AuthRequired);
    assert!(needs_account(
        provider.search(&SearchQuery::new("a")).await.unwrap_err()
    ));
    assert!(needs_account(
        provider.track(&track_id("101")).await.unwrap_err()
    ));
    assert!(needs_account(
        provider
            .album(&"tidal:201".parse().unwrap())
            .await
            .unwrap_err()
    ));
    assert!(needs_account(
        provider.radio(&track_id("101")).await.unwrap_err()
    ));
    assert!(needs_account(
        provider.library(LibrarySection::Liked).await.unwrap_err()
    ));
    assert!(needs_account(
        provider
            .playback(&track_id("101"), &ResolveOptions::default())
            .await
            .unwrap_err()
    ));
    assert!(stand.world().asked.is_empty(), "nothing was asked");
    assert!(provider.requirements().await.is_empty());
}

#[tokio::test]
async fn with_the_secret_the_catalogue_opens_to_nobody_in_particular() {
    let stand = Stand::start().await;
    let (provider, _) = provider(&stand);
    let provider = provider
        .with_client_secret(Some(CLIENT_SECRET.to_owned()))
        .with_country(Some("SE".to_owned()));

    provider.search(&SearchQuery::new("tide")).await.unwrap();
    provider.track(&track_id("101")).await.unwrap();
    {
        let world = stand.world();
        // One token of the application's own, asked for as documented,
        // serves both.
        let own = world.grants("client_credentials");
        assert_eq!(own.len(), 1);
        assert!(own[0].basic.is_some() && own[0].field("client_secret").is_none());
        let calls = world.api_calls();
        assert_eq!(calls.len(), 2);
        for call in calls {
            assert_eq!(call.bearer.as_deref(), Some("made-up-app-token"));
            assert_eq!(call.one("countryCode"), Some("SE"));
        }
    }
    // What is someone's own still needs them.
    let error = provider.library(LibrarySection::Liked).await.unwrap_err();
    assert!(matches!(error, ProviderError::AuthRequired));
    assert!(!format!("{provider:?}").contains(CLIENT_SECRET));

    // A secret Tidal does not take is said, without repeating it.
    let (wrong, _) = self::provider(&stand);
    let wrong = wrong.with_client_secret(Some("not-the-secret".to_owned()));
    let said = wrong
        .search(&SearchQuery::new("tide"))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        said.contains("application id and secret (invalid_client)"),
        "{said}"
    );
    assert!(!said.contains("not-the-secret"));
}

/// How fast the music goes in the stand-in for TIDAL Hi-Fi.
const SECOND: Duration = Duration::from_millis(100);

#[tokio::test]
async fn playing_is_left_to_tidal_hi_fi() {
    let stand = Stand::start().await;
    let window = window::Stand::start(SECOND, window::Nature::default()).await;
    let provider = player(&stand, &window);
    assert!(provider.capabilities().has(Capability::OwnPlayer));
    let needed = provider.requirements().await;
    check_requirements(&needed);
    assert_eq!(needed.len(), 1);
    assert_eq!(needed[0].name, "TIDAL Hi-Fi");
    assert_eq!(needed[0].state, RequirementState::Ok);
    // Signing in asks for nothing it does not need.
    let link = provider.sign_in_link().await.unwrap();
    let scopes = parameter(&link.url, "scope").unwrap();
    assert!(!scopes.contains("playback"), "{scopes}");

    let options = ResolveOptions::default();
    let given = provider.playback(&track_id("101"), &options).await;
    let Playback::Session(session) = given.unwrap() else {
        panic!("a stream, which nobody asked for");
    };
    session.command(SessionCommand::Play).await.unwrap();
    while !matches!(session.next_event().await, SessionEvent::Playing) {}
    let (id, _) = window.world().playing().expect("it plays there");
    assert_eq!(id, "101");
    assert!(stand.world().asked.is_empty(), "Tidal itself is not asked");

    // Only a number is a track there, and nothing else is said to it.
    let requests = window.world().requests;
    for other in ["tidal:abc", "tidal:1/../../stop", "elsewhere:101"] {
        let refused = provider.playback(&other.parse().unwrap(), &options).await;
        assert!(
            matches!(refused, Err(ProviderError::NotFound(_))),
            "{other}"
        );
    }
    session.command(SessionCommand::Stop).await.unwrap();
    assert!(window.world().requests < requests + 10);
    assert_eq!(window.world().playing(), None);
}

#[tokio::test]
async fn without_an_application_id_the_player_is_named_as_well() {
    let window = window::Stand::start(SECOND, window::Nature::default()).await;
    let address = window.address();
    let provider = TidalProvider::new(None, Arc::new(MemorySecrets::new()))
        .with_player(&address, PlayerPlaces::default());
    let needed = provider.requirements().await;
    check_requirements(&needed);
    let names: Vec<_> = needed.iter().map(|one| one.name.as_str()).collect();
    assert_eq!(names, ["Tidal application id", "TIDAL Hi-Fi"]);
    window.close();
    window.wait(1.0).await;
    let needed = provider.requirements().await;
    assert_eq!(needed[1].state, RequirementState::Missing);
}

/// The suite takes the catalogue and playback to be open to everyone, so
/// it is run as an application with its secret: the most this provider
/// can be. Then with someone signed in.
async fn conforms(provider: TidalProvider, stand: &Stand) {
    let provider = provider.with_client_secret(Some(CLIENT_SECRET.to_owned()));
    let known = track_id("101");
    check_conformance(&provider, &known).await;

    let (back, state) = begin(&provider, stand).await;
    browse(&format!("{back}?code={CODE}&state={state}"))
        .await
        .unwrap();
    check_account(&provider, Credentials::Link, &known).await;
}

#[tokio::test]
async fn conforms_to_the_provider_rules() {
    let stand = Stand::start().await;
    let window = window::Stand::start(SECOND, window::Nature::default()).await;
    conforms(player(&stand, &window), &stand).await;
}

#[tokio::test]
async fn conforms_to_them_with_streams_as_well() {
    let stand = Stand::start().await;
    conforms(provider(&stand).0.with_playback(true), &stand).await;
}
