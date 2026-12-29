# Signing in

> **Status:** built in milestone 3 and tried against a real account. It
> depends on parts of YouTube Music that change without notice; if it fails
> for you, please say so in an issue, with the message azmusic showed.

You can search and play without signing in. Signing in adds your library,
your playlists, your likes and your history, and makes Home yours.

## Why there is no login page

azmusic has no embedded browser, and Google's sign-in for devices no longer
works for YouTube Music's interface. So azmusic signs in the way a browser
tab already has: with the cookies your browser holds after you log in there.
azmusic never sees your password.

## How to do it

1. Log in to [music.youtube.com](https://music.youtube.com) in your browser.
2. In azmusic, press **Sign in** at the bottom of the sidebar. The window
   that opens has a button for each browser it found on this computer:
   press yours. Your name appears in the sidebar when it worked.

What that does is in [the next part](#reading-the-cookies-from-a-browser).
Where your browser is not listed, or you would rather not have it read,
use [a cookies file](#using-a-cookies-file).

## Reading the cookies from a browser

> **Status:** built in December 2026. It was tried against a made-up
> Firefox profile and against a stand-in for yt-dlp, and by nobody against
> a real browser or the real service. If it fails for you, please say so in
> an issue, with the message azmusic showed.

The browsers offered are the ones yt-dlp can read that have been used on
this computer: Firefox, Chrome, Chromium, Brave, Edge, Vivaldi, Opera and
Whale, each listed only when its folder of profiles is where yt-dlp looks
for it. The profile read is the one used most recently. A browser that is
not listed (LibreWolf, Zen, a Chromium installed as a Flatpak) cannot be
read this way: export [a `cookies.txt` file](#using-a-cookies-file) from it
instead.

What happens when you press the name:

- azmusic does not open the browser's store itself. It runs yt-dlp, which
  it needs anyway, as `yt-dlp --cookies-from-browser <browser> --cookies
  <file>` and with no address to fetch. yt-dlp reads the browser's
  cookies, writes them to the file and stops; nothing is asked of the
  network for it.
- For that moment the file holds every cookie the browser has, for every
  site. It is in a folder of its own under `$XDG_RUNTIME_DIR/azmusic` that
  only you can enter, and yt-dlp's working copy of the browser's store is
  put in the same folder. The folder is removed as soon as azmusic has
  picked YouTube's cookies out of the file, and also when reading fails
  or takes more than a minute and is given up. Were azmusic killed at
  that moment, it would stay until you log out.
- Only YouTube's cookies go any further, and they are then kept and used
  exactly as those from a file are.
- Chrome and its relatives keep their cookies encrypted, under a key in
  your desktop's keyring. yt-dlp asks the keyring for it, and the keyring
  may ask you for its password.

When it does not work, azmusic says which of these it was:

- **The browser is not signed in to YouTube Music.** Log in there first.
  Firefox writes its cookies down a little after you log in, so if you
  just did, close it and try again.
- **The key could not be read.** The keyring is not running, stayed
  locked, or is not the one the browser used. Unlock it, or export a file.
- **yt-dlp is missing or too old**, in the words the notice about it uses:
  see [when something is missing](index.md#when-something-is-missing).
- **The browser has no profile yt-dlp can find.**

Cookies read from the browser window you go on using stop working after a
while, as exported ones do: see
[below](#if-the-sign-in-stops-working-after-a-few-hours). Reading them
again is one press.

## Using a cookies file

1. Export the cookies for music.youtube.com to a `cookies.txt` file, with a
   browser extension made for that. The file should hold YouTube's cookies
   only; azmusic ignores any others it finds.
2. In azmusic, press **Sign in**, then **Use a cookies file instead**. Where
   no browser was found the window opens on this part.
3. Press **Choose file…** and pick the file in your desktop's file chooser.
   Typing the file's path works too.
4. Press **Sign in**. Your name appears in the sidebar when it worked.
5. Delete the `cookies.txt` file. azmusic has what it needs, and the file
   is as good as a password to your account while it lies around.

Instead of a file you can paste the cookies themselves: the value of the
`Cookie` header of a request your browser made to music.youtube.com, as its
developer tools show it.

## What azmusic does with the cookies

- They are kept in your desktop's keyring (GNOME Keyring, KWallet or
  another Secret Service), as an item named "azmusic: ytmusic". On a desktop
  with no keyring they are kept in a file only you can read,
  `~/.local/state/azmusic/secrets/`.
- They are sent only to YouTube Music, when azmusic asks it for something,
  and to YouTube's own address for counting plays if you leave
  [adding to your history](#your-history) switched on.
- They are **not** given to yt-dlp, the program that finds each song's
  audio, unless you switch that on: see
  [fetching audio with your sign-in](#fetching-audio-with-your-sign-in).
- **Sign out**, the button at the bottom right of the sidebar, asks once
  and then deletes them. If the keyring stayed locked or could not be reached at
  that moment, its copy stays in it: azmusic does not use that copy again,
  and removes it the next time you sign in and out with the keyring
  unlocked. You can also delete the item in your keyring's own program.

Cookies expire, and logging out in the browser ends them at once. azmusic
then says your sign-in is no longer accepted; sign in again with a fresh
export.

## Fetching audio with your sign-in

Out of the box, azmusic finds each song's audio as nobody in particular,
signed in or not. Two things need more than that:

- songs and versions that only YouTube Music Premium members may hear;
- an address YouTube has stopped trusting. It then answers "Sign in to
  confirm you're not a bot", which azmusic shows as "sign in to use
  this". It happens on VPNs and hosting providers, and after many requests
  in a short time.

**Fetch audio with my sign-in** makes azmusic give your cookies to yt-dlp
for each song. It is in **Settings → Sources**, under YouTube Music: press
its line to see it. It is off until you switch it on,
and does nothing while you are signed out.

What that means:

- For each song, the cookies are written to a file only you can read, in
  `$XDG_RUNTIME_DIR/azmusic` (usually `/run/user/<your id>/azmusic`, which
  is kept in memory and gone when you log out). The file is removed when
  yt-dlp has answered. Were azmusic killed at that moment, it would stay
  until you log out.
- yt-dlp is a separate program that you install and update yourself. With
  the switch on, it acts as your account.
- yt-dlp's own documentation warns that an account used this way can be
  rate-limited, and in rare cases suspended, if it makes very many
  requests. azmusic asks about one song at a time, and only about the song
  you stop at and the one after it.
- It is what Premium's higher [audio quality](index.md#audio-quality)
  needs: without it, *High* plays the same as *Normal*.

> Built in December 2026 and tested against a stand-in for yt-dlp. It has
> not yet been tried against the real service.

## If the sign-in stops working after a few hours

Google replaces a session's cookies every so often while a browser has
that session open, and the copies taken earlier then stop working. So
cookies exported from the browser window you go on using do not last.

Export them from a session no browser will use again:

1. Open a private window (or a browser profile made for this), and log in
   to music.youtube.com there.
2. Export the cookies from that window.
3. Close the window **without logging out**. Logging out would end the
   session; closing leaves it alive with azmusic as its only user.

A sign-in made this way keeps working until the cookies expire or you
end the session from your Google account's list of devices.

Setting `AZMUSIC_SECRETS=file` keeps the cookies in the private file even
where there is a keyring, and `AZMUSIC_SECRETS=memory` keeps them only
until azmusic closes.

## What signing in adds

- **Library** in the sidebar: your playlists, songs, albums, artists, liked
  songs and history. A long list comes in parts, the next as you get near
  its end. **Play**, **Shuffle** and **Save for offline** at the top take
  what is on the page so far.
- A heart on every song and in the player bar, to like a song or take the
  like back. On a row there is a thumb pointing down beside it to dislike
  the song, which shows when you point at the row and stays while the song
  is disliked. **Dislike** is in the song's menu too, and for what is
  playing in the **…** menu of the player bar. Pressing the one that
  is set takes the rating back, and a song is never both.
- Your playlists in the window that [**Add to
  playlist…**](index.md#adding-a-song-to-a-playlist) in a song's menu
  opens, and **Remove from this playlist** in the menu of a song on the
  page of a playlist you made.
- [Making, renaming and deleting playlists](#your-playlists).
- [Your history](#your-history): what you play in azmusic is added to it,
  unless you switch that off.

> Disliking, making, renaming and deleting playlists, and adding to your
> history were built in December 2026 from what the service's own web
> page is known to send, and tested against a stand-in. **None of them
> has been tried against a real account yet.** If one fails for you,
> please say so in an issue, with the message azmusic showed.

## Your playlists

- **New playlist**, on the *Playlists* part of the library, asks for a
  title, an optional description, and who may see it: only you (which is
  what it starts as), anyone with the link, or anyone. **New
  playlist…** under the service's name in a song's *Add to playlist…*
  window does the same and puts the song in it.
- **Rename…** and **Delete…** are behind the **…** button at the top of a
  playlist you made. They are not offered for anyone else's playlist, or
  for the lists the service keeps for you, such as your liked songs.
- Deleting asks first, by the playlist's name. It deletes the playlist
  from your YouTube Music library, not just from azmusic, and cannot be
  undone.

A title may be up to 150 characters and may not contain `<` or `>`.

The service's own lists take a while to catch up with a change. azmusic
shows a new playlist, a new title and a deletion at once and keeps
showing them for ten minutes, whatever the service's list says meanwhile.
A new playlist's own page may still fail to open for the first few
moments.

## Your history

**Settings → Playback → Add what I play to my history** is
on unless you switch it off. While it is on and you are signed in,
azmusic tells YouTube Music about each song when it starts playing, the
way the service's own player does. The song then shows in your history,
there and in azmusic's *History*, and counts towards what the service
suggests to you.

What that means:

- For each song that starts, azmusic asks YouTube Music about the song
  once, as you, and then requests the address the answer names for
  counting the play, once, with your cookies. That address is on
  `s.youtube.com`, `music.youtube.com` or `www.youtube.com`; azmusic
  requests no other, and never writes the address to its log.
- A song you skip past before it starts is not counted. Pausing,
  resuming and seeking do not count it again. A song on repeat counts
  each time it starts over.
- Nothing is told while you are signed out, and nothing at all with the
  switch off: no request of either kind is made.
- If telling the service fails, the music goes on and nothing is shown;
  the song is then missing from your history.
- This is separate from *Fetch audio with my sign-in*: your cookies are
  not given to yt-dlp for it.
