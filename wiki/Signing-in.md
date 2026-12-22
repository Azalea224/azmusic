# Signing in

> Planned for milestone 3. This page describes how it will work.

You do not need to sign in to search and play. Signing in adds your library,
playlists, likes and recommendations.

azmusic has no login page, because it has no built-in browser. Instead it
uses the cookies your browser already holds after you log in to
[music.youtube.com](https://music.youtube.com).

**Import from your browser**

1. Log in to music.youtube.com in Firefox or a Chromium-based browser.
2. In azmusic, open *Settings → Account → Import from browser*.
3. Pick the browser.

**Or use a cookies file**

1. Export your YouTube cookies to a `cookies.txt` file with a browser
   extension made for that.
2. In azmusic, open *Settings → Account → Use a cookies file*.

The cookies are kept in your desktop's keyring and sent only to YouTube.
*Sign out* deletes them. They expire now and then; azmusic will ask you to
import them again.

More detail:
[Signing in, in the user guide](https://github.com/Azalea224/azmusic/blob/main/docs/src/user/signing-in.md).
