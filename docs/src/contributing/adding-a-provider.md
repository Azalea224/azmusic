# Adding a music service

A music service is a *provider*: a type that implements the `Provider` trait
from `azmusic-provider`. The core, the interface and every integration work
with any provider, so adding a service means writing one crate and touching
nothing else.

> A provider is a crate in this repository
> ([decision record 11](../adr/0011-music-sources.md)). Whether one can
> be a plugin is a question for after 1.0.

## Steps

1. **Create the crate** `crates/azmusic-provider-<name>` and pick a provider
   id: a short lowercase slug such as `subsonic`. It prefixes every id your
   provider produces.

2. **Implement `Provider`.** Four methods are required: `id`,
   `display_name`, `capabilities`, and `playback`, which turns a track id
   into something playable. Everything else has a default that reports
   "unsupported". Say what sort of source it is with `kind`, too: the
   window picks its icon by that, since no service's logo is used.

3. **Advertise only what works.** Return a capability from `capabilities()`
   once the matching methods are implemented. The interface hides what a
   provider does not advertise. Two small ones are worth doing early:
   `TrackInfo` (`track`, which looks one track up by id) and `Radio`
   (`radio`, the tracks to play after a seed, never the seed itself).
   Together with `link_target`, which says what kind of page one of your
   service's web addresses points at, they are all it takes for links and
   autoplay to work with your provider.

4. **Translate into the shared types.** Convert the service's responses into
   the types in `azmusic-model`. Build every id with your provider id.

5. **Return the right errors.** `ProviderError` has a variant for each thing
   the interface reacts to differently: `AuthRequired` prompts for sign-in,
   `Network` offers a retry, `Incompatible` means the service changed.

6. **Run the conformance suite** in your crate's tests:

   ```rust
   #[tokio::test]
   async fn conforms() {
       let provider = MyProvider::new(/* test configuration */);
       let known: TrackId = "myservice:some-id".parse().unwrap();
       azmusic_provider::testkit::check_conformance(&provider, &known).await;
   }
   ```

   Among other things it checks that an album, artist or playlist a
   search finds can be opened and comes back under the id asked for, if
   you advertise `Capability::Catalog`; that home and explore open, if you
   advertise them; and that everything belonging to an account answers
   `AuthRequired` while nobody is signed in. If you advertise
   `Capability::SearchSuggestions`, every search you offer for a partly
   typed one must name the search to run and have something to show, and
   nothing typed must offer nothing.

   With `Capability::Moods` it also checks that `moods` lists at least one
   mood or genre and nothing else, each an `Item::Category` with a name
   and an id of your own, and that `category` opens the first of them.
   A category's id is yours to choose, and it comes back to you from the
   interface: check it as you would anything from outside before it goes
   into a request. Its colour is decoration, and may be left out.

   Three capabilities are for what only some services have. `Comments`
   (`comments`) is what listeners wrote under a track, a part at a time:
   whatever an answer holds as `more` must fetch further comments when
   handed back, and none that came before. `Podcasts` is the two search
   filters for shows and episodes and `podcast`, a show with its
   episodes; an episode is a `Track` with the day it came out and what it
   is about, so it plays and queues like any other. `Uploads` is the
   `LibrarySection::Uploads` part of the library. The suite checks each
   one you advertise, and that the ones you do not answer `Unsupported`.

   Three more are for a source that keeps what a listener of podcasts
   expects kept. `Subscriptions` (`set_subscribed`) is a list of the
   shows the user follows: a show says whether it is on it in
   `Podcast::subscribed`, wherever you hand one out, and the
   `LibrarySection::Podcasts` part of the library lists them.
   `Positions` (`resume_at`, `note_position`) is how far the listener
   got in a track: the core asks where to go on from each time it loads
   one of yours, and tells you `Listened::SoFar` every quarter of a
   minute while it plays, `LeftAt` when it is paused or left, and
   `ToTheEnd` when it was heard out, after which it has no place. Keep
   `SoFar` cheap and write what `LeftAt` says at once: azmusic may be
   closing. A track you keep no place for answers `None` and takes a
   note without complaint. `SubscriptionImport` (`import_subscriptions`)
   takes the bytes of an OPML file the user picked. `search_hint`, which
   needs no capability, is one line for the search field to show while
   it is empty, if you take something there that is not words to look
   for.

   A provider with accounts also runs `check_account`, with credentials
   your test configuration accepts:

   ```rust
   azmusic_provider::testkit::check_account(&provider, credentials, &known).await;
   ```

   It signs in, opens each part of the library, likes a track and takes
   the like back, adds a track to the first playlist the account may edit
   and removes it, and signs out. Run it against a stand-in for your
   service, never a real account.

   A service that answers nobody who is not signed in cannot pass that
   suite, which searches and plays signed out. Use
   `testkit::check_members_only(&provider, credentials, &known)` for it
   instead, as the Jellyfin provider does: it checks that everything
   answers `AuthRequired` signed out, signs in, and then holds the
   provider to the same rules.

   Say how you are signed in to with `sign_in_methods`: a browser's
   cookies, a cookies file, a server's address with a name and password,
   a link the user finishes in a web browser (`sign_in_link`), or a page
   whose last address they copy back (`sign_in_page`), or a pick among
   what you find (`SignInMethod::Pick`: `sign_in_choices` lists, and one
   comes back as `Credentials::Choice`; it is called only when the user
   opens the sign-in window or asks you to look again, so it may search
   the network). The
   sign-in window draws its form from that. For a server, say what it
   takes beside the address with `server_sign_in`, and above all
   whether you keep the password itself: the window tells the user
   what you say. Say which parts your library has with
   `library_sections`, and what your categories are with
   `categories_name` if they are not moods and genres. Leave
   `account_streams` alone: it is the words beside *Fetch audio with my
   sign-in*, which is one setting for every source, and YouTube Music has
   them. If you play from folders the
   user names, answer `plays_folders` and let the executable tell you
   which.

   If your service answers only applications registered with it, answer
   `application` with where to register one and what to enter there. The
   settings then ask for its id, and the executable hands it to you. Never
   use an id that was given to somebody else's program.

   Keep what you are given at sign-in in the `SecretStore` the executable
   hands you, not in a file of your own, and never put it in an error
   message or a log line.

7. **Test parsing against recorded responses**, not the live service.

8. **Register the provider** where the executable builds the `App`
   (`backends` in `crates/azmusic/src/main.rs`). It then has a switch in
   the settings, off until the user switches it on.

## Streams or sessions

`playback` returns one of two things:

- **A stream**: a URL and headers. azmusic's own audio engine plays it. Use
  this whenever the service can hand out an audio URL. If it is from a
  server of the user's own, set `own_server`: the engine then fetches it
  as you ask that server, and the sign-in goes to no other host. It does
  the same for any stream with a header it does not know to be harmless.
- **A session**: a player the provider drives itself, for services whose
  audio must go through their own program, SDK or device. Advertise
  `Capability::OwnPlayer` and return a `PlayerSession`: azmusic sends it
  play, pause, seek and volume (`command`) and hears from it where the
  song is, when it has ended and what went wrong (`next_event`). You are
  asked for one only when it is the song's turn. Nothing may sound before
  it is told to play, nor after it is told to stop or is dropped. The
  made-up service in `azmusic_provider::testkit` has one to look at.

A program your provider leans on, as the YouTube Music provider leans on
yt-dlp, is one the user installs. Say what it is and how to get it in
`requirements`; the window shows that when it is missing.
`azmusic_provider::find_program` looks along the `PATH`.

## If finding the stream is the fragile part

For services where locating the audio is what breaks when the service
changes, put that behind `StreamResolver` and have your provider delegate to
it, as the YouTube Music provider does. The resolver can then be replaced or
updated alone.
