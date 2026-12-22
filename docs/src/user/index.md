# User guide

> **Status:** searching, playing, the queue, radio, media keys, the tray
> icon, album, artist and playlist pages, signing in, themes and the
> settings are built, in development builds only. This guide describes how
> azmusic will work at 1.0 and is filled in as each milestone lands.

azmusic is a music player for YouTube Music that runs as a normal desktop
application. It does not embed a web browser: the interface is drawn by the
application, and audio is played by its own player.

## What you can do

| Feature | Available from |
|---|---|
| Search and play a track | Milestone 1 |
| Queue, radio, media keys, tray icon | Milestone 2 |
| Album, artist and playlist pages; home and explore | Milestone 3 (built) |
| Sign in; your library, likes and playlists | Milestone 3 (built) |
| Themes and the settings | Milestone 4 (built) |
| Plugins: lyrics overlay, sleep timer | Milestone 5 |
| Discord Rich Presence, global shortcut, start at login | Milestone 6 |

## Searching and browsing

A search finds songs, albums, artists and playlists together. The buttons
under the search field narrow it to one kind. Choosing a song plays it;
choosing anything else opens its page.

An album's or a playlist's page lists its songs, with **Play**, **Shuffle**
and **Add to queue** at the top. An artist's page lists their top songs,
albums and singles, each of which opens in turn. The arrow at the top left,
Alt+Left or a mouse's back button goes back. A page you opened in the last
five minutes is shown as it was then, without asking YouTube Music again;
press F5 to fetch it afresh.

A song's menu has *Go to artist* and *Go to album*, and so do the title and
the artist's name in the player bar.

## The queue, radio and autoplay

The **⋯** button on a song (or a right click) opens its menu: *Play next*,
*Add to queue* and *Start radio*, which plays the song and then songs like
it. The queue button at the right of the player bar opens the queue, where
a song's menu jumps to it, moves it up or down, or removes it.

The shuffle button in the player bar mixes the songs that follow the one
playing. Switching it off puts them back in their order.

With **Autoplay** on, azmusic adds similar songs when the last song in the
queue starts, so the music does not stop. Switch it off on the queue page
to stop at the end.

## The tray icon and the window

If your desktop has a system tray, azmusic puts an icon in it. Clicking it
shows or hides the window, and its menu can play, pause, skip, open the
settings and quit.
Closing the window then leaves azmusic playing in the tray; choose *Quit*
in the tray menu to stop it. On a desktop without a tray, closing the
window quits.

Starting azmusic a second time brings the running window forward instead
of opening another.

## Settings

*Settings*, at the bottom of the sidebar and in the tray icon's menu, has:

- **Theme.** *System* follows your desktop's Qt colours and *Portal* its
  light or dark setting, both while azmusic runs; then come the built-in
  themes and any [theme files](../themes/index.md) of your own. Each is
  drawn in its own colours, and choosing one restyles the window at once.
- **Accent colour**: the theme's own, one you pick, or your desktop's
  where it has one.
- **Text size**: small, medium or large.
- **Keep playing in the tray when the window is closed**, and **Start
  hidden in the tray**. Both need a tray icon to come back from, and do
  nothing on a desktop that shows none.
- **Carry on with similar music when the queue ends** (autoplay, which
  the queue page also has).
- **Fetch audio with my sign-in**, off unless you switch it on: gives
  your cookies to yt-dlp for each song. See
  [signing in](signing-in.md#fetching-audio-with-your-sign-in) for when
  you need it and what it involves.
- **Import** of the old Electron app's settings, when they are on the
  computer: see [coming from the Electron app](migrating.md).

Everything is saved as you change it, in `~/.config/azmusic/settings.toml`
(or under `XDG_CONFIG_HOME`), together with the volume and the speed.

## Links

Links to `music.youtube.com`, and `azmusic://` and `youtubemusic://` links,
open in azmusic. A link to a song plays it, and its radio follows. A link
to an album, an artist or a playlist opens its page.

## Good to know

- **Playback uses yt-dlp.** azmusic finds the audio for a track by running
  [yt-dlp](https://github.com/yt-dlp/yt-dlp). When YouTube changes
  something, playback can stop working until yt-dlp is updated. This usually
  takes its maintainers a few days.
- **Signing in is different.** There is no login page; azmusic takes the
  cookies of a browser that is signed in. See [Signing in](signing-in.md).
- **It is unofficial.** azmusic uses interfaces YouTube does not publish for
  this purpose. Using it is at your own risk; yt-dlp's documentation notes
  that accounts used with unofficial clients can be restricted.
