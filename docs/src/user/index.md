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
| Discord Rich Presence | Milestone 9 (built; needs a build with a Discord application of its own) |
| Start at login | Milestone 9 |
| [Other music sources](sources.md): folders on this computer, a Jellyfin or Subsonic server | Built (2026-12-24) |
| [Saving songs to play offline](offline.md), and offline playlists that mix songs of every source | Built (2026-12-25) |
| A song's link, copied from its menu | Built (2026-12-25) |

## Searching and browsing

A search finds songs, albums, artists and playlists together, once you
press Enter. The tabs under the search field narrow it to one kind.
Choosing a song plays it; choosing anything else opens its page.

While you type, the searches YouTube Music suggests are listed under the
field, with your own words in bold. Down and Up move through
them and Enter runs the one that is marked, or what you typed when none
is; a click runs one too. Escape puts the list away and leaves your words
as they are, and Down brings it back.

Songs are listed in rows. Albums, artists, playlists and podcasts are
shown by their covers, as many side by side as the window has room for.
Where a page has several lists of them, each shows two lines at first,
and **Show all** beside its heading shows the rest.

The page of an album, an artist or a playlist has **Play** and
**Shuffle** at the top, **Save for offline** where its songs can be
[saved](offline.md), and a **…** button with the rest: *Add to queue*,
*Copy to offline playlist...*, and *Rename...* and *Delete...* for a
playlist of your own. An artist's page lists their top songs, albums and
singles, each of which opens in turn.

The arrow at the top left, Alt+Left or a mouse's back button goes back,
to the place on the page where you were. A page you opened in the last
five minutes is shown as it was then, without asking YouTube Music again;
press F5 to fetch it afresh.

A song's menu has *Go to artist* and *Go to album*, and so do the title and
the artist's name in the player bar.

**Moods & genres**, at the top of *Explore*, lists the moods and the
genres YouTube Music sorts its playlists under, each as a button marked
with the service's colour for it. A button opens that mood's or genre's
playlists under the service's headings, and a playlist opens like any
other. On the list, Tab and the arrow keys move from button to button and
Enter or Space opens one; coming back with Alt+Left returns to the button
you opened.

## Podcasts

The search has two more tabs, **Podcasts** and **Episodes**. A podcast
opens its page: what the show says about itself, and its episodes, newest
first, each with the day it came out and how long it runs. An episode
plays, queues and can be liked as a song is, and **Play** at the top starts
from the newest. azmusic lists a show's most recent hundred or so
episodes, not every one a long-running show has.

A link to a show's page (`music.youtube.com/browse/MPSP...`) opens it, and
one to an episode plays it. The link YouTube Music gives out with *Share*
for a show is a playlist's, and opens as a playlist of its episodes.

Signed in, **Library → Podcasts** lists the shows you saved. Saving and
removing a show is done on YouTube Music itself. That part of the library
was written from what is known of the service's replies, without an
account to try it against: it has never met the service, and may show
nothing or less than is there. Please report what you see.

## Comments

*Comments* in the **…** menu at the right of the player bar opens what
listeners wrote under the song that is playing: how many comments there
are, then each with its author, its age, and how many liked and answered
it. **More** at the end fetches the next twenty and puts the first of
them at the top; F5 fetches the comments afresh from the first. *Close*,
Escape or the same entry again goes back to the page underneath.

The comments stay those of the song you opened them for. When another
song starts, a line at the top offers **Show its comments**: azmusic asks
YouTube for comments only when you ask for them, never for every song
that plays. Comments are shown as plain text, so nothing in one is a link.
Replies are counted and not shown, and azmusic cannot write, like or
report a comment.

## Uploads

Signed in, **Library → Uploads** lists the songs you uploaded to YouTube
Music yourself, to play and queue like any others. Uploading, deleting,
and the albums and artists of your uploads are not there. It is not shown
while signed out.

An upload is yours alone, so its audio is very likely given only to your
sign-in: if one will not play, switch on **Fetch audio with my sign-in**
in the settings. Playing an upload has not been tried against the
service.

This part was written from what is known of the service's replies,
without an account to try it against: **it has never met the service**. If
it shows nothing, or the wrong things, that is a bug to report, with what
*Settings → About → Log and diagnostics* says.

## The queue, radio and autoplay

The **…** button on a song (or a right click) opens its menu, which is in
four parts: playing it (*Play next*, *Add to queue* and *Start radio*, which
plays the song and then songs like it), keeping it (*Like*, *Dislike*,
[*Save for offline*](offline.md) and *Add to playlist…*), going somewhere
from it (its artist, its album, or a link to share), and taking it away
from where it is. What cannot be done with a song is not in its menu.

The queue button at the right of the player bar opens the queue. A song's
menu there is the same one, and also plays it now, moves it up or down, and
removes it from the queue.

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

### Adding a song to a playlist

**Add to playlist…** opens a window with the playlists there are. Yours at
the service are under the service's name, when the song is from the source
on show and you are [signed in](signing-in.md) to it; those kept by azmusic
are under *On this computer* (see [Offline
playlists](offline.md#offline-playlists)), and take a song of any source.
Press one and the song is in it, which a line at the foot of the window
says. **New playlist…** under either heading makes one that starts with the
song.

With more than eight playlists there is a field at the top: type a part of
a name and only the playlists that have it are listed. Up and Down go
through the list, also from the field; Enter picks, and Escape closes the
window without adding anything.

## Speed, volume and the mini player

The **…** button at the end of the player bar has what is wanted now and
then: the speed, the comments, the mini player, the sleep timer, and
*Dislike*. What does not stand as it usually does is shown in the bar
too, where there is room: a speed other than normal, and a sleep timer
that is running. Where there is no room, a dot under the **…** button
says so.

*Speed* goes from half to double; the pitch stays as it was. A live
station, or a service that plays through a player of its own, has only
the normal speed.

The loudspeaker silences azmusic, and pressed again brings back the
volume there was; after a restart in silence that is not known any more,
and it gives 50%. The volume beside it is shown as a percentage. Turn the
mouse wheel over any of it for steps of 2% (1% with Shift held), use the
arrow keys on the slider for 1%, or click the number and type one. In a
narrow window the slider and the number are under *Volume…* in the **…**
menu.

*Mini player* in that menu, or **Ctrl+M**, swaps the window for a small
one with the cover, the title, previous, play and next, which asks your
desktop to keep it above other windows. The line along its foot is a
slider: press or drag it to go somewhere else in the song. When a song
cannot be played it says why, with a cross to dismiss that. If you chose
to have lyrics over the other pages, the line being sung is beside the
title; make the window larger and the words grow with it. Its own button,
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
Page Up and Page Down move from row to row. Between covers Left and Right
move along a line, Up and Down from line to line and to a heading's *Show
all*. A choice between a few, such as the text size, is one stop too:
Left and Right choose. What has the keyboard is drawn with a ring round
it.

A button that is only an icon says what it does when you point at it or
come to it with Tab.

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
| Ctrl+L | The lyrics, and back |
| Ctrl+, or Ctrl+Shift+S | Settings |
| Alt+Left | Back |
| F5 | Fetch the page again |
| Escape | Close a menu or a dialog; put the lyrics, the queue or the comments away |
| Ctrl+M | The mini player, and back |
| Ctrl+Q | Quit, even where closing the window only hides it |
| Ctrl+Shift+D | The log and diagnostics page |

In a list:

| Key | What it does |
|---|---|
| Enter | Play the song, or open the album, artist or playlist |
| Left, Right | Between covers: the one before or after |
| Menu or Shift+F10 | Open the row's menu; Up, Down and Enter choose, Escape closes |
| Alt+Up, Alt+Down | In the queue: move the song up or down |
| Delete | In the queue: take the song out |

On the search page Enter searches and Down goes from the field to what was
found; Up from the first result goes back to the field. Enter presses the
button or flips the switch the keyboard is on, and so does Space once you
have gone to it with Tab; anywhere else Space is play and pause. On a
slider the arrow keys move it: the seek bar by five seconds, the volume by
1%. In the settings Left and Right go from tab to tab once you have come
to them with Tab, and Page Up and Page Down move the page. The mini player
has the playing keys, Ctrl+M and Ctrl+Q.

These are keys of the window, not of the desktop: they do nothing while
another application has the keyboard. Your keyboard's media keys work
everywhere, through the desktop. The list is also in *Settings → About →
Keyboard shortcuts*.

## Plugins

Plugins add to azmusic. Two come with it, both off until you switch them
on in *Settings → Plugins*, where they are listed first:

- **Lyrics Overlay** shows a song's lyrics. The **Lyrics** button in the
  player bar, or **Ctrl+L**, opens a page of them over the page you are
  on, with the line being sung picked out and kept in the middle; a press
  on any line of lyrics that come with times takes the song to that line.
  The button again, the cross, Escape or any other page puts them away.

  **Show the line over other pages**, on that page, has the line being
  sung float over the foot of whatever page you are on, like captions. A
  press on it opens the Lyrics page. *Settings → Appearance → Floating
  lyrics* is the same choice, and says how: one line, a scrolling display
  that shows the line between the one before and the one after, or none.
  The mini player follows it: it shows the line beside the title, and the
  scrolling display once its window has been made tall and wide enough
  for three rows.

  It looks in three places and stops at the first that has the song:
  [NetEase Cloud Music](https://music.163.com) and
  [LRCLIB](https://lrclib.net), whose lyrics mostly say when each line is
  sung; and then the lyrics the music service itself has, which are
  plain text. Lyrics without times cannot float: the floating line says
  so for a few seconds and they are read on the Lyrics page, which also
  says under them where they came from.

  To find them, the song's title and first artist are sent to NetEase (a
  service run from China, at `music.163.com`), and its title, artist,
  album and length to LRCLIB. NetEase's lyrics are only taken when the
  title, an artist and the length all match the song that is playing;
  otherwise LRCLIB is asked, whose lyrics are only taken from a song that
  goes by the same name. Where YouTube Music shows an artist's name
  in Latin letters and NetEase has it in the artist's own writing, the
  names cannot be told to be the same, and the song is taken when its
  title in that writing, or its album, matches as well and the length
  agrees to within two seconds. Nothing is sent to anyone unless the
  Lyrics page is open or you chose to have the line over other pages,
  which looks up every song you play. A page left open in a window that
  is hidden, in the tray or behind the mini player, does not count. Each
  song is asked about once.
- **Sleep Timer** pauses the music after 15, 30, 45 or 60 minutes, or at
  the end of the song. It is *Sleep timer…* in the **…** menu of the
  player bar, which also says how long it has left.

Until Lyrics Overlay is on, the **Lyrics** button opens an offer of it
instead: where the lyrics come from, what the plugin asks to be allowed,
and **Switch on**, which agrees to that list and shows the lyrics.
**Don't show this again** takes the button out of the player bar until
the plugin is switched on in the settings.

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
of opening another. Under Wayland a window may only come forward with the
compositor's leave, which a launcher (the application menu, a dock, a
desktop shortcut) obtains for what it starts and azmusic passes on to its
window. Started again from a terminal there is usually none to pass on,
and the compositor may only mark the window as wanting attention.

## Settings

The gear at the bottom of the sidebar opens the settings, as *Settings* in
the tray icon's menu and Ctrl+, do. They are in six tabs, and open at the
one you had open last. A small *i* beside a setting's name shows more
about it.

**Sources**

A line for each [music source](sources.md) with its switch, how it stands,
and the one thing it waits for, such as *Sign in* or *Add a folder...*.
Press the line for the rest:

- the folders local music is played from, and *Sign out*;
- **Fetch audio with my sign-in**, under YouTube Music and off unless you
  switch it on: gives your cookies to yt-dlp for each song. See
  [signing in](signing-in.md#fetching-audio-with-your-sign-in) for when
  you need it and what it involves.

**Playback**

- **Carry on with similar music when the queue ends** (autoplay, which
  the queue page also has).
- **Audio quality**: low, normal or high. See [below](#audio-quality).
- **Add what I play to my history**, on unless you switch it off: tells
  the source a song comes from about each song as it starts, while you
  are signed in there. See [signing in](signing-in.md#your-history) for
  what YouTube Music is sent; a Jellyfin or Subsonic server is told the
  same way, and the radio directory is told which station you start,
  which it counts.
- **Saved songs**: the quality songs are [saved](offline.md) at, how many
  are saved, how much room they take and where they are kept.

**Appearance**

- **Theme.** *System* follows your desktop's Qt colours and *Portal* its
  light or dark setting, both while azmusic runs; then come the built-in
  themes and any [theme files](../themes/index.md) of your own. Each is
  drawn in its own colours, and choosing one restyles the window at once.
- **Accent colour**: the theme's own, one you pick, or your desktop's
  where it has one.
- **Text size**: small, medium or large.
- **Floating lyrics**: whether and how the line being sung is shown over
  the page you are on and in the mini player. *One line* is that line,
  *Scrolling* is that line between its neighbours, and *Off* leaves the
  lyrics to their own page. It needs the lyrics plugin, and while it is
  on every song you play is looked up.

**Desktop**

- **Keep playing in the tray when the window is closed**, and **Start
  hidden in the tray**. Both need a tray icon to come back from, and do
  nothing on a desktop that shows none.
- **Launch at login**: see [starting at login](launch-at-login.md) for
  what it writes, and for the desktops that need a helper for it.
- **Draw the window without the graphics card**: the processor draws
  it then, and no graphics driver is loaded. azmusic takes a good deal
  less memory that way (about a third less on an NVIDIA card) and
  looks the same; the processor has more to do while something on
  show moves. It takes effect the next time azmusic starts.
- **Discord**: show the song you are listening to on your Discord
  profile. Off unless you switch it on; see [Discord](#discord).

**Plugins**

A switch for each, with what it asks to be allowed. The ones that come
with azmusic are first.

**About**

- The version and, for an AppImage, whether there is a newer one: see
  [updating](updating.md).
- **Keyboard shortcuts**: the list of [keys](#keyboard).
- **Log and diagnostics**: see [below](#the-log-and-diagnostics-page).
- **Settings from the Electron app**, when they are on the computer: see
  [coming from the Electron app](migrating.md).

Everything is saved as you change it, in `~/.config/azmusic/settings.toml`
(or under `XDG_CONFIG_HOME`), together with the volume and the speed.

## When something is missing

azmusic finds a song's audio by running
[yt-dlp](https://github.com/yt-dlp/yt-dlp), which in turn needs a
JavaScript runtime for YouTube ([Deno](https://deno.com), unless yt-dlp's
own configuration file names another). Neither comes with azmusic, and
azmusic downloads neither. It looks for both as it starts, on your `PATH`,
without asking the network anything.

When one is missing, too old to work, or there and unable to run, a notice
at the top of the window says which and how to get it. Install or update
it and press *Check again*; there is no need to restart. *Dismiss* puts the
notice away until azmusic is started again, or until something else goes
missing. With everything in place there is no notice.

"Too old" means a yt-dlp from before November 2025, when YouTube's player
began to need the JavaScript runtime. A yt-dlp that is merely a few months
old still works on most days, so it gets no notice; the diagnostics page
says so beside its version, because an old yt-dlp is the usual reason
playback stops.

## The log and diagnostics page

*Settings → About → Log and diagnostics*, or `Ctrl+Shift+D` from anywhere,
opens a page with:

- what playback needs, where each was found and in which version, and
  *Check again*;
- the version of azmusic and of Qt, whether it runs from an AppImage, the
  music service and whether you are signed in, the audio output, where
  the settings, the state and the plugins are kept, which plugins run,
  and how far an update has got;
- the last 2,000 lines of azmusic's log, newest at the bottom. *Errors
  and warnings* hides everything else; *Clear* empties it.

*Copy everything* puts the whole page and the whole log on the clipboard
as text, which is what to paste into a bug report. It holds no cookies and
nothing about your account beyond whether you are signed in, and your home
folder is written as `~`. Read it over before posting all the same: the
log names the songs and pages that failed, and a program that would not
run is quoted in its own words.

The log holds what azmusic also writes to its standard error. Start it
with `AZMUSIC_LOG=debug` for more detail.

## Discord

*Settings → Desktop* has **Show what I am listening to** under *Discord*,
off until you switch it on. With it on, and a Discord running on the same
computer, your profile says *Listening to azmusic* with the song's title,
its artists, its album and cover, and how far through it is. Pausing takes
the time away and keeps the song; stopping, switching it off and closing
azmusic take the song away.

- **Add a link to the song** puts a button on it that opens the song on
  the music service.
- **Hide it for now** shows nothing and stays
  connected, for when one album is nobody's business.

What is sent is only that: nothing of your account on the music service,
and nothing while the switch is off, when azmusic does not look for
Discord at all. The line under the switches says how things stand:
whether Discord was found, and what it said if it would not take the
song.

It works with Discord's own app, with Vesktop and with anything else that
runs [arRPC](https://github.com/OpenAsar/arrpc), over the socket they keep in
your session's runtime folder. A Discord that only offers arRPC's network
port is not reached yet. Discord in a web browser offers neither.

A second azmusic started beside the first (`--new-instance`) leaves
Discord to the first.

## Audio quality

*Settings → Playback → Audio quality* is a wish, passed to yt-dlp for each
song. YouTube Music decides which streams a song has and which of them a
listener is given, so azmusic cannot promise a number:

| Choice | What is asked for | What usually comes |
|---|---|---|
| **Low** | The best stream of at most 64 kbit/s | Opus at about 50 kbit/s. Saves data |
| **Normal** | The best stream of at most 160 kbit/s | Opus at 130 to 160 kbit/s, or AAC at 128. What everyone is given |
| **High** | The best stream there is | 256 kbit/s for a paying member whose sign-in is sent with the request; otherwise the same as Normal |

- *High* is only better than *Normal* with a YouTube Music Premium
  membership **and**
  [Fetch audio with my sign-in](signing-in.md#fetching-audio-with-your-sign-in)
  switched on. Signed out, or with that switch off, the service gives
  nothing above Normal.
- A song that has no stream of the size asked for plays at the nearest
  there is, and always plays.
- A change holds from the next song that is loaded. The song that is
  playing carries on as it is; azmusic does not ask YouTube about it
  again.
- Normal is what azmusic asked for before there was a choice.

> Built in December 2026. What yt-dlp is told was checked against made-up
> lists of streams, and the rest against a stand-in for the service; which
> streams the real service gives for each choice has not been looked at.

## Links

Links to `music.youtube.com`, and `azmusic://` and `youtubemusic://` links,
open in azmusic. A link to a song plays it, and its radio follows. A link
to an album, an artist or a playlist opens its page.

**Share: copy link** in a song's menu puts the song's own address on the
clipboard, to paste wherever you like. It is made from the song's id and
nothing else: it carries none of the tracking a service's own *Share*
adds to a link (YouTube's `si=...`), so it says nothing about who shared
it. A song with no public page, such as a local file or a song on your
own server, has no such entry.

## Good to know

- **Playback uses yt-dlp.** azmusic finds the audio for a track by running
  [yt-dlp](https://github.com/yt-dlp/yt-dlp). When YouTube changes
  something, playback can stop working until yt-dlp is updated. This usually
  takes its maintainers a few days. You update yt-dlp yourself, the way you
  installed it; azmusic [says when it is missing or too
  old](#when-something-is-missing).
- **Signing in is different.** There is no login page; azmusic takes the
  cookies of a browser that is signed in. See [Signing in](signing-in.md).
- **It is unofficial.** azmusic uses interfaces YouTube does not publish for
  this purpose. Using it is at your own risk; yt-dlp's documentation notes
  that accounts used with unofficial clients can be restricted.
