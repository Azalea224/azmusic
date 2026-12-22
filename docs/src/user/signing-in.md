# Signing in

> **Status:** planned for milestone 3. This page describes the design.

You can search and play without signing in. Signing in adds your library,
your playlists, your likes and recommendations, and, with a Premium account,
higher-quality audio.

## Why there is no login page

azmusic has no embedded browser, and Google's sign-in for devices no longer
works for YouTube Music's interface. So azmusic signs in the way a browser
tab already has: with the cookies your browser holds after you log in there.

## Two ways to do it

**Import from your browser.** Log in to
[music.youtube.com](https://music.youtube.com) in Firefox or a Chromium-based
browser, then choose *Settings → Account → Import from browser* in azmusic
and pick the browser. azmusic reads only the cookies for YouTube.

**Use a cookies file.** Export your YouTube cookies to a `cookies.txt` file
with a browser extension made for that, then choose *Settings → Account →
Use a cookies file*.

## What azmusic does with the cookies

- They are stored in your desktop's keyring, not in a plain file.
- They are sent only to YouTube, and passed to yt-dlp so it can fetch audio
  as you.
- *Settings → Account → Sign out* deletes them.

Cookies expire. When they do, azmusic tells you and asks you to import them
again.
