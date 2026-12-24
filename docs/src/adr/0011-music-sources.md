# 11. Music sources are built in

**Status:** Accepted, 24 December 2026. Decided by the project owner
(built in, not plugins; Local files, Jellyfin and Tidal asked for).
Shown what Tidal's terms say, the owner first decided to leave Tidal
out, and later the same day to build it in another way. What is said of
Tidal here is **replaced by [record 12](0012-tidal.md)**, and kept
because that one builds on it.

## Context

azmusic was built around one service with the others "to follow". The
roadmap had them after 1.0, Subsonic and Jellyfin as plugins and local
files built in, because a plugin has no access to files.

A plugin today describes widgets and may ask the network for what its
manifest lists. It cannot be a provider: the plugin API has no catalogue,
no playback and no place to keep a sign-in, and it is not frozen yet. A
source as a plugin would have meant designing all of that first.

## Decision

- **A source is a provider crate in this repository**, registered by the
  executable: `azmusic-provider-local`, `azmusic-provider-jellyfin` and
  `azmusic-provider-subsonic` beside `azmusic-provider-ytmusic`.
- **Each source has a switch**, kept in the settings (`[sources]`). One
  that is off is not shown and is asked nothing, requirements and
  accounts included. Where the settings name no source there is, the
  first one registered is on, which is what a settings file from before
  this decision means.
- **The window shows one source at a time** (`App::source`): its home,
  search and library. The queue holds tracks of any source, since ids
  carry their provider.
- **A provider says how it is signed in to** (`sign_in_methods`): by a
  browser's cookies, a cookies file, a server's address with a name and
  password, or a link to finish in a web browser. The window draws the
  form from that and knows no service by name. A provider that plays
  from folders says so too (`plays_folders`), and the folders are kept
  by provider id.
- **No source's credentials are borrowed.** A service that needs an
  application registered gets one the owner registers, as Discord did.

## Tidal

Tidal was asked for. Its developer platform was read on 24 December 2026
(Developer Terms, Developer Guidelines and Design Guidelines, each
version 3.0 of 6 May 2024, and the API description of 22 December 2026):

- Playback is allowed "only ... through TIDAL's SDKs, namely an official,
  unmodified version of the TIDAL Player module", which exists for the
  web, Android and iOS. Full songs are only in Tidal's embedded web
  player; anything else is a preview of up to 30 seconds.
- "Integrating TIDAL content with content or streams from another
  service" is prohibited without Tidal's written approval, and the design
  rules say not to "display TIDAL content next to content from similar
  services" nor to build something "that does not send end users back to
  TIDAL".
- A product that "functions substantially the same as, or competes with"
  a Tidal product is prohibited.
- Tidal's logo has to be shown with its content.

So a Tidal source that keeps to those terms cannot play a song in
azmusic, and may not sit beside YouTube Music at all without approval.
The other ways there are to play Tidal in a third-party client use an
application id taken from Tidal's own programs, which this project does
not do.

A provider for the official API (sign-in in the browser, search, pages,
the library, likes and playlists; playback answered as "cannot be
played") was written the same day and was **not part of azmusic** at
first: it was on a branch of the owner's checkout, unmerged, and had met
nothing but its own tests.

## Consequences

- Local files, Jellyfin and Subsonic ship with azmusic and need no
  plugin API.
- A source someone else wants to add is a pull request, not a plugin,
  until the plugin API can carry a provider. That stays a question for
  after 1.0.
- Everything that used to assume one service had to be asked "of which
  source?": the page cache, the account, the search filters, likes.
- Tidal stayed out at first, by the owner's decision. The provider kept
  on that branch became the one of record 12.
