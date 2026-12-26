# Subsonic servers that were tried

Many music servers speak the Subsonic API, each in its own way. These were
run on 26 December 2026 with a small made-up library, and azmusic's
Subsonic source was put through everything it can do on each. A server
that is not listed may work as well; it was not tried.

| Server | Version | How it went |
|---|---|---|
| [Navidrome](#navidrome) | 0.66.0 | Everything works |
| [Gonic](#gonic) | 0.23.0 | Everything works but radio, which was tried without Last.fm |
| [Koel](#koel) | 10.0.0, without Koel Plus | Works; no radio |
| [Ampache](#ampache) | 8.5.0 | Works; needs some setting up |
| [Funkwhale](#funkwhale) | 2.0.18 | Plays and browses; no saving, lyrics or radio |

"Everything" is: signing in, the home page, search, album and artist
pages, the library, covers, likes, making and changing playlists, lyrics,
radio, playing at full and at low quality, counting plays, and saving a
song to play offline. The tests were made on one computer, with no
encryption in between and with nineteen short songs.

## The password to type

azmusic never sends your password. It sends a digest made from it, which
a server can only check if it knows the password itself. Servers that
store your password so that nobody can read it back therefore have a
second one, for apps like azmusic:

| Server | User name | Password |
|---|---|---|
| Navidrome, Gonic | The one you sign in to the server with | The one you sign in to the server with |
| Ampache | Your user name | The *Subsonic Password* you set on your account page, or your API key |
| Funkwhale | Your user name, without the server's name | The Subsonic password you ask for in your settings |
| Koel | Your e-mail address | The key on the *Subsonic* tab of your profile |

If azmusic says that the server does not take your user name and
password although they are right, this is the likely reason.

A server that can only be signed in to by sending it the password itself
does not work with azmusic. None of these five is one.

## Navidrome

Nothing to set up. Radio, which plays songs like the one you started
from, worked with no other service connected.

## Gonic

Nothing to set up. Radio found nothing: Gonic asks Last.fm for similar
songs, and the one that was tried had no Last.fm key.

## Koel

The Subsonic API is part of the free edition. In Koel, open your profile,
go to the *Subsonic* tab and copy the key; in azmusic, sign in with your
e-mail address and that key.

- Koel offers no similar songs, so there is no radio.
- Koel 10.0.0 stored its covers as AVIF pictures. azmusic shows them if
  your system's Qt can read that format, which needs an extra plugin
  (KDE's image formats have it), and shows a plain tile otherwise.
- Whoever runs the server can switch downloads off. Songs then play but
  cannot be saved.

## Ampache

- **Set a Subsonic password.** It is on your account page in Ampache;
  your ordinary password does not work. An API key does, in the same
  field.
- **The Subsonic API must be on.** It was on in a new installation.
- **The server must be able to reach itself.** Ampache fetches each song
  from its own web address before it passes it on. In a container whose
  port has another number outside than inside it cannot, and every song
  fails to play while everything else works. Whoever runs the server can
  check this with a web request from inside it.
- **Low quality needs transcoding switched on** in Ampache's
  configuration; without it the original is sent.
- **With transcoding on, saved songs may be converted too.** Ampache then
  converted songs whatever quality azmusic asked for, saved ones
  included. azmusic says so when it happens.
- **Radio** needs `show_similar` switched on in Ampache's configuration.
  With it on, none was found for the made-up songs, so that radio works
  was not seen.
- Ampache's own lists, such as *Song 5\* (System)*, are among your
  playlists and cannot be changed.
- A playlist's description is not kept.

## Funkwhale

Ask for a Subsonic password in your Funkwhale settings, and sign in with
that. If the server's administrator has switched the Subsonic API off,
azmusic says that there is no Subsonic server at that address.

Funkwhale has only a part of the API:

- **Songs cannot be saved**: it has no downloads for apps.
- **No lyrics and no radio.**
- **Likes are kept, but shown only in the *Liked* list.** Elsewhere a
  liked song looks as if it were not, because Funkwhale does not say.
- On the home page, *Recently played* is really the albums released last,
  and *Played most* is in no particular order: Funkwhale answers both
  that way.
