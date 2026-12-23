# User guide

> **Status:** searching, playing, the queue, radio, media keys, the tray
> icon, album, artist and playlist pages, signing in, themes, the
> settings, plugins and the mini player are built, in development builds
> only. This guide describes how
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
| Plugins: lyrics overlay, sleep timer; playback speed, the mini player, gapless playback | Milestone 5 (built) |
| Disliking, making and deleting playlists, search suggestions, the service's lyrics, comments, podcasts and uploads | Milestone 7 |
| Dragging songs in the queue, keyboard shortcuts, a diagnostics page | Milestone 8 |
| Discord Rich Presence, start at login | Milestone 9 |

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

To put a song somewhere else in the queue, drag it there with the mouse: a
line shows where it will land, and holding it near the top or the bottom
edge scrolls the list. A click without dragging still jumps to the song.
From the keyboard, Alt+Up and Alt+Down move the song the keyboard is on,
and Delete takes it out.

The shuffle button in the player bar mixes the songs that follow the one
playing. Switching it off puts them back in their order.

With **Autoplay** on, azmusic adds similar songs when the last song in the
queue starts, so the music does not stop. Switch it off on the queue page
to stop at the end.

## Speed, volume and the mini player

The button marked **1×** in the player bar sets the playback speed, from
half to double; the pitch stays as it was.

The volume is shown as a percentage. Turn the mouse wheel over it for
steps of 2% (1% with Shift held), use the arrow keys on the slider for 1%,
or click the number and type one.

The button beside the volume, or **Ctrl+M**, swaps the window for a mini
player: a small window with the cover, the title, previous, play and next,
which asks your desktop to keep it above other windows. Its own button,
Ctrl+M again, or closing it brings the full window back. On Wayland it is
the compositor that decides whether a window may stay on top; if yours
does not, add a rule for the window in its configuration.

Songs follow each other without a gap where they have the same audio
format, as the songs of one album usually do: azmusic hands the next
song to the player before the current one ends.

## Keyboard

Everything in the window can be reached without a mouse. Tab and Shift+Tab
go from one control to the next: the sidebar, then the page, then the
player bar. A list is one stop, and inside it the arrow keys, Home, End,
Page Up and Page Down move from row to row. What has the keyboard is drawn
with a ring round it.

These keys work anywhere in the window. While you type in a field (the
search box, the volume, a colour) they are left alone, so a space typed
there is a space.

| Key | What it does |
|---|---|
| Space | Play or pause |
| Ctrl+Right, Ctrl+Left | Next song, previous song |
| Shift+Right, Shift+Left | Forward or back five seconds |
| Ctrl+Up, Ctrl+Down | Volume up or down, 5% a press |
| Ctrl+F or / | Search: opens the page with the field ready to type in |
| Ctrl+1 to Ctrl+5 | Home, Explore, Search, Library, Queue |
| Ctrl+, or Ctrl+Shift+S | Settings |
| Alt+Left | Back |
| F5 | Fetch the page again |
| Escape | Close a menu or a dialog; put the lyrics or the queue away |
| Ctrl+M | The mini player, and back |
| Ctrl+Q | Quit, even where closing the window only hides it |

In a list:

| Key | What it does |
|---|---|
| Enter | Play the song, or open the album, artist or playlist |
| Menu or Shift+F10 | Open the row's menu; arrows and Enter choose, Escape closes |
| Alt+Up, Alt+Down | In the queue: move the song up or down |
| Delete | In the queue: take the song out |

On the search page Enter searches and Down goes from the field to what was
found; Up from the first result goes back to the field. Enter presses the
button or flips the switch the keyboard is on, and so does Space once you
have gone to it with Tab; anywhere else Space is play and pause. On a
slider the arrow keys move it: the seek bar by five seconds, the volume by
1%. In the settings Page Up and Page Down move the page. The mini player
has the playing keys, Ctrl+M and Ctrl+Q.

These are keys of the window, not of the desktop: they do nothing while
another application has the keyboard. Your keyboard's media keys work
everywhere, through the desktop. The list is also at the end of
*Settings*.

## Plugins

Plugins add to azmusic. Two come with it, both off until you switch them
on in *Settings → Plugins*:

- **Lyrics Overlay** shows a song's lyrics over the page, in time with the
  music, from [LRCLIB](https://lrclib.net). Switch them on and off with
  *Lyrics* in the player bar. The song's title, artist, album and length
  are sent to LRCLIB to find them, and nothing is sent while they are
  switched off.
- **Sleep Timer** pauses the music after 15, 30, 45 or 60 minutes, or at
  the end of the song, from a panel in the sidebar.

Under each plugin the settings list what it asks to be allowed, and
switching it on agrees to that list. A plugin cannot read your files or
reach anything on the network but the hosts listed. To add one, put its
folder in `~/.local/share/azmusic/plugins/` and restart azmusic. See
[Plugins](../plugins/index.md) for more, and for writing your own.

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
- **Plugins**: a switch for each, with what it asks to be allowed.
- **Updates**, for an AppImage: see [updating](updating.md).
- **Import** of the old Electron app's settings, when they are on the
  computer: see [coming from the Electron app](migrating.md).
- **Keyboard**: the list of [keys](#keyboard).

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
