# Music sources

azmusic plays from more than one place. *Settings* begins with **Music
sources**, a switch for each:

| Source | What it plays | Signing in |
|---|---|---|
| YouTube Music | The service's catalogue and, signed in, your library | [Your browser's cookies](signing-in.md) |
| Local files | Music in folders on this computer | None |
| Jellyfin | The music on a Jellyfin server of yours | The server's address, your user name and password |
| Subsonic | The music on a server that speaks the Subsonic API, such as Navidrome or Gonic | The server's address, your user name and password |
| Offline | The songs [saved on this computer](offline.md) and the offline playlists, which mix songs of every source | None |

YouTube Music is on to begin with and the others are off; Offline
switches itself on the first time a song is saved or an offline playlist
is made. A source that is
switched off is not shown and is asked nothing: with YouTube Music off,
azmusic makes no request to YouTube and does not look for yt-dlp. One
source always stays on.

With more than one switched on, a list at the top of the sidebar picks the
source whose home, search and library are on show. The sidebar only lists
what that source has: Local files has no *Explore*, for one. **The queue
can hold songs from all of them**, and a song that is playing goes on
playing when you look at another source. A song is liked at the source it
comes from, so a like button is only there for a song whose source has
likes and is signed in to.

Radio and autoplay come from the source of the song they start from,
where it has them: YouTube Music, Jellyfin and Subsonic do, Local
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

## Podcasts

The Podcasts source plays shows by the addresses of their feeds. **No
directory is searched**: azmusic asks the feeds you name and nobody
else, so no company learns what you look for or listen to.

- **Add a show** by pasting its feed's address into *Search* and
  pressing Enter. Most shows give the address on their own page as
  "RSS"; a page that names its feed works too. Words typed there search
  the shows you follow and their episodes.
- **Follow** it with the button on its page. The shows you follow are
  under *Library → Podcasts* and on *Home*, with their newest episodes.
  The same button, which then reads *Following*, lets go of it. A show
  whose feed has gone can still be opened from the library to let go
  of it.
- **An episode goes on where you left it.** How far you got is kept
  when you pause, play something else or close azmusic, and a few times
  a minute while it plays. An episode played to its end is marked played
  and begins from the start the next time. *Home* lists what you have
  begun under *Continue listening*.
- **New episodes** are looked for when Podcasts comes on show, and every
  half hour while it stays there; never while it is switched off or
  another source is on show. A feed that could not be reached is said
  under the source's switch in the settings, not in a notice.
- **Import the shows another program follows**: have it export them as
  an OPML file, then use *Import podcasts from a file...* under the
  source's switch in *Settings*. Nothing is asked of the shows' servers
  for that; their episodes are fetched when the source is next looked
  at, which is at once if it is on show.

Everything is kept on this computer, in
`~/.local/share/azmusic/podcasts`. Following and resuming also work at
any other source that says it keeps them; YouTube Music's podcasts are
not followed from azmusic.

## Tidal

Tidal is not built into azmusic. It is an add-on source, a separate
program with a repository of its own:
[azmusic-tidal](https://github.com/Azalea224/azmusic-tidal). Read what it
says of itself and of what using it risks before installing it.

azmusic does not download it. An add-on is installed as yt-dlp is, by a
package or by hand, into a folder of its own with a `source.toml` beside
the program, such as `~/.local/share/azmusic/sources/tidal`. Before it is
switched on, azmusic shows the notice the add-on gives, and keeps the
source off until you agree to it. An add-on runs with all your rights
and nothing confines it: installing one is trusting it. See
[decision record 14](../adr/0014-add-on-sources.md).
