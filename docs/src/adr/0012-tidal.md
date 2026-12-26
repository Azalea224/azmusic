# 12. Tidal plays in TIDAL Hi-Fi, a separate program

**Status:** Replaced by [record 14](0014-add-on-sources.md) on 26 December 2026.
Accepted, 24 December 2026. Decided by the project owner, who
asked for Tidal to be made to work and set two conditions for this way
of playing it: the program is an optional dependency, and it is dealt
with as yt-dlp and Deno are. It takes the place of what
[record 11](0011-music-sources.md) says of Tidal.

## Context

Record 11 left Tidal out, because its developer platform lets an
application like this one play nothing but half a minute of a song.

How other programs play Tidal on Linux was read on 24 December 2026:

| How | Who does it | What comes of it |
|---|---|---|
| With an application id of Tidal's own apps, over an interface Tidal does not publish | High Tide, Mopidy-Tidal, SONE and most other native clients | Full songs, until the id is withdrawn. The one in python-tidal, a library many of them share, was on 15 October 2025 |
| With an application id of their own | fooyin-tidal, Rillune | Previews of half a minute. A [contributor to Tidal's web SDK](https://github.com/tidal-music/tidal-sdk-web/issues/518#issuecomment-3967300076) confirmed in February 2026 that applications from outside get no more |
| By showing Tidal's own web player in a window | [TIDAL Hi-Fi](https://github.com/Mastermindzh/tidal-hifi) | Full songs, played by Tidal's own code, for an account signed in to on Tidal's own page |

The first way is closed to azmusic: it borrows no service's credentials
(record 11). The third needs a browser engine, which azmusic does not
embed ([record 3](0003-no-web-view.md)). But since its version 9, TIDAL
Hi-Fi can be told by another program on the same computer which track to
play.

## Decision

- **Tidal is a provider crate like the others**, off until the user
  switches it on. Search, pages, the library, likes and playlists go
  through Tidal's published API, in the name of an application the user
  registers with Tidal. azmusic uses none of Tidal's own. Record 11
  would have the owner register one for everybody, as with Discord.
  There is a place for it (`CLIENT_ID` in `crates/azmusic/src/tidal.rs`),
  but it means accepting Tidal's terms, so it is empty.
- **Songs play in TIDAL Hi-Fi**, which azmusic steers over HTTP on this
  computer: play this track, pause, seek, this loud. azmusic never
  touches the audio and gets around no copy protection.
- **TIDAL Hi-Fi is to azmusic what yt-dlp is.** The user installs and
  updates it; the packages name it as an optional dependency. azmusic
  finds it, says in the same notice when it is missing, too old or not
  able, and starts it when there is something to play. It never
  downloads or bundles it, and looks for it only while Tidal is on.
- **azmusic still embeds no browser engine.** Record 3 stands. Who does
  not switch Tidal on has nothing more to install.

## What Tidal's terms say of this

The Developer Terms, Developer Guidelines and Design Guidelines (each
version 3.0 of 6 May 2024) are quoted in record 11. This way of playing
does not settle them:

- Playback is to go through the player module Tidal gives developers,
  unmodified. Here it goes through Tidal's own web player, which is
  nearer to that than anything else on Linux, but it is not that module,
  and it is told what to do from outside.
- Without Tidal's written approval its catalogue may not be shown beside
  another service's, nor in a product that competes with Tidal's.
- Tidal's logo is to be shown with its content. azmusic does not show it.

Each user accepts those terms when registering an application. TIDAL
Hi-Fi is not Tidal's own program either, and as far as we know Tidal has
not approved it.

The owner was shown this before deciding.

## Consequences

- Tidal needs a second program with a window of its own, which stays
  open while its songs play. azmusic leaves it open, paused, when it
  quits.
- TIDAL Hi-Fi does not say when a song ends, and Tidal's page goes on to
  the next song of the album by itself. azmusic works the end out and
  stops just before it: about the last second of a song is lost, and a
  few seconds pass before the next one. No gapless playback, no speed
  but the normal one, and the sound quality is what is set there.
- It breaks when Tidal changes its page or TIDAL Hi-Fi its interface,
  and is mended by an update of TIDAL Hi-Fi or of azmusic.
- Two programs may both answer the media keys. The user guide says what
  to switch off.
- It takes an application Tidal lets people sign in to, and that is not
  certain: since July 2026 several developers have reported that every
  sign-in to a newly registered one is refused with error 11102
  ([337](https://github.com/orgs/tidal-music/discussions/337),
  [375](https://github.com/orgs/tidal-music/discussions/375),
  [407](https://github.com/orgs/tidal-music/discussions/407)), while
  others registered in the same months work. Without a sign-in there is
  no search and no library.
- The core plays a track through a provider's own player for the first
  time (`Playback::Session`), which record 3 had kept open. Another
  service that must use its own player can use the same way.
- **None of it has met the real thing.** There was no Tidal account and
  no registered application to try it with. Everything was written from
  Tidal's API description and TIDAL Hi-Fi's source (9.1.0) and tried
  against stand-ins for both.
