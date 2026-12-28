# Roadmap

azmusic replaces an Electron wrapper around the YouTube Music website with a
native application. **Version 1.0 is the release that can do everything the
Electron app could**, tracked row by row in the
[parity checklist](docs/src/contributing/parity.md). The Electron app showed
the service's web app, so that includes what the web app itself does; the
checklist says which of it, and how a row comes to be ticked. Versions
before that are `0.x`. They are plain versions (`v0.2.0`), not marked as
pre-releases, so that an AppImage of one updates itself to the next and
the updater has been used for real before 1.0.

What azmusic asks the service follows the web app's own pattern:
suggestions as a search is typed, a little after each keystroke; a long
list a part at a time. That is what an ordinary session looks like to the
service. The care taken over audio streams, which are asked for through
yt-dlp (see milestone 2 below), stays as it is.

There are no dates here on purpose. Milestones finish when their exit check
passes. ✅ is done, 🟨 is in progress, ⬜ is not started.

**Where milestone 1 stands** (22 December 2026): the interface, the core
and libmpv playback work together, and a YouTube Music track can be
searched for, picked and **heard**, in the app, on a real desktop and a
home connection.

Two things stood in the way of hearing a track, and both still shape how
playback behaves:

- From a hosted machine YouTube refuses it outright ("confirm you're not a
  bot"), so it cannot be settled from CI or a cloud session.
- YouTube refuses a stream address for the first seconds after issuing it,
  which the app showed as "the stream could not be opened". yt-dlp reports
  when the address becomes usable (`available_at`) and the resolver now
  waits for it. Without sign-in, starting a track therefore takes about ten
  seconds: four or so for yt-dlp and five for that wait.

What remains is to look at the interface on real hardware for the toolkit
review in decision record 2, and close the milestone.

If YouTube starts answering with the bot check on a home connection ("sign
in to use this"; the log line `yt-dlp could not find the stream` and
`just probe "a song"` carry yt-dlp's own words): confirm yt-dlp has a
JavaScript runtime (deno), try without a VPN, then try
`--cookies-from-browser <browser>` in yt-dlp's own configuration file,
which azmusic honours. If cookies become what it takes, sign-in
(milestone 3) moves ahead of milestone 2.

**Where milestone 2 stands**: done. Every part is built and in the app, and
was tried by hand in a development build on a Hyprland desktop on
2026-12-22: media keys, the lock screen's controls, the tray icon and its
menu, closing to the tray and starting in it, radio and autoplay by ear,
settings surviving a restart, and a link given to a second launch, which
brought the window to the front.

- **Queue.** A queue page lists what is playing next; a row jumps to that
  song or removes it, and the queue can be cleared. A song's menu in the
  search results has Play next and Add to queue. The player bar has repeat
  (off, all, one) and shuffle, which mixes what follows the song that is
  playing and puts the order back when switched off. A row's menu moves a
  song up or down; reordering by dragging is not built.
- **Radio and autoplay.** Start radio in a song's menu plays that song and
  then songs like it. With autoplay on (the default, switched on the queue
  page) the queue is extended the same way when its last song starts, so
  music carries on. Checked against live YouTube Music: 49 songs came back
  for a seed, and the next one played.
- **Streams found ahead.** Finding where a song's audio is takes yt-dlp
  about ten seconds, so the core keeps the last few answers while they are
  valid and finds the next song's while the current one plays. Measured
  against live YouTube Music: the first song still takes about ten seconds,
  the next starts in about one, and a repeated song restarts at once.
  Skipping twice in a row waits for the second song to be found. A song is
  only asked about once it has been the one to play for half a second,
  and the next one's once the queue has been left alone for two, so
  skipping through a queue or reordering it does not send YouTube a
  request per step; never more than the one song ahead. Only the
  address is kept here; handing it to the player before the current
  song ends (gapless playback) came with milestone 5.
- **MPRIS.** The desktop sees what is playing and can play, pause, skip,
  seek, set the volume, speed, repeat mode and shuffle, hand over a link to
  open, raise the window and quit.
- **Tray.** A StatusNotifierItem icon with Show, Play or Pause, Next,
  Previous, Settings and Quit; a click shows or hides the window. With a tray
  present, closing the window keeps azmusic playing in it
  (`minimize_to_tray`); `start_minimized` starts it there. Without a tray both
  are ignored, so the window can never be lost.
- **Settings on disk.** `~/.config/azmusic/settings.toml` (or under
  `XDG_CONFIG_HOME`), read at start-up and written a moment after a change.
  A file that cannot be read is kept as `settings.toml.unreadable` and
  defaults are used.
- **Single instance.** A second launch hands over to the running one, with
  the link it was started with, and exits. The activation token a
  launcher gives the second launch is passed on to the running window,
  so a Wayland compositor lets it come forward (seen under a headless
  sway, 2026-12-23; not yet on Plasma).
- **Links.** `azmusic://`, `youtubemusic://open?url=` and
  `https://music.youtube.com/watch?v=` links to a song play it and start
  its radio, at start-up or handed over from a second launch. Links to an
  album, artist or playlist open its page.

**Where milestone 3 stands**: built and tried by hand. Everything below was
checked in headless runs and against live YouTube Music, and tried by hand
in a development build on a Hyprland desktop on 2026-12-22, signed out and
signed in to a real account. The tests cover less than that: the signed-in
pages are read without a recorded reply to test against, so a change on
the service's side would show up in use, not in CI. One thing was fixed
after it was tried and not tried again: taking a like back on the Liked
tab.

- **Album, artist and playlist pages.** A page shows the cover, what it is
  and its songs, with Play, Shuffle and Add to queue; an artist's page lists
  top songs, albums, singles and the rest of what the service shows, and
  each of those opens in turn. Back (the arrow, Alt+Left or a mouse's back
  button) returns through the pages opened, and a page opened in the last
  five minutes is shown again without asking the service (F5 asks). A
  song's menu has Go to artist
  and Go to album, and so do the title and artist in the player bar. A
  long playlist is read to its end, up to about three thousand songs
  (checked against a live playlist of 182).
- **Home and explore.** The sidebar opens the service's suggestions and its
  new releases, shown as lists under the service's own headings; azmusic
  starts on Home. Checked signed out against live YouTube Music. The
  service's rows of tiles are lists here, not carousels. Explore's
  "Moods & genres" button opens the full list of them (milestone 7).
- **Search for everything.** A search returns songs, albums, artists and
  playlists together, the service's top result first, and can be narrowed
  to one kind.
- **Cover art** in lists, on pages and in the player bar, fetched from the
  address the service gives.
- **Scrolling** like other applications: a wheel notch moves a list two and
  a half rows, and a touchpad swipe moves further than Qt's own handling
  and glides to a stop.
- **Signing in.** With the cookies of a browser that is signed in, given as
  a `cookies.txt` file or pasted. They are kept in the desktop keyring, or
  in a file only the user can read where there is none, and used again at
  the next start. A sign-in the service stops accepting is reported as
  such. The file is picked in the desktop's own file chooser, through the
  portal. Signing in, staying signed in across a restart and signing out
  were tried against the real service; an expired sign-in was not.
- **Library.** Playlists, songs, albums, artists, liked songs and history,
  each a list, with Play and Shuffle where there are songs.
- **Likes.** A heart on every song row and in the player bar, and Like in a
  song's menu; the change shows everywhere the song is listed. The
  service goes on listing a song on the Liked tab for a while after its
  like is taken back (seen against the real service, 2026-12-22); azmusic
  now takes the song off the tab at once and keeps it off, which has not
  been tried by hand since it was built. A song just liked may take as
  long to appear there; nothing is done about that yet.
- **Playlist editing.** Add to playlist in a song's menu, and Remove from
  playlist on a playlist of the user's own.
- **Built since, in milestone 7**, and listed there with what has and
  has not been tried: reading the cookies straight from a browser;
  creating, renaming and deleting playlists; disliking; telling the
  service what was played; choosing the audio quality; suggestions as a
  search is typed; the service's own lyrics; comments; moods and genres,
  podcasts and uploads.
- **Fetching audio as the account.** A switch in the settings, off by
  default, gives the sign-in to yt-dlp for each song: for what only
  Premium members may hear, and for when YouTube asks an address for
  proof that it is not a bot. Built and tested against a stand-in for
  yt-dlp; **not yet tried against the real service.**

**Where milestone 5 stands** (24 December 2026): built, and checked in
headless runs with the made-up catalogue and no audio device. On 24
December the owner used the installed package for a day: the shipped
plugins, the lyrics, the sleep timer, the mini player and one song
running into the next all worked. The volume and speed controls were
not reported on.

- **Plugins run.** A plugin is a folder with a `plugin.toml` and a
  WebAssembly component, in `~/.local/share/azmusic/plugins` or shipped
  beside the program. The plugin host runs the ones switched on in the
  settings with wasmtime, each on a thread of its own with no files, no
  environment and no sockets; what a plugin may do beyond that is what
  its manifest asks for and the user agreed to by switching it on (see
  what is playing, control playback, send HTTPS requests to named hosts,
  and only where those names lead to public addresses). A plugin that
  loops, crashes, takes more than 64 MiB or stops answering is stopped and listed with
  the reason; one that comes to ask for more than was agreed to waits to
  be switched on again. Tested by running a real plugin built for the
  tests.
- **Plugins show things** in four places, drawn by azmusic in the user's
  theme: the player bar, a panel in the sidebar, a layer over the page,
  and the settings. Seen in a headless window: text, buttons, switches,
  and lines of lyrics with the one being sung picked out and kept in the
  middle. A slider was not looked at.
- **Lyrics Overlay** and **Sleep Timer** ship with azmusic, switched off
  until the user switches them on. The sleep timer was seen to arm and
  count; it was not left to run out. The lyrics plugin was seen to ask
  LRCLIB (for a made-up song, and be told there are none) and its
  reading of synced lyrics is covered by tests; **real lyrics following
  a real song have not been seen** in milestone 5. Since milestone 7
  it asks NetEase Cloud Music first, LRCLIB second and the music service
  last, and real lyrics were seen following the clock of one real song
  from NetEase in a headless `--demo` window (2026-12-23), with a silent
  file standing in for the audio.
- **The plugin guide** walks from nothing to the example plugin, whose
  code it includes from `plugins/example`. It was followed in a scratch
  folder exactly as written, with the SDK taken from the published
  repository as the guide's own line says, and the plugin that gave was
  seen to start in a headless run (23 December 2026). It was followed by
  the one who wrote it, not yet by somebody who had never seen it.
- **Playback speed**: presets from 0.5× to 2× in the player bar's **…**
  menu; pitch is kept.
- **Fine volume**: the volume as a percentage that can be typed; a wheel
  notch over it is 2% (1% with Shift) and the arrow keys 1%. The wheel
  was tried under X11 only, where there is no touchpad.
- **Mini player**: a small window with the cover, title, controls and
  progress that asks to stay on top; Ctrl+M or its button in the player
  bar switches to it and back, and closing it returns to the main
  window. Whether it stays on top under Wayland is the compositor's
  call and was not tried.
- **Gapless playback**: the stream found ahead for the next song is
  handed to mpv before the current one ends, and mpv goes from one to
  the other by itself. It asks the service nothing more than before:
  still one song ahead, after the queue has settled. A change to what
  follows takes the handed-over stream back. Seen in the log of a
  headless run with no audio device; **whether it is gapless to the ear
  is not known**, and mpv only keeps the output open when both songs
  have the same audio format.
- **Not built:** a way to install or update a plugin from inside
  azmusic (a folder is copied by hand), a plugin index, and provider
  plugins, which were always for after 1.0.

**The AppImage updates itself** (built 23 December 2026, outside any
milestone). An azmusic running from an AppImage it can write to looks
for a newer release on GitHub shortly after it starts, unless that is
switched off in the settings, and says so in the sidebar and the
settings. Nothing is fetched until the user presses *Update*; the file
is then checked against the release's `SHA256SUMS`, put in the old
one's place, and *Restart now* starts it. The AppImage also carries
update information for AppImageUpdate and Gear Lever, and each release
a `.zsync` file. Tested against a stand-in for GitHub. **Not tried for
real:** the repository is public (checked 23 December 2026) but has no
release yet, so there is nothing for it to find, and no AppImage has
replaced itself and restarted. A packaged azmusic is left to the system.
Milestone 6 is where it first meets a real release, and before 1.0 it is
to check a signature too
([decision record 10](docs/src/adr/0010-signed-releases.md)).

**Where milestone 6 stands** (24 December 2026): a release candidate,
`v0.2.0-rc.1`, went through the release workflow and is published as a
pre-release for early testing
([what that showed](docs/src/maintainers/releasing.md#the-release-candidate)).
`v0.2.0` itself is not cut. Cutting it is the owner's to do: it needs the `RUN_RELEASE_PLZ`
variable and the `RELEASE_PLZ_TOKEN` secret
([CI and automation](docs/src/maintainers/ci.md#setting-up-release-plz)),
and then the steps in
[Releasing](docs/src/maintainers/releasing.md). What was tried ahead of
it, and what that found:

- **release-plz, as a dry run** on a developer's machine. It does not
  choose the first version, so the workspace said `0.2.0` then. As it was
  configured it would have left most commits out of the changelog and
  would not have opened a release pull request for a fix in a library
  crate alone; `release-plz.toml` is changed and the dry run now lists
  every crate's commits. The first release's entry still has to be
  rewritten by hand in the pull request. The release-plz *workflow* has
  not run.
- **The AppImage workflow**, run by hand on `main` for both processors
  after the plugins and the update information came into it: both built.
  The x86_64 one was started in a Debian 13 container with no display:
  it starts, and carries the two plugins. **It does not start on a
  system without the client libraries of JACK, PipeWire and libusb**
  (`libjack.so.0` is the first it stops at): they come with the audio
  player it bundles and are left to the host. A desktop has them; a
  minimal system does not. Not fixed, and by the owner's decision of
  24 December 2026 not going to be bundled: see milestone 10. It needs
  glibc 2.39. The aarch64 one was built and not run.
- **The `azmusic-git` package** was built with makepkg again, now that
  it ships the plugins: it builds, its tests pass (the plugin host's
  among them, against a real guest), and the package holds the program,
  the two plugins and the plugin licence permission. The program was
  started from the unpacked package; the package was not installed.
- **The plugin licence permission** is now where the licence is stated:
  the README, the plugin documentation, and inside the Arch packages and
  the AppImage. The settings' About section does not state a licence
  yet.
- **Not done, and the exit check:** no release proper is published, so
  no AppImage has updated itself. With the release candidate the release
  workflow has run and `gh attestation verify` has passed on both
  AppImages.

| | Milestone | What you get | Done when |
|---|---|---|---|
| ✅ | **0. Foundation** | Workspace, licence, CI, docs, a first window | CI is green on a building workspace |
| 🟨 | **1. Walking skeleton** | Search for a track and hear it: real YouTube Music search, yt-dlp, libmpv, a list in the window | The interface toolkit passes its [go/no-go review](docs/src/adr/0002-ui-toolkit.md); an AppImage builds in CI |
| ✅ | **2. Player core** | Queue, radio, MPRIS, tray, settings on disk, single instance, deep links | Media keys and lock-screen controls work |
| 🟨 | **3. Account and library** | Sign in with browser cookies; home, explore, library, album, artist and playlist pages; likes; history; playlist editing | It is usable as a daily player when signed in |
| 🟨 | **4. Theming and settings** | User themes with live reload; a *System* theme that follows the desktop's Qt colours as they change; a *Portal* theme; a set of built-in themes; KDE accent; font size; the full settings window; import of Electron settings. See [theming in milestone 4](#theming-in-milestone-4) | A theme file edited on disk restyles the running app, and so does a change to the desktop's colours |
| 🟨 | **5. Plugins** | The plugin host and permissions, interface contributions, first-party lyrics overlay and sleep timer; built-in playback speed, fine volume, gapless playback and mini player | The example plugin can be built from the plugin guide alone |
| 🟨 | **6. Rehearsal release** | `v0.5.0` (tagged by hand on 26 December 2026; the owner's number, for a base about half done) cut through the release workflow for x86_64 and aarch64, with both Arch `PKGBUILD`s, to find what is wrong with it while nobody depends on it; the plugin licence permission where the licence is stated; this roadmap and the parity checklist agreeing on what was tried | A published AppImage starts and plays on a second distribution, and `gh attestation verify` passes on it |
| 🟨 | **7. Web app parity** | What the web app does and azmusic does not yet: disliking; creating, renaming and deleting playlists; search suggestions; telling the service what was played; the service's own lyrics; comments; moods and genres, podcasts and uploads; a choice of audio quality; reading the cookies straight from a browser; NetEase as the lyrics plugin's first source | Each has a row in the parity checklist that was tried by hand while signed in, and each signed-in page it reads has a recorded reply among the fixtures |
| 🟨 | **8. Daily use** | Reordering the queue by dragging; shortcuts in the window; every control reachable from the keyboard; saying at start-up what is missing when yt-dlp or its JavaScript runtime is not there or is too old; a log and diagnostics page; an offer to switch on the plugins that ship with azmusic | Search, the lists and the transport can be worked without a mouse, and a machine without yt-dlp is told what to install |
| 🟨 | **9. Integrations** | Discord Rich Presence over the local socket, published as azmusic and off until switched on; launch at login; a second launch raising the window on desktops that ask for an activation token | Discord's own client and Vesktop show the song and clear it on quit; azmusic is running again after logging out and in; a second launch raises the window on Plasma |
| 🟨 | **10. Release** | Releases signed, and an updater that checks the signature; an AppImage built on the oldest distribution it is meant to run on, which is Ubuntu 24.04, for x86_64 and aarch64; the Arch `PKGBUILD`; complete docs | Every row of the parity checklist is ticked on a release candidate, as its AppImage or as an installed package, and a `0.x` AppImage updates itself to **1.0.0** |

**Where milestone 7 stands** (24 December 2026): every part is built
and **the owner has tried it by hand against a real account** (the same
day, in the installed package): dislike, making, renaming and deleting
a playlist, plays reaching the history, suggestions, the moods,
comments, lyrics and podcasts all passed
([the round](docs/src/contributing/parity.md)). Still no signed-in
reply is recorded among the fixtures, so the tests do not cover how
those pages are read. What was read from the service was read from
signed-out recordings made on 23 December; the rest was written from what
the web app is known to send. All of it was tried together against the
made-up catalogue in a headless window (24 December): suggestions and a
search from the keyboard, the moods grid, lyrics from the made-up service
through the lyrics offer, comments, the podcast search, signing in from
the made-up browser, the signed-in library and the dislike buttons.

- **Search suggestions.** The searches the service offers are listed
  under the search field a fifth of a second after typing pauses, with
  Down, Up, Enter and Escape. A search itself is now made on Enter or by
  picking a suggestion, as in the web app, not at every pause. Read from
  a signed-out recording; tried in the demo. The songs and artists the
  web app lists under its suggestions are not shown.
- **Moods and genres.** A button on Explore opens the service's moods and
  genres as a grid of buttons in its two groups, each marked with its
  colour; one opens its shelves of playlists. Read from signed-out
  recordings. Headings inside a mood that lead to narrower ones do not
  open.
- **Where lyrics come from.** The service's own lyrics are read
  (`Provider::lyrics`, `App::lyrics`) and offered to plugins behind a new
  `service_lyrics` permission, only for the song that is loaded. Lyrics
  Overlay asks NetEase, then LRCLIB, then the service, and says where the
  lyrics came from. Seven requests went to `music.163.com` by hand while
  it was built, and one real song's lyrics were seen in the window; the
  YouTube Music lyrics pages are read from recordings only. Translations
  and romanisations are not shown.
- **Audio quality.** Low, normal or high under Playback: a wish given to
  yt-dlp, with something to fall back on. High is above normal only for a
  paying member with "Fetch audio with my sign-in" on. Holds from the
  next song loaded. Tried against made-up format tables, not the service.
- **Signing in from a browser.** The sign-in dialog lists the browsers
  yt-dlp can read, and yt-dlp does the reading, with no address and so no
  request. Tried against a made-up Firefox profile in a scratch home
  directory; never against a real browser or a real keyring.
- **Disliking, playlists and history.** A dislike beside every like;
  making, renaming and deleting playlists, with a confirmation before a
  deletion; and a switch, on by default, that tells the service what was
  played so the account's history and suggestions follow. Tested against
  the fake provider and hand-built replies only.
- **Comments, podcasts and uploads.** A song's comments, read only and
  twenty at a time, from a button in the player bar, fetched when asked
  for. Podcasts: search for shows and episodes, a show's page, the saved
  shows; an episode plays and queues as a song. The listener's uploaded
  songs, as a part of the library. Comments, both podcast searches and a
  show's page are read from signed-out recordings; the rest of a long
  show, the saved podcasts and the uploads were written without a reply
  to read.
- **For the owner to decide**: whether telling the service what was
  played should be on by default (it is, as in the web app, and an
  update will start it for a signed-in user without asking); whether
  searching as one types should come back beside the suggestions; and
  whether writing comments is part of 1.0.

**Where milestone 8 stands** (24 December 2026): built, and tried only in
headless windows, in the demo.

- **Saying what is missing.** azmusic looks at start-up, and when asked,
  for yt-dlp and for the JavaScript runtime yt-dlp would use (it asks
  yt-dlp itself which that is), without asking the network anything. A
  notice at the top of the window names what is missing, too old or
  unable to run, with how to get it and *Check again*; it downloads
  neither. Tried in the demo with stand-ins for yt-dlp and with the real
  programs on the developer's machine. The exit check "a machine without
  yt-dlp is told what to install" is met there; it has not been seen on a
  machine that really lacks it.
- **A log and diagnostics page** under Settings → About and on
  `Ctrl+Shift+D`: versions, what playback needs, the audio output, the
  folders, plugins, the update state and the last 2,000 log lines, Qt's
  own messages among them, with *Copy everything* for bug reports. It
  says nothing of the account but signed in or not.
- **The offer of the shipped plugins.** Until the Lyrics Overlay plugin
  runs, the *Lyrics* button in the player bar opens the empty Lyrics
  page, which lists what the plugin asks to be allowed and has the one
  button that switches it on; the lyrics then show without a second
  click. It can be turned down for good. The settings list the plugins
  that come with azmusic first. Not yet tried with a song a lyrics
  source has lyrics for.
- **The queue by dragging, and the keyboard.** A song is dragged to
  another place in the queue, with a line where it will land and the
  edges scrolling; Alt+Up, Alt+Down and Delete do the same from the
  keyboard. The window has shortcuts for playing, getting about and the
  window itself, listed in the settings under *About*. Every control is
  reached with Tab and shows a ring; a list is one stop and takes the
  arrows. The exit check "search, the lists and the transport can be
  worked without a mouse" was met with keys alone in a headless window
  under Xvfb (2026-12-23); it has not been tried on Wayland, with a real
  window manager or with a screen reader.

**Where milestone 9 stands** (24 December 2026): built. The owner saw
the presence on a real profile through Vesktop and started azmusic
hidden; launch at login has not been tried on a real desktop, nor has
Discord's own client.

- **Discord Rich Presence** speaks the local socket of Discord's client,
  Vesktop and arRPC, and was tried against a stand-in for Discord only.
  The Discord application azmusic appears as exists since 24 December
  2026 and its id is built in
  ([Releasing](docs/src/maintainers/releasing.md#the-discord-application));
  `v0.2.0-rc.1` is from before that and shows nothing. **Nobody has seen
  it on a real Discord yet.**
  It is off until switched on, but a settings file written before this
  says on, since the old default was written out; only development
  builds have such files, and the owner chose to leave them as they are
  (24 December 2026): a first-run choice is to come.
- **Launch at login** writes and removes the desktop's autostart entry
  (marked as azmusic's own; a file of that name it did not write is left
  alone) and rewrites it when the program has moved. Not under `--demo`
  or `--new-instance`. The entry was read by GLib's launcher and
  systemd's generator; nobody has logged out and in. A development build
  run without `--demo` keeps the entry too, and then names itself.
- **The activation token** of a second launch reaches the window: with
  it a headless sway brought azmusic forward from another workspace.
  Plasma, which the exit check names, has not been tried.

**Where milestone 10 stands** (24 December 2026): one part is built, and
its exit checks wait on a release existing at all.

- **The updater checks a release's signature**, as decision record 10
  asks: an azmusic with a release key built in installs only a release
  whose `SHA256SUMS` carries an Ed25519 signature by that key, and only
  an AppImage named for the version the release claims, from a list
  that is read strictly and names no other version's; it installs no
  pre-release. Tested against a stand-in for GitHub with keys made for
  the tests, and against one signature made with the `openssl` command
  the handbook gives. An independent review on the day it was written
  found that a maintainer could be led to sign a list saying more than
  it seemed to; the strict reading, and a signing script that checks the
  list against the files before it signs, are the answer to that.
  **No key is built in**: it is the owner's to make and keep
  (`packaging/release-signing.sh new-key`), and until it is, updates are
  trusted on the checksum alone as before. No release has been signed
  and the handbook's steps have not been followed against a real draft.
- **The oldest distribution is Ubuntu 24.04** (decided by the owner,
  24 December 2026), which is what the AppImage is built on already. So
  it needs glibc 2.39 or newer: Ubuntu 24.04, Debian 13, Fedora 40 and
  what came after them. Nothing older is built for, and the workflow
  stays on the 24.04 runner when newer ones appear, since an AppImage
  runs on what is as new as its build or newer. See the amendment to
  [decision record 8](docs/src/adr/0008-packaging.md).
- **The libraries a minimal system lacks are not bundled** (the same
  day): the client libraries of JACK, PipeWire and libusb stay the
  host's. A desktop has them, the install page names them, and whoever
  lacks one is told which by the loader when the AppImage is started
  from a terminal or an AppImage manager. If more than a couple of
  reports come in, the answer is a page on the project's wiki that the
  install page links to, not a change to the AppImage.
- **Not started:** the last look over the docs; the checklist on a
  release candidate. The aarch64 AppImage has been built and never run.
- **For the owner to decide**: where the signing key is kept. The
  handbook assumes away from GitHub, used by hand at each release.

**What was decided on 23 December 2026**, and where it is written:

- *What 1.0 covers*: the parity checklist, with what was put off in its
  last table. Milestones 7 and 8 are what that added.
- *The order*: a release is rehearsed first (milestone 6), since no part
  of the release automation has run; the features follow, then the
  integrations.
- *Lyrics*: the lyrics plugin asks NetEase first and LRCLIB second, as the
  Electron app's did, and then the service's own lyrics. NetEase is asked
  at `music.163.com` itself, through two addresses of its web player that
  answer without signing; it publishes no interface for others, so this
  can stop working without notice, and the plugin then goes on to LRCLIB.
- *Plugins that ship with azmusic* stay off until switched on, and the
  settings and the empty lyrics layer offer them with one click.
- *Discord*: off on a fresh install, and kept as it was for someone who
  imports the Electron app's settings. It is published under a Discord
  application of azmusic's own, with the song's cover, not under the
  Electron app's. Over the local socket (Discord's client, Vesktop and
  arRPC all offer it), sent again every 25 seconds; arRPC's WebSocket
  ports come after 1.0.
- *Launch at login*: azmusic writes the desktop's autostart file itself.
  The portal is not used for it.
- *yt-dlp*: azmusic says what is missing and how to get it. It does not
  download it ([decision record 8](docs/src/adr/0008-packaging.md)).
- *The plugin API* stays `0.x` past 1.0
  ([decision record 5](docs/src/adr/0005-plugins.md)); *plugins may carry
  any licence* ([decision record 7](docs/src/adr/0007-licence.md));
  *releases are signed* ([decision record 10](docs/src/adr/0010-signed-releases.md)).
- **The documents that said otherwise** were brought in line on the same
  day, as part of milestone 6: `docs/src/maintainers/releasing.md` (what
  counts as a breaking change, and "while the repository is private"),
  `docs/src/user/install.md` and `docs/src/maintainers/playback-broke.md`
  (both promised that azmusic downloads or updates yt-dlp),
  `docs/src/maintainers/ci.md` and `docs/src/plugins/manifest.md`.
- **Not decided:** when the AUR packages are published.

**What was measured on 25 December 2026**
([Measuring what azmusic costs](docs/src/contributing/performance.md)):
the window was redrawn at the screen's rate for no reason (a quarter of
a core), the memory grew by some 12 MB with every song, and every new
Chinese, Japanese or Korean character on show cost the better part of a
megabyte. All three are mended, and `just measure` is how the next
change is held to it. A graphics driver turned out to be 90 MB of what
the window costs on NVIDIA, so the settings can have the window drawn
without one, and the pages most sessions never open are built when
they are. Not yet measured: a signed-in session and one of an hour or
more.

### Theming in milestone 4

**Built, checked in headless runs and tried by hand on a Hyprland desktop
with qtengine (2026-12-22):** the window taking the desktop's colours and
following them as they were regenerated, the built-in themes, the accent
and text size, a theme file of the user's own reloading as it was saved,
the Portal theme, and the window switches
being kept across a restart. What was seen working in the headless runs: choosing each kind of theme
in the settings; a theme file edited on disk restyling the running window,
a mistake in it being reported and mending it putting the theme back; the
System theme taking Qt's palette, then the scheme file named in a
qtengine configuration, and following that file as it was rewritten; the
Portal theme following the desktop's light or dark setting as it changed;
a custom accent, the text sizes, the window and autoplay switches, and
the import of the Electron app's settings. Still
to be tried: *Settings* in the tray menu, a Plasma or qt6ct desktop under
the System theme, KDE's accent, a portal that offers an accent colour or
asks for contrast, and the import against a real settings file.

The Discord part of the settings, the launch at login switch (both
milestone 9) and the log and diagnostics page (milestone 8) are built;
see where those milestones stand above. Not built: a title bar drawn by azmusic, with the
Electron app's File and View menus, is put off until after 1.0: the
system's title bar is used. The settings are a page of the main window,
not a second window; since 29 December 2026 that page has six tabs.

The interface was redesigned after 0.6.0 (28 and 29 December 2026): one
set of icons, a sidebar with a source picker, the settings in tabs, a
player bar in three parts with a **…** menu, lyrics as one button, one
song menu and one *Add to playlist…* window, one head for every page,
cover cards, and going back to the place on the page that was left. It
was tried in a headless window with made-up music and with Local files:
not yet by hand, with an account, on a graphics card, or with Qt 6.8.

azmusic draws its own controls from design tokens
([decision record 6](docs/src/adr/0006-themes.md)), so a desktop's Qt theme
does not reach it by itself. Milestone 4 makes the desktop one of the places
token values can come from. *Settings* offers:

- **System**: your desktop's Qt colours. They are read from the KDE-format
  `.colors` scheme the desktop points at (Plasma's `kdeglobals`, or the file
  named in qtengine's configuration), and otherwise from the palette Qt is
  given by whichever platform theme is loaded (qt6ct, qtengine, Plasma,
  LXQt, GTK). They are **followed while the app runs**: when the scheme file
  is rewritten, or Qt reports a new palette, the app restyles without a
  restart. That is what makes wallpaper-driven desktops work, where matugen
  or a shell built on it regenerates the colours.
- **Portal**: follows the desktop portal's appearance settings the way
  GNOME applications do: light or dark, accent colour and contrast, also
  while the app runs. This is what the Electron app's "system" theme
  becomes.
- **Built-in themes**, beside azmusic's own dark and light: Catppuccin
  (Latte, Frappé, Macchiato, Mocha), Dracula, Everforest (Dark, Light),
  Gruvbox (Dark, Light), Kanagawa, Nord, Rosé Pine (Rosé Pine, Moon, Dawn)
  and Tokyo Night. They are carried over from zx-player's theme files
  (same author, GPL-3.0-or-later) as ordinary azmusic theme files, and the
  palettes' own projects and licences, all MIT or MIT/X11, are credited as
  they are there.
- **Your own** theme files, reloaded as you save. `inherits` may name
  `system`, to change single tokens on top of the desktop's colours, and a
  `.colors` file placed in the themes folder can be picked as a theme.

Only colours are followed. Widget styles (Kvantum, Breeze, Darkly) shape
Qt Widgets, which azmusic does not use, and libadwaita is a GTK library;
the Portal theme is how azmusic fits a GNOME desktop.

## Other music sources

Built on 24 December 2026, ahead of the order below, at the owner's
request and built in rather than as plugins
([decision record 11](docs/src/adr/0011-music-sources.md)). They are not
part of what 1.0 is measured by.

- ✅ **A switch for each source** in the settings, a button at the top of
  the sidebar that names the one on show and lists the others, and a
  sign-in window that asks what the source needs. Each source is found
  where it was left. A source that is off is asked nothing.
- 🟨 **Local files**: folders on this computer, read by their tags, with
  covers and `.m3u` playlists. Seen playing in a headless window from a
  made-up folder; not yet tried on a real collection.
- 🟨 **Jellyfin**: a server's music, with favourites, playlists, lyrics,
  instant mix and play reporting. Seen signing in, searching and playing
  in a headless window against a stand-in server on the same machine. It
  has **never met a real Jellyfin server**.
- 🟨 **Subsonic**: any server that speaks the Subsonic API (Navidrome,
  Gonic and others), with stars, playlists, lyrics, similar songs and
  play counts. The sign-in is a value worked out from the password,
  never the password; covers are fetched by azmusic and kept as files
  because their addresses carry the sign-in. Seen signing in, searching,
  showing covers and playing in a headless window against a stand-in
  server. Tried on 26 December 2026 against Navidrome, Gonic, Koel,
  Ampache and Funkwhale, each in a container with a small made-up
  library; the user guide says
  [how each went](docs/src/user/subsonic-servers.md).
- 🟨 **Emby** (26 December 2026): the Jellyfin source speaking to an Emby
  server, with favourites, playlists, instant mix and play reporting.
  It neither saves nor gives lyrics, which Emby sells as Emby Premiere.
  It has **never met a real Emby server**.
- 🟨 **Lyrion Music Server** (26 December 2026): a server's music by
  album, artist and playlist, with search and saving. Tried against a
  real Lyrion 9.1.1 in a container, open and with a password.
- 🟨 **UPnP/DLNA media servers** (26 December 2026): the servers on the
  user's own network, found by a search that is only made when asked
  for, browsed by their folders and searched where the server can.
  Tried against a real MiniDLNA 1.3.3 in a container; no other server
  and no real network.
- 🟨 **Internet radio** (26 December 2026), through the Radio Browser
  directory: stations by name, genre and country, kept with a like. A
  station is a broadcast: no length, no seeking, nothing queued behind
  it. Seen in a headless window against a stand-in directory; **no real
  station has been played**.
- 🟨 **Podcasts by their feeds** (26 December 2026): a show is added by
  its feed's address; no directory is searched. Never tried on a
  real feed in the window.
- 🟨 **Internet Archive** (26 December 2026): the live music archive and
  the netlabels, and nothing else of the archive. Tried once against the
  real archive; its terms speak of "scholarship and research purposes",
  which is the owner's to weigh.
- **Tidal** was built in on 24 December 2026, playing in TIDAL Hi-Fi and
  saved through streamrip, and **left this repository on 26 December
  2026**. It is now an add-on source with a repository of its own,
  [azmusic-tidal](https://github.com/Azalea224/azmusic-tidal); see
  [decision record 14](docs/src/adr/0014-add-on-sources.md).
- **Add-on sources** (26 December 2026): a source can be a program
  installed apart from azmusic, found by its `source.toml`, started when
  its source is switched on and spoken to over its standard input and
  output. One with a risk to tell of stays off until the user has read
  it and agreed; the settings name the add-ons there are and download
  none. A song handed out in pieces (DASH) plays in the engine. Seen in
  a headless window with the Tidal add-on's program and no network:
  found, its notice shown and agreed to, its program started, asked who
  is signed in and for its sign-in page, and ended when switched off.
  It has **not run from an AppImage**, and no add-on has played a song
  from a real service.

### Sources to come, in waves

Chosen by the owner on 24 December 2026 from a reading of each service's
own developer pages that day. The order of the waves is the plan; none
has a date, and none is part of what 1.0 is measured by. The quoted
terms of Spotify, SoundCloud, Deezer, Plex, Podcast Index and Radio
Browser were read twice; the rest once, and a wave begins by reading
its services' terms again.

| Wave | Source | Size | What it waits for |
|---|---|---|---|
| 0 | Funkwhale, Koel and Ampache through the Subsonic source | Small: try each and write down what works | ✅ Tried on 26 December 2026 |
| 1 | Internet radio, through the Radio Browser directory | Medium: a live stream has no length, no seeking and no next track | 🟨 Built on 26 December 2026 |
| 1 | Podcasts by their feeds | Medium: subscriptions, positions, looking for new episodes | 🟨 Built on 26 December 2026, by a feed's address only: the owner chose no directory |
| 2 | Emby | Small to medium: Jellyfin is a fork of it | 🟨 Built on 26 December 2026; a server to try |
| 2 | Audius | Medium | The owner registers an application and accepts its API terms. Set aside by the owner on 26 December 2026 |
| 2 | Internet Archive | Medium: its descriptions are uneven | 🟨 Built on 26 December 2026 for two collections |
| 3 | Plex | Large | Written on 26 December 2026 as an add-on with a repository of its own, which is not published: the owner's decision on Plex's terms (below) |
| 3 | iBroadcast, a locker for one's own uploads | Medium | The owner registers an application; no developer terms were found, which is not permission. Set aside on 26 December 2026 |
| 3 | Jamendo | Small: reading only, no sign-in | Jamendo's word on a client id in public source. Set aside on 26 December 2026 |
| 4, on request | UPnP/DLNA servers, Lyrion Music Server | Medium | 🟨 Built on 26 December 2026, each tried against one real server |

Open with the owner:

- **Plex.** Its terms have whoever publishes a client grant Plex the
  right to license that client on to anyone "without restriction",
  selling copies included, which nobody can grant over code other
  contributors hold under the GPL; the terms offer a way to tell Plex
  not to. They also forbid software "that performs substantially the
  same functionality" as Plex. Better with Plex's word in writing.
- **A directory for podcasts.** Podcast Index says "Developer
  credentials may not be embedded in open source projects", so each user
  would bring a key of their own. Apple's podcast search takes no key;
  its conditions are still to be read. A feed's address typed in needs
  neither.
- **Nextcloud Music** speaks the Subsonic API but only takes the
  password itself with every request, which the Subsonic source refuses
  to keep or send. It stays out unless that changes.

Not planned, each for what its own terms or its API say:

| Service | Why not |
|---|---|
| Spotify | Its policy forbids a product "integrated with streams or any other content from another service", and one that replaces "a core user experience of Spotify". Its own Linux player for developers (2026) does not change that. The unofficial library is reverse-engineered, against its terms, and not used |
| Apple Music | Playback only through MusicKit, which there is none of for a native Linux program |
| Deezer | Audio "only authorised through the Deezer Widget" |
| SoundCloud | No playback "with content from other services (e.g. SoundCloud with YouTube)" |
| Amazon Music | A closed beta, and no playback on a device its user can install software on |
| YouTube itself | The official API allows neither audio alone nor a player out of sight |
| Pandora, Napster | Pandora takes no new developers; Napster's music service ended in January 2026 |
| Bandcamp, Mixcloud | No API for listeners; no audio in the API. Music bought at Bandcamp plays as local files |
| Qobuz | No API to sign up for, and credentials that may not be shared. Writing to them might change it |
| SomaFM | Has closed its API and asks not to be linked to |
| MPD, Kodi | Players to be controlled, not places music comes from |

## After 1.0

Roughly in this order. Each will get its own milestone when it starts.

1. A plugin index with signed plugins and automatic updates. Should a
   plugin ever need the user's files, only a signed one may be given them.
   A setting to allow untrusted plugins keeps plugins usable if the
   project is ever no longer maintained and nobody is left to sign them:
   with it on, an unsigned plugin may be given files too, after a
   permission prompt of its own. An unsigned plugin that asks for no files
   does not need the setting, only the usual permission prompt
2. Freeze the plugin API at 1.0
3. More providers, in the waves set out above. All of them that waited
   for nothing but work are built. Whether a provider can be a plugin
   is a question for the plugin API
4. Music videos
5. A built-in stream resolver alongside yt-dlp
6. Scrobbling, equaliser
7. Saving songs for offline playback
   ([requested](https://github.com/Azalea224/azmusic/issues/1)): **built
   on 25 December 2026**, with offline playlists that mix songs of every
   source ([decision record 13](docs/src/adr/0013-saving.md), [the user
   guide](docs/src/user/offline.md)). azmusic calls programs the user
   installs, never bundled, and offers saving only where the one it needs
   is there:
   - yt-dlp for YouTube Music, one song at a time, never in parallel. It
     needs a sign-in, but not Premium, and always uses it, even with "Fetch
     audio with my sign-in" off; a notice says so the first time and
     nothing is saved before the user agrees. Going by what yt-dlp's users
     report, the risk to the account is low short of saving hundreds of
     songs an hour for days on end, and what follows is nearly always a
     temporary block, very rarely a permanent ban
   - a Jellyfin or Subsonic server's own download

   It differs from the first sketch in one thing: a saved song is not
   handed to the Local files provider as a new song. It stays the song it
   was, with its likes, radio and pages, and plays from the file; the
   saved songs and the offline playlists are shown as a source of their
   own, *Offline*. The files are still ordinary audio files, named after
   artist and title. None of it has met the real YouTube or a real
   server: the savers were tried against stand-ins. Saving from Tidal
   through streamrip was part of it until 26 December 2026
8. Translations
9. AUR package, Flatpak, then Windows

Put off until after 1.0 on 23 December 2026, in no order yet: arRPC's
WebSocket ports for Discord; a global shortcut through the desktop portal
(a shortcut in the window stands in for it); a title bar drawn by
azmusic; YouTube's captions as a source for the lyrics layer; azmusic
downloading and updating yt-dlp itself.

## Not planned

- An embedded web browser. Being native is the point of the rewrite.
- macOS. Linux comes first, then Windows.

## Known limits of the approach

These follow from having no embedded browser, and are accepted trade-offs:

- **Signing in** means importing cookies from your browser or pasting a
  cookies file. There is no login page inside the app.
- **Playback depends on yt-dlp**, which occasionally breaks when YouTube
  changes and is usually fixed within days. azmusic can update yt-dlp
  without a new release of its own.
- **Custom CSS and JavaScript from the Electron app do not carry over.**
  Theme files and plugins replace them.
