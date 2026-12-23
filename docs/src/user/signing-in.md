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
2. Export the cookies for that site to a `cookies.txt` file, with a browser
   extension made for that. The file should hold YouTube's cookies only;
   azmusic ignores any others it finds.
3. In azmusic, press **Sign in** at the bottom of the sidebar, press
   **Choose file...** and pick the file in your desktop's file chooser.
   Typing the file's path works too.
4. Press **Sign in**. Your name appears in the sidebar when it worked.
5. Delete the `cookies.txt` file. azmusic has what it needs, and the file
   is as good as a password to your account while it lies around.

Instead of a file you can paste the cookies themselves: the value of the
`Cookie` header of a request your browser made to music.youtube.com, as its
developer tools show it.

If the browser is on the same computer, azmusic can also fetch them out of
it, with no file and nothing to paste: see the next part.

## Reading the cookies from a browser

> **Status:** built in December 2026. It was tried against a made-up
> Firefox profile and against a stand-in for yt-dlp, and by nobody against
> a real browser or the real service. If it fails for you, please say so in
> an issue, with the message azmusic showed.

1. Log in to [music.youtube.com](https://music.youtube.com) in your browser.
2. In azmusic, press **Sign in**, and under **Read from a browser** press
   the browser's name.

The browsers offered are the ones yt-dlp can read that have been used on
this computer: Firefox, Chrome, Chromium, Brave, Edge, Vivaldi, Opera and
Whale, each listed only when its folder of profiles is where yt-dlp looks
for it. The profile read is the one used most recently. A browser that is
not listed (LibreWolf, Zen, a Chromium installed as a Flatpak) cannot be
read this way: export a `cookies.txt` file from it instead.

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

## What azmusic does with the cookies

- They are kept in your desktop's keyring (GNOME Keyring, KWallet or
  another Secret Service), as an item named "azmusic: ytmusic". On a desktop
  with no keyring they are kept in a file only you can read,
  `~/.local/state/azmusic/secrets/`.
- They are sent only to YouTube Music, when azmusic asks it for something.
- They are **not** given to yt-dlp, the program that finds each song's
  audio, unless you switch that on: see
  [fetching audio with your sign-in](#fetching-audio-with-your-sign-in).
- **Sign out**, in the sidebar, deletes them.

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

**Settings → Playback → Fetch audio with my sign-in** makes azmusic give
your cookies to yt-dlp for each song. It is off until you switch it on,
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
  songs and history.
- A heart on every song and in the player bar, to like a song or take the
  like back.
- **Add to playlist...** in a song's menu, and **Remove from playlist** on
  the songs of a playlist you made.

Not there yet: creating, renaming and deleting playlists, disliking, and
telling the service what you played. Songs you play in azmusic do not
appear in your YouTube Music history.
