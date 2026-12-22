# Signing in

> **Status:** built in milestone 3, and not yet proven. It works against the
> made-up account of `azmusic --demo` (the word to sign in with there is
> `demo`). Nobody has signed in to YouTube Music with it yet; if it fails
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
   **Choose file...** and pick the file. Typing the file's path works too.
4. Press **Sign in**. Your name appears in the sidebar when it worked.
5. Delete the `cookies.txt` file. azmusic has what it needs, and the file
   is as good as a password to your account while it lies around.

Instead of a file you can paste the cookies themselves: the value of the
`Cookie` header of a request your browser made to music.youtube.com, as its
developer tools show it.

Reading the cookies straight from a browser, without a file, is not built.

## What azmusic does with the cookies

- They are kept in your desktop's keyring (GNOME Keyring, KWallet or
  another Secret Service), as an item named "azmusic: ytmusic". On a desktop
  with no keyring they are kept in a file only you can read,
  `~/.local/state/azmusic/secrets/`.
- They are sent only to YouTube Music, when azmusic asks it for something.
- They are **not** given to yt-dlp. Audio is fetched the same way signed in
  or out, so signing in does not yet bring Premium's audio quality.
- **Sign out**, in the sidebar, deletes them.

Cookies expire, and logging out in the browser ends them at once. azmusic
then says your sign-in is no longer accepted; sign in again with a fresh
export.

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
