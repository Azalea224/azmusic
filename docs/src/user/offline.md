# Saving songs and offline playlists

azmusic can keep a song as a file on this computer, so that it plays with
no network, and it can keep playlists of its own that mix songs from
every source.

## Saving a song

Open a song's menu (right-click, or the three dots) and pick **Save for
offline**. An album or a playlist has **Save for offline** at its top,
which saves every song on the page.

A song that is saved carries a small mark in every list. It is still the
same song: it can be liked, starts a radio and leads to its artist and
album as before, when there is a network. When it is its turn to play,
azmusic opens the file and asks the service nothing.

Songs are saved one at a time, with a short pause between two. A line in
the sidebar says how far it has got, and **Cancel** stops it. If three
songs of one source in a row cannot be saved, the rest of that source's
songs are not tried: something is wrong that trying again would not
mend, and a service that is refusing this computer should not be asked
over and over. Songs of the other sources go on being saved.

**Remove saved copy** in the song's menu deletes the file. The song stays
wherever it was listed.

## What each source needs

| Source | Saved with | What you need |
|---|---|---|
| YouTube Music | yt-dlp, which playback needs anyway | To be [signed in](signing-in.md) |
| Jellyfin | The server's own download | To be signed in, and an account the server lets download |
| Subsonic | The server's own download | To be signed in, and an account the server lets download |
| Tidal | [streamrip](https://github.com/nathom/streamrip), a separate program | streamrip 2.2 or newer, signed in to Tidal by you |
| Local files | Nothing: they are files already | |

Saving is only offered for a song whose source can save right now. A
YouTube Music song has no **Save for offline** while nobody is signed in,
and a Tidal song has none until streamrip is installed.

### YouTube Music

Saving from YouTube Music **always asks YouTube as your account**, even
with *Fetch audio with my sign-in* switched off, and needs no paid plan.
azmusic says so the first time and saves nothing until you press
**Save**; **Not now** drops the songs that waited, and you are asked
again the next time.

YouTube's terms do not allow downloading outside its own apps. People
who save with yt-dlp report that an account is at little risk short of
saving hundreds of songs an hour for days, and that what follows is
nearly always a block that passes. azmusic saves one song at a time for
that reason. The decision is yours.

What is saved is the audio as YouTube sends it, usually Opus in a `.webm`
file, at the quality chosen in the settings. *High*, which is what
azmusic starts with, asks for the best stream there is. Without a
Premium membership that is Opus at about 130 kbit/s, which yt-dlp's own
lists call "medium": nothing better is given out, whatever is asked for.
With one it is 256 kbit/s.

### Tidal and streamrip

azmusic does not save from Tidal itself. It starts
[streamrip](https://github.com/nathom/streamrip), which you install,
update and sign in to Tidal yourself:

1. Install streamrip 2.2 or newer, from your distribution or with
   `pipx install streamrip`.
2. Run `rip search tidal track hello` once in a terminal and open the
   address it gives. That signs streamrip in; it keeps the sign-in in its
   own settings.

azmusic hands streamrip the song's number, a folder and a quality, and
nothing about your account. It never downloads streamrip and looks for it
only to know whether to offer saving. The Tidal application you
registered for azmusic plays no part in it, and TIDAL Hi-Fi is not
needed.

A Tidal song that is saved plays in azmusic itself, from the file, and
not in TIDAL Hi-Fi: it is gapless and can be played at any speed.

At *High* azmusic asks streamrip for FLAC as on a CD, at *Normal* for
AAC at 320 kbit/s and at *Low* for the smallest there is. **streamrip
2.2 often brings AAC where FLAC was asked for**, also for a subscriber
whom Tidal gives lossless: Tidal has changed the form it hands lossless
songs out in, streamrip cannot read the new one, and it then fetches the
next lower quality as if nothing were wrong (its
[issue 974](https://github.com/nathom/streamrip/issues/974), open in
December 2026). azmusic cannot get around that. It keeps the song, which
is an `.m4a` file then, and tells you so once for each lot of songs you
save. A newer streamrip that reads the new form will bring FLAC with no
change to azmusic, unless Tidal also holds the way streamrip signs in (a
code typed at Tidal's page) to AAC, as the makers of another client say
it does; that could not be tried here.

streamrip is not Tidal's program and Tidal has not approved it. It
contains an application id of its own and can decrypt files Tidal sends
encrypted; azmusic does neither. Tidal's terms do not allow keeping
copies of its catalogue. Whether to use it is yours to decide. What
azmusic tells streamrip has met streamrip 2.2.0 itself, with no network
and no account. A whole save from Tidal has only been made by someone
else, whose song came as an `.m4a` file, most likely for the reason
above; that run was not seen from here. If a save fails,
running `rip url` with the song's Tidal address in a terminal shows why.

### Jellyfin and Subsonic

The file is the one the server has, untouched, whatever quality is set.
A server whose owner has switched downloads off for your account refuses,
and azmusic says so.

## Offline playlists

An offline playlist is kept on this computer only. No service knows of
it, and it can hold songs from every source side by side: a song from
YouTube Music, one from your Jellyfin server and a file from your music
folder.

- **Add to offline playlist...** in any song's menu puts the song in one,
  or in a new one.
- **Copy to offline playlist** at the top of an album or a playlist makes
  one from everything on the page.
- Adding a song also saves it, where its source can save. A song whose
  source cannot, or whose save failed, is listed all the same and plays
  from its source.
- Taking a song out of an offline playlist, or deleting the playlist,
  deletes no file.

## The Offline source

The saved songs and the offline playlists are shown as one more [music
source](sources.md), **Offline**. It appears in the list at the top of
the sidebar the first time you save something, and can be switched off
and on in *Settings → Music sources* like the others. Its library has the
playlists and every saved song; its search looks through both.

## Where the files are

In `~/.local/share/azmusic/offline` (or under `XDG_DATA_HOME`): the songs
in `files`, named after artist and title, and the list of what is saved
in `library.json`. They are ordinary audio files that you can copy
elsewhere. A file that is deleted there is noticed the next time the song
plays, which then comes from its source again.

*Settings → Offline* shows how many songs are saved and how much room
they take, and sets the quality to save at.

## Good to know

- Covers are saved with the songs. Lyrics, comments and radio still need
  a network.
- A song from YouTube Music has no tags inside its file; azmusic keeps
  its title and artist in its own list.
- What waits to be saved is forgotten when azmusic closes. Ask for it
  again.
- A song played from its file is still reported to its service as played
  when you are signed in and *Add what I play to my history* is on.
