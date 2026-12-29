# Music sources

azmusic plays from more than one place. *Settings → Sources* has a switch
for each:

| Source | What it plays | Signing in |
|---|---|---|
| YouTube Music | The service's catalogue and, signed in, your library | [Your browser's cookies](signing-in.md) |
| Local files | Music in folders on this computer | None |
| Jellyfin | The music on a Jellyfin server of yours | The server's address, your user name and password |
| Emby | The music on an [Emby server](#emby) of yours | The server's address, your user name and password |
| Subsonic | The music on a server that speaks the Subsonic API, such as Navidrome or Gonic | The server's address, your user name and password |
| Lyrion Music Server | The music library of a [Lyrion Music Server](#lyrion-music-server) of yours | The server's address, and a user name and password only if the server asks for them |
| UPnP/DLNA | The music on a [media server on your network](#upnpdlna-media-servers) | None: you pick the server from the ones found |
| Internet radio | [Radio stations](#internet-radio) from the Radio Browser directory | None |
| Podcasts | [Podcasts](#podcasts) by their feeds' addresses | None |
| Internet Archive | The [live music archive and the netlabels](#internet-archive) of the Internet Archive | None |
| Offline | The songs [saved on this computer](offline.md) and the offline playlists, which mix songs of every source | None |

YouTube Music is on to begin with and the others are off; Offline
switches itself on the first time a song is saved or an offline playlist
is made. A source that is
switched off is not shown and is asked nothing: with YouTube Music off,
azmusic makes no request to YouTube and does not look for yt-dlp. Only a
song of it that is still in the queue, or in an offline playlist, is
asked for when its turn comes. One source always stays on. What a source has to set up is under its line in
the settings: press the line to see it.

The button at the top of the sidebar names the source whose home, search
and library are on show. Press it to pick another of those that are
switched on; one with *Sign in again* beside it no longer takes your
sign-in. **Manage sources…** at the foot of that list opens *Settings →
Sources*. Each source is found where you left it: the page you had
open and how far down it you were, the ones to go back to and what you
had searched for, until azmusic is closed. Opening the settings leaves
the page you were on, so a source you leave from there opens at its
first page the next time.

The sidebar only lists
what the source has: Local files has no *Explore*, for one. **The queue
can hold songs from all of them**, and a song that is playing goes on
playing when you look at another source. A song is liked at the source it
comes from, so a like button is only there for a song whose source has
likes and is signed in to.

Radio and autoplay come from the source of the song they start from,
where it has them: YouTube Music, Jellyfin, Emby and Subsonic do, Local
files does not.
Lyrics from NetEase and LRCLIB, Discord and the media keys work with every
source. On Discord, a song with no public page of its own (a local file, a
song on your server) shows its title and artist and no cover: a cover's
address would be your own server's.

## Add-on sources

A music source can also be a program of its own, installed after azmusic:
an *add-on source*. *Settings → Sources* lists the ones azmusic knows of and does not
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
only looks at files that changed. Switched off, no folder is looked
through, and a song that is still in the queue plays on from what was
read before. Nothing about your files leaves the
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

## Emby

The Emby source is the Jellyfin one speaking to an Emby server, which
Jellyfin began as: switch **Emby** on, press **Sign in**, and give the
server's address, your user name and your password. As with Jellyfin the
password is used once and not kept; what is kept is the key the server
gives in return.

What works is what works with Jellyfin: home, search, albums, artists and
playlists, favourites, making and changing playlists, a radio from a
song, and telling the server what was played. Two things are missing,
because Emby sells them as Emby Premiere:

- **Songs cannot be saved** to play offline.
- **No lyrics** come from the server. Lyrics from NetEase and LRCLIB work
  as with every source.

> The Emby source was written from Emby's published API and a stand-in
> server, and **has never met a real Emby server** (2026-12-26). If
> something does not work with yours, the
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
> Subsonic API and OpenSubsonic. On 26 December 2026 it was tried against
> Navidrome, Gonic, Koel, Ampache and Funkwhale, each with a small
> made-up library: [what worked on each](subsonic-servers.md).

## Lyrion Music Server

*Lyrion Music Server* is for the server that was Logitech Media Server
and SqueezeCenter before. azmusic uses it as a place music comes from; it
controls none of the server's players. Switch it on and press **Sign
in**. The window asks for:

- **The server's address**, such as `192.168.1.20:9000`, with the same
  rule for addresses as [Jellyfin](#jellyfin) has: plain `http` is tried
  unasked only for this computer, an address in a private range or a
  `.local` name.
- **A user name and a password, only if the server asks for them.** Most
  servers ask nobody who they are: leave both empty, and what is typed
  there anyway is neither sent nor kept. A server whose owner has set a
  password says so when you try without one.

**A password is kept as it is.** Lyrion has no other kind of sign-in: no
key the server gives out to keep in the password's place. So for a
server that asks for one, azmusic keeps the address, the user name and
the password itself, in your desktop keyring or in a file only you can
read where there is no keyring, until you sign out, and sends the
password to that server with every request, the audio's included. The
sign-in window says so before you type it. A password goes over plain
`http` only to this computer, an address in a private range or a
`.local` name; to a server anywhere else it goes over `https` or not at
all, whatever is typed in front of the address.

Signed in, you have the server's music: recently added and other albums
on the home page, search, playlists, songs, albums and artists in the
library, favourites as likes under *Liked*, making and changing
playlists, lyrics the server has, and [saving](offline.md). A song is
played as the file the server has. A song that is a part of a longer
file, as a cue sheet has it, is played as an MP3 the server makes of
that part, and cannot be saved.

It has no radio and no list of what was played, and there is no dislike:
it only takes a favourite back.

> The Lyrion source was written against Lyrion Music Server 9.1.1, whose
> replies its tests read, and tried with that one server. It **has met
> no other version and no other server** (2026-12-26).

## UPnP/DLNA media servers

*UPnP/DLNA* plays the music of a media server on your own network: a
NAS, a router with a disk, MiniDLNA and the like. Such a server has no
accounts, so there is no user name and no password; "signing in" is
picking the server. Switch *UPnP/DLNA* on and press **Sign in**:

- azmusic **looks for media servers on your network** and lists the ones
  that answered, each with its name and the address it answered from.
  Press one to use it. **Look again** searches once more.
- A server that answers no search can be **given by its address** in the
  field under the list: a computer's address, such as `192.168.1.20`,
  or the whole address of the server's description.

A look is a question sent to every device on your network, so azmusic
sends one only when the sign-in window opens and when you press *Look
again*: never as it starts, and never while the source is switched off.
Which server you picked is kept until you sign out, and if the server
has moved to another address when azmusic next needs it, it is searched
for by its own id, once.

The home page is the server's top folders, and a folder opens to what is
in it, down to the songs. The library has *Albums*, *Artists*,
*Playlists* and *Songs*, and there is search; all of those are the
server's own search, so a server that cannot search has folders only.
Only sound is listed, whatever else the server holds.

There are no likes, no playlists of your own, no radio and no saving
here. Everything is asked of the server at the address it was found at
and nowhere else: an address a server names on another machine is
dropped, a song's audio and a cover included.

> The UPnP/DLNA source was written from the UPnP Device Architecture and
> the ContentDirectory service description. It **has met one real
> server**: MiniDLNA 1.3.3, in a container on the computer it was
> written on (2026-12-26), and no device on a real network. The window's
> list of servers was tried only against stand-ins on that computer.

## Internet radio

Switch **Internet radio** on for radio stations from
[Radio Browser](https://www.radio-browser.info/), a directory kept by
volunteers. There is nothing to sign in to.

- **Home** lists the stations most listened to and most voted for, and
  those popular in your country, which azmusic takes from your system's
  language setting and sends to the directory as two letters.
- **Search** finds stations by name. Under *Explore*, **Genres &
  countries** lists stations by either.
- **The heart keeps a station.** Kept stations are in the library and at
  the top of the home page, and are stored on this computer, so they
  play even when the directory cannot be reached.

A station is a broadcast, not a song: it has no length, so the player
shows **Live** where the length would be, the seek bar does nothing, and
it plays at normal speed whatever speed is set. Nothing plays after it by
itself; pick what comes next. If a station stops sending, azmusic stops
and says so, and starting it again loads it afresh.

With *Add what I play to my history* on, the directory is told when you
start a station, which is how it counts listeners; it counts one a day
for each station from one address. Switch that setting off and it is told
nothing.

> Seen working against a stand-in for the directory. **No real station
> had been played** when it was built (2026-12-26), and the title of the
> song a station is playing is not shown.

## Internet Archive

Switch **Internet Archive** on for two collections of
[archive.org](https://archive.org/): the **live music archive**,
concert recordings put there with the bands' leave, and the
**netlabels**, releases their labels gave away. Nothing else of the
archive is searched or played, since what may be done with the rest
differs from item to item. There is nothing to sign in to.

Home, search, an artist's page and a recording's page work. A recording
plays as the MP3 the archive made of it. Most can be saved to play
offline; one the archive marks as for listening only plays and is not
saved.

The archive's terms say its collections are offered for scholarship and
research. The recordings are for listening, not for selling or passing on
as your own.

> Tried once against the real archive when it was built (2026-12-26):
> home, a search, an artist and three recordings, each played for a
> moment.

## Podcasts

The Podcasts source plays shows by the addresses of their feeds. **No
directory is searched**: azmusic asks the feeds you name and nobody
else, so no company learns what you look for or listen to.

- **Add a show** by pasting its feed's address into *Search* and
  pressing Enter. Most shows give the address on their own page as
  "RSS"; a page that names its feed works too. Words typed there search
  the shows you follow and their episodes. An address typed without
  `https://` is asked with encryption; if the show is only to be had
  without, put `http://` in front of it yourself.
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
- **New episodes** are looked for when Podcasts comes on show, and about
  every half hour while it stays there; never while it is switched off or
  another source is on show. A feed that could not be reached is said
  under the source's name in the settings, not in a notice.
- **Import the shows another program follows**: have it export them as
  an OPML file, then press the source's line in *Settings → Sources* and
  use *Import...*. Nothing is asked of the shows' servers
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
