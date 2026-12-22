# Signing in

> Built in milestone 3. If it fails for you, please open an issue.

You do not need to sign in to search and play. Signing in adds your library,
playlists, likes and history.

azmusic has no login page, because it has no built-in browser. Instead it
uses the cookies your browser already holds after you log in to
[music.youtube.com](https://music.youtube.com). It never sees your password.

1. Log in to music.youtube.com in your browser.
2. Export the cookies for that site to a `cookies.txt` file with a browser
   extension made for that.
3. In azmusic, press **Sign in** at the bottom of the sidebar, choose the
   file and press **Sign in**.
4. Delete the `cookies.txt` file.

The cookies are kept in your desktop's keyring (or, where there is none, in
a file only you can read) and sent only to YouTube Music. **Sign out**
deletes them. They expire now and then; azmusic then asks you to sign in
again.

If that happens within hours, the cookies were exported from a browser
window you went on using: Google replaces a session's cookies while a
browser has it open, and earlier copies stop working. Log in in a private
window, export from there, and close the window without logging out.

The cookies are not given to yt-dlp unless you switch on **Fetch audio
with my sign-in** in the settings. That is for what only Premium members
may hear, and for when YouTube answers "sign in to use this" because it
has stopped trusting your address. The user guide says what it involves.

Reading the cookies straight from a browser is not built yet.

More detail:
[Signing in, in the user guide](https://github.com/Azalea224/azmusic/blob/main/docs/src/user/signing-in.md).
