# Music sources

azmusic plays from more than one place. *Settings* begins with **Music
sources**, a switch for each:

| Source | What it plays | Signing in |
|---|---|---|
| YouTube Music | The service's catalogue and, signed in, your library | [Your browser's cookies](signing-in.md) |
| Local files | Music in folders on this computer | None |
| Jellyfin | The music on a Jellyfin server of yours | The server's address, your user name and password |
| Subsonic | The music on a server that speaks the Subsonic API, such as Navidrome or Gonic | The server's address, your user name and password |
| Tidal | The service's catalogue and your library, with a subscription. The songs play in [TIDAL Hi-Fi](#tidal), a separate program | Tidal's own page, after registering an application |
| Offline | The songs [saved on this computer](offline.md) and the offline playlists, which mix songs of every source | None |

YouTube Music is on to begin with and the others are off; Offline
switches itself on the first time a song is saved or an offline playlist
is made. A source that is
switched off is not shown and is asked nothing: with YouTube Music off,
azmusic makes no request to YouTube and does not look for yt-dlp, and with
Tidal off it does not look for TIDAL Hi-Fi. One source always stays on.

With more than one switched on, a list at the top of the sidebar picks the
source whose home, search and library are on show. The sidebar only lists
what that source has: Local files has no *Explore*, for one. **The queue
can hold songs from all of them**, and a song that is playing goes on
playing when you look at another source. A song is liked at the source it
comes from, so a like button is only there for a song whose source has
likes and is signed in to.

Radio and autoplay come from the source of the song they start from,
where it has them: YouTube Music, Jellyfin, Subsonic and Tidal do, Local
files does not.
Lyrics from NetEase and LRCLIB, Discord and the media keys work with every
source. On Discord, a song with no public page of its own (a local file, a
song on your server) shows its title and artist and no cover: a cover's
address would be your own server's.

## Add-on sources

A music source can also be a program of its own, installed after azmusic:
an *add-on source*. *Settings* lists the ones azmusic knows of and does not
find installed under **More sources**, with what each is, what you risk
with it, and **How to get it**, which opens its page in your web browser.
azmusic downloads none of them: you install one as you install yt-dlp, and
start azmusic again. An add-on runs with all the rights you have, so
install one only from somewhere you trust.

Once installed it is in the list of sources like any other, switched off.
**A source may have something to say before it is switched on**, as when
using it could cost you your account with its service. Its switch then
shows what it says, in its own words. *I understand, switch it on* agrees
to that; *Not now* leaves it off. Until you have agreed it is asked
nothing and its program is not started. You are asked once: switching it
off and on again later does not ask afresh. If a newer version says
something else, it is off again until you have read and agreed to that.

Some sources are signed in to by **an address you copy back**. Press *Open
the sign-in page*, sign in there, copy the whole address your browser ends
at, even if the page is empty or shows an error, and paste it into
azmusic's window. Show that address to nobody: until it is used, it can
sign in as you. azmusic does not keep it, and it is good for one try.

## Local files

Switch *Local files* on and add the folders your music is in with **Add a
folder...**. The folders inside them are read too. *Remove* takes a folder
off the list and touches nothing on disk.

- Read: FLAC, MP3, Ogg Vorbis, Opus, AAC and ALAC in `.m4a`, WAV, AIFF,
  WavPack, Monkey's Audio, Musepack and DSD files, by their tags. A file
  with no tags is listed by its file name.
- A cover is the picture inside the file, or a `cover`, `folder`, `front`,
  `album` or `albumart` picture beside it.
- `.m3u` and `.m3u8` playlists in those folders are listed as playlists,
  for the songs of theirs that are in the folders. They are read, never
  written: local playlists cannot be made or changed in azmusic.
- Songs cannot be liked.

The folders are read when azmusic starts, when the list changes, and
again when it is switched back on; the settings say how far that has got
and how many songs were found. What was read is kept under
`~/.cache/azmusic/local` (or `XDG_CACHE_HOME`), so a start after the first
only looks at files that changed. Nothing about your files leaves the
computer because of this source.

## Jellyfin

Switch *Jellyfin* on and press **Sign in**. The window asks for:

- **The server's address**, as you would type it in a browser, such as
  `https://music.example.org` or `192.168.1.20:8096`. Without `https://`
  or `http://` in front, azmusic tries `https` first. It falls back to
  plain `http` only for this computer, an address in a private range or
  a `.local` name; for a server anywhere else, plain `http` has to be
  typed out, since it would send your password unprotected.
- **Your user name and password** there.

The password is used to sign in and is not kept. What is kept, in your
desktop keyring or in a file only you can read where there is no keyring,
is the key the server gives back, until you sign out. Signing out also
tells the server to forget that key.

Signed in, you have the server's music: albums, artists, songs and
playlists in the library, search, favourites as likes, recently played,
making and changing playlists, lyrics the server has, and *Start radio*
through the server's instant mix. With *Add what I play to my history*
on, the server is told when a song starts. Audio is played as the server
stores it, without transcoding.

It needs Jellyfin 10.9 or newer. A server with a certificate your system
does not trust is refused, as a browser would refuse it.

> The Jellyfin source was written against Jellyfin's published API and a
> stand-in server, and **had not met a real Jellyfin server** when it was
> built (2026-12-24). If something does not work with yours, the
> [log and diagnostics page](index.md#the-log-and-diagnostics-page) and a
> bug report are the way forward.

## Subsonic

*Subsonic* is for a server that speaks the Subsonic API: Navidrome,
Gonic, Airsonic-Advanced and others. Switch it on and press **Sign in**;
the window asks for the server's address and your user name and password
there, with the same rule for addresses as [Jellyfin](#jellyfin) has.

Signed in, you have the server's music: newest, recently played and most
played albums on the home page, search, albums, artists, songs and
playlists in the library, stars as likes, making and changing playlists,
lyrics the server has (timed ones from a server with the OpenSubsonic
additions), and *Start radio* from the server's similar songs.

Things worth knowing:

- **Your password is never sent and never kept.** The Subsonic API signs
  every request with a value worked out from the password. azmusic works
  one such value out when you sign in and keeps that, in your desktop
  keyring or in a file only you can read. Whoever had it could use that
  server as you, and unlike a session it cannot be taken back: it holds
  until you change your password on the server. Signing out forgets it
  here.
- **A server that only takes the password itself is refused.** That is a
  server older than API version 1.13, Nextcloud Music, and an account
  the server checks against something like an LDAP directory. Ampache
  wants its separate "Subsonic password" or an API key in the password
  field.
- **Covers are fetched by azmusic and kept as files** under
  `~/.cache/azmusic/subsonic` (or `XDG_CACHE_HOME`), up to about 256 MB,
  each for a month. A cover's address on such a server has the sign-in in
  it, so it is never given to anything else. On a slow server a page may
  show some covers only the next time it is opened.
- **A play is counted when the song starts**, with *Add what I play to my
  history* on. A server set up to pass plays on to Last.fm or
  ListenBrainz passes that on too, a song skipped after a second
  included.
- **Low audio quality** asks the server to convert a song to 128 kbit/s
  as it sends it; seeking then only works within what has arrived.
  Normal and high play the file as it is.
- There is no dislike: it only takes a star back.

> The Subsonic source was written from the published descriptions of the
> Subsonic API and OpenSubsonic and tried against a stand-in server. It
> **had not met a real server** when it was built (2026-12-24).

## Tidal

Tidal needs a subscription and two things the other sources do not:
a program that plays its songs, and an application registered with Tidal.

**1. TIDAL Hi-Fi, version 9 or newer.** Tidal lets full songs be played
only by its own player.
[TIDAL Hi-Fi](https://github.com/Mastermindzh/tidal-hifi) is a separate
program that shows Tidal's web player in a window, and azmusic tells it
what to play. Install it from the AUR (`tidal-hifi-bin`), from Flathub
(`com.mastermindzh.tidal-hifi`) or from its own page, open it once and
sign in to Tidal there. azmusic does not download it, just as it does not
download yt-dlp. When it is missing or too old, a notice
[says so](index.md#when-something-is-missing).

**2. An application of your own.** Search, your library, likes and
playlists come from Tidal directly, and Tidal answers only applications
registered with it. azmusic comes with none. Sign in on
[developer.tidal.com](https://developer.tidal.com/dashboard), create an
application, and give it exactly this redirect address:

```text
http://127.0.0.1:28417/callback
```

and these scopes: `user.read`, `collection.read`, `collection.write`,
`playlists.read`, `playlists.write`, `search.read`. Then switch *Tidal*
on in azmusic's settings, paste the application's client ID into the
field there and press *Save*. Never use the ID of somebody else's
application.

Now press **Sign in**. Tidal's page opens in your web browser and azmusic
never sees your password. It keeps the key Tidal gives back, in your
desktop keyring or in a file only you can read, until you sign out.

If Tidal's page shows an error (11102) and no sign-in, look at the
redirect address again: it has to be the same to the last character, with
nothing after `/callback`. If it is, the trouble may be Tidal's. Since
July 2026 several people have written on [its developer
forum](https://github.com/orgs/tidal-music/discussions/337) that every
sign-in to their new application is refused like this, and by 24 December
2026 nobody had answered them.

Signed in, you have search, the pages of albums, artists and playlists,
your playlists, songs, albums and artists, likes, making and changing
playlists, and *Start radio*. There is no dislike: it only takes a like
back.

Things worth knowing:

- **TIDAL Hi-Fi's window opens when you play something from Tidal**, if it
  is not open yet, and stays open. It can start minimised: *General*, in
  its settings. The first song takes longer, while Tidal's page loads.
  Closing azmusic pauses it and leaves it open.
- **Both programs answer the media keys.** Switch off *MPRIS* under
  *Integrations* in TIDAL Hi-Fi's settings to leave them to azmusic. It
  also shows a notification for each song, unless you switch off
  *Notifications* under *General*.
- **Between two songs there are a few seconds**, and about the last second
  of a song is cut. TIDAL Hi-Fi does not say when a song ends, and would
  go on to the next one of the album by itself.
- **The sound quality is what you pick in TIDAL Hi-Fi's window.** Audio
  quality and speed in azmusic have no effect on songs from Tidal. The
  volume does, though a song may begin for a moment at the volume of
  Tidal's page.
- **What you press in TIDAL Hi-Fi's window counts.** Pause there and
  azmusic shows the song paused. Pick another song there while one plays,
  and azmusic goes on to the next in its queue.

If TIDAL Hi-Fi is there and azmusic says it does not answer, or cannot be
told what to play, look at *API* in its settings: *Web API* and *Playback
control* have to be on, as they are unless you changed them. With another
port than 47836 there, start azmusic with
`AZMUSIC_TIDAL_HIFI=http://127.0.0.1:<port>`.

> The Tidal source was written from Tidal's description of its API and
> from TIDAL Hi-Fi's source code. It **had met neither Tidal nor the real
> TIDAL Hi-Fi** when it was built (2026-12-24), only stand-ins for both.

> Tidal's terms for developers, which you accept when you register an
> application, do not allow its catalogue beside another service's without
> written approval. azmusic has no such approval and is not affiliated
> with Tidal; nor is TIDAL Hi-Fi. See
> [decision record 12](../adr/0012-tidal.md).
