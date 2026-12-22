# User guide

> **Status:** searching, playing, the queue, radio, media keys and the tray
> icon are built, in development builds only. This guide describes how
> azmusic will work at 1.0 and is filled in as each milestone lands.

azmusic is a music player for YouTube Music that runs as a normal desktop
application. It does not embed a web browser: the interface is drawn by the
application, and audio is played by its own player.

## What you can do

| Feature | Available from |
|---|---|
| Search and play a track | Milestone 1 |
| Queue, radio, media keys, tray icon | Milestone 2 |
| Sign in; home, library and playlists | Milestone 3 |
| Themes and the settings window | Milestone 4 |
| Plugins: lyrics overlay, sleep timer | Milestone 5 |
| Discord Rich Presence, global shortcut, start at login | Milestone 6 |

## The queue, radio and autoplay

The **⋯** button on a song (or a right click) opens its menu: *Play next*,
*Add to queue* and *Start radio*, which plays the song and then songs like
it. The queue button at the right of the player bar opens the queue, where
a song's menu jumps to it or removes it.

With **Autoplay** on, azmusic adds similar songs when the last song in the
queue starts, so the music does not stop. Switch it off on the queue page
to stop at the end.

## The tray icon and the window

If your desktop has a system tray, azmusic puts an icon in it. Clicking it
shows or hides the window, and its menu can play, pause, skip and quit.
Closing the window then leaves azmusic playing in the tray; choose *Quit*
in the tray menu to stop it. On a desktop without a tray, closing the
window quits.

Starting azmusic a second time brings the running window forward instead
of opening another.

## Settings

Settings are kept in `~/.config/azmusic/settings.toml`. Volume, speed and
autoplay are saved as you change them. Until the settings window arrives
(milestone 4) the others are changed by editing the file while azmusic is
closed, for example:

```toml
[general]
minimize_to_tray = false    # closing the window quits, even with a tray
start_minimized = true   # start in the tray without showing the window
```

## Links

Links to a song on `music.youtube.com`, and `azmusic://` and
`youtubemusic://` links, open in azmusic: the song plays and its radio
follows. Links to albums, artists and playlists will work once those pages
exist (milestone 3).

## Good to know

- **Playback uses yt-dlp.** azmusic finds the audio for a track by running
  [yt-dlp](https://github.com/yt-dlp/yt-dlp). When YouTube changes
  something, playback can stop working until yt-dlp is updated. This usually
  takes its maintainers a few days.
- **Signing in is different.** There is no login page. See
  [Signing in](signing-in.md).
- **It is unofficial.** azmusic uses interfaces YouTube does not publish for
  this purpose. Using it is at your own risk; yt-dlp's documentation notes
  that accounts used with unofficial clients can be restricted.
