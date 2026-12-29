# Changelog

All notable changes to azmusic are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com), and versions follow
[Semantic Versioning](https://semver.org).

From the first tagged release this file is generated from commit messages by
`release-plz`; do not edit released sections by hand.

## [Unreleased]

## [0.7.1] - 2026-12-29

Five faults of 0.7.0 put right, the AppImage's window under Wayland first
among them.

### Changed

- The Arch packages build azmusic once and no longer run its tests, which
  took a second build.

### Fixed

- The AppImage opens a real Wayland window. A part of Qt was missing from
  it, so it ran through XWayland, and did not start where there is none.
- Under Wayland azmusic is drawn in full colour. It had 16 bits a pixel,
  and covers had bands in them.
- A long list in the YouTube Music library goes on to its end. It stopped
  after some five hundred rows, the liked songs after some three thousand,
  and did not say so. The rest now comes as you scroll, and where it
  cannot be had the end of the list says why and offers to try again. A
  playlist is read up to some ten thousand songs, where it stopped after
  three thousand.
- A queued song from *Local files* plays when its turn comes after that
  source was switched off, and so does one in an offline playlist.
- Lyrics, and whatever else a plugin fetches, work behind a VPN program
  that answers lookups with stand-in addresses (198.18.0.0/15), as Clash,
  Mihomo and sing-box can. They were taken for addresses that are not on
  the internet.

## [0.7.0] - 2026-12-29

A new interface with much less to read, a safer way to play from your own
servers, and a long round of fixes.

### Security

- The sign-in to a server of your own (Jellyfin, Emby, Subsonic, Lyrion)
  goes to that server and nowhere else. A redirect in answer to a request
  for a song could take it to another host, or from `https` to `http`, and
  the proxy your system names was handed it for a server at home. azmusic
  now fetches such songs itself and hands them to the player.
- A plugin that is switched off learns and sends nothing more, also in the
  middle of what it was doing, and the 64 MiB of memory a plugin may use
  is the most it can have in all.

### Added

- Each music source is found where you left it: the page that was open,
  how far down it you were, the pages to go back to, and the search with
  what it found. One left from the settings opens at its first page.
- Albums, artists, playlists and podcasts are shown by their covers, as
  many side by side as fit. On Home, Explore and an artist's page *Show
  all* beside a heading shows the rest.
- Going back returns to the place on the page where you were.
- A page with nothing on it says what to do next, and has the button for
  it.
- The list of sources says which of them you have to sign in to again,
  and leads to the settings with *Manage sources…*.
- Every button that is only an icon says what it does when it is pointed
  at or reached with Tab.
- The loudspeaker in the player bar mutes, and gives the volume back.
- The mini player can seek, and says when a song cannot be played.
- For sources: `Provider::kind`, by which the window picks an icon.
  Everything an add-on source is asked stays as it was.

### Changed

- One set of icons throughout, from [Tabler Icons](https://tabler.io/icons)
  (MIT), and the pages in the sidebar have them.
- The settings are a gear at the foot of the sidebar, left of *Sign out*.
- *Sign out* there asks first.
- The source on show is always named at the top of the sidebar, with one
  source as well. The version number moved out of the sidebar; it is in
  the settings under *About*.
- The settings are in six tabs, *Sources*, *Playback*, *Appearance*,
  *Desktop*, *Plugins* and *About*, and open at the last one used. What
  leads to them opens the right one: *Manage sources…*, *Update to…* in
  the sidebar, and the offer of the lyrics plugin.
- They say less at once. A setting has a sentence where its name does not
  say it all, and an *i* beside the name shows the rest. What is handed
  to whom, what a plugin may do and what you risk stay in plain sight.
- Each music source is one line in the settings, with how it stands and
  the one thing it waits for; its folders, its sign-out and the like are
  shown by a press on the line. *Fetch audio with my sign-in* is there
  too, under YouTube Music, the one source it is for.
- Importing the Electron app's settings asks first, and says what it
  replaces.
- In the settings, a switch stands at the end of its row, and a choice
  between a few is one control in place of a row of buttons.
- The player bar has the song on the left, the controls in the middle
  and lyrics, queue, volume and a **…** menu on the right, at every width
  of the window. Speed, comments, the mini player, the sleep timer and
  *Dislike* are in the menu; a speed that is not the normal one and a
  running sleep timer still show in the bar.
- *Lyrics* is one button in the player bar, or `Ctrl+L`: it opens and
  closes the page of the lyrics. The line being sung floats over the
  other pages if you choose that on the page. **Lyrics are looked up only
  while the page is open or that is chosen**; whoever had the line on
  keeps it.
- Every page begins alike: its name, then *Play*, *Shuffle*, *Save for
  offline* and a **…** button for the rest, *Rename…* and *Delete…* of
  your own playlists among them.
- The parts of the library and the kinds of search are tabs.
- A song's menu has icons and is in four parts. A song in the queue has
  the same menu, so it can be liked, or lead to a radio, its artist or
  its album, from there.
- *Add to playlist…* opens one window, with your playlists at the service
  and the ones on this computer under headings of their own, and says
  when the song is in.
- Signing in to YouTube Music opens on the browsers found on this
  computer; a cookies file is one press away.
- What stands in a song's row is on one line, and the lengths are in a
  column.
- Building needs Qt Quick Shapes and Qt's labs models, which Debian and
  Ubuntu package apart (`qml6-module-qtquick-shapes`,
  `qml6-module-qt-labs-qmlmodels`).
- Opening a link to a song asks YouTube Music once in place of twice.
- Opening a long playlist from a Subsonic server takes about half the
  memory it did.
- Plugins are loaded with some 30% less work for the processor.
- A long page is held in memory once in place of twice: 21 MB less with a
  library of 20,000 songs open.
- A cover is asked for once, and read as large as it is drawn.
- Local files starts with about half the work when nothing has changed,
  holds less in memory (20 MB less with 20,000 songs), and keeps what a
  long first look has read when azmusic is closed before its end.

- The next song begins about 0.4 s sooner where it was not found ahead.
- **From a server of your own some things no longer play**: a playlist
  that is not M3U (a `.pls`, say), one the server compresses unasked, a
  Shoutcast server that answers with `ICY`, and one with a certificate
  your system does not trust. The same holds for a podcast at home and an
  add-on on this computer.

### Fixed

- A sign-in kept from before is taken up when azmusic was started before
  the network was there.
- A link that starts azmusic opens its page.
- Signing out while the keyring is locked stays signed out, and of two
  sign-ins the later one counts.
- *Sign out* signs out of the account that is shown, also just after a
  change of source, and the last search is not sent to the source just
  chosen.
- A pause while a song is still opening no longer leaves the player at
  "loading".
- The window no longer stands still for a moment as the last song ends.
- Somebody with no playlist yet can make one from a song's menu.
- A server of your own that lives at `/app`, `/rest`, `/web` or
  `/material` is asked at the address where it was found, and one at home
  is not asked through the proxy.
- A song from a server of your own that broke off is picked up again.
- Podcasts: an episode begun again after its end is listed under
  *Continue listening*.
- An add-on source is not started once more as azmusic quits.
- Playback goes on by itself when the queue is changed while autoplay is
  finding more songs, and a queue you emptied stays empty.
- *Play*, Space and the media keys start a queue that songs were only
  added to.
- Holding the position bar while a song ends no longer moves the next one.
- Going to the very end of a paused song no longer plays the next one
  aloud.
- A song chosen just as another one failed can be paused and seeked in.
- The queue stays where it is when it is shuffled or a song is put in to
  play next.
- With *Repeat all*, removing the last song of the queue while it plays
  goes on to the first.
- Icons are drawn on a scaled screen when the window is drawn without the
  graphics card.
- The settings and *Sign out* stay in reach in a low window, the mini
  player keeps its buttons at every size, and the diagnostics fit a small
  window.
- A page opened over the settings, as by the artist's name in the player
  bar, has a way back.
- The queue opens on the song that plays when it is opened with the keyboard.
- A short list opens at its top, and an "&" in a name is no longer taken
  for a keyboard shortcut.
- The System theme keeps text readable on a desktop whose windows and
  lists are light and dark in turn.
- YouTube Music: a yt-dlp configuration meant for downloads (an archive
  of what was downloaded, a limit on downloads, SponsorBlock) no longer
  keeps songs from playing.
- YouTube Music: cookies left behind when azmusic was ended in the middle
  of signing in from a browser are cleared away, and yt-dlp no longer
  adds a browser's cookies to the sign-in it is handed.
- YouTube Music: songs far down a long playlist can be removed from it.
- YouTube Music: a like the service refused is reported and not shown as
  made, and *Liked Music* opened as a playlist follows likes taken back.
- YouTube Music: an album or artist named like a time, such as "4:44",
  keeps its name.
- UPnP/DLNA: a title with a bare "&" in it no longer costs the songs
  that come after it in a list.
- Subsonic: a few slow covers no longer keep a page's others from
  showing.
- Lyrion: a like made while a page loads is no longer shown as undone.
- Local files: a drive that is not plugged in, or switching the source off
  and on, no longer has every song read again.
- Local files: an album whose discs are in folders of their own plays them
  one after the other, `.m3u` playlists that are not in UTF-8 keep their
  songs, and an M4A file with a very large cover keeps its title. Such a
  file that was read before is read again once it changes.
- Local files and Podcasts: a search finds a title with a printed
  apostrophe, quote or dash by the ones on the keyboard.
- Podcasts: a show whose server does not answer no longer holds up others,
  and two more ways of writing a date are read.
- Internet radio: the next server of the directory is asked when one
  answers with a web page, and two azmusic windows no longer lose each
  other's stations.
- Lyrics: the words of another song with a similar title are no longer
  shown, duets keep their lines, the times of single words are not shown
  as words, and a song that was skipped is not asked about any further.
- The progress bar the desktop shows no longer runs ahead for the whole
  of a song that took a while to load.
- A plugin no longer shows the song before when azmusic was very busy.
- Leaving the window and coming back while a dialog is open no longer
  hands the keyboard to the page behind it.
- The name of a page was cut off at the top when its songs came late.

## [0.6.0] - 2026-12-27

Six more sources, podcasts in the window, and a station played as the
broadcast it is.

### Added

- Six more music sources, each a switch in the settings and off to
  begin with:
  - **Emby**: the music on an Emby server, as the Jellyfin source plays
    a Jellyfin one. No saving and no lyrics from the server, which Emby
    keeps for Emby Premiere. It has never met a real Emby server.
  - **Lyrion Music Server**: a server's albums, artists, playlists and
    search, with saving. Tried against Lyrion 9.1.1.
  - **UPnP/DLNA**: the media servers on your own network, by their
    folders and by search where the server can. Tried against
    MiniDLNA 1.3.3.
  - **Internet radio**, through the Radio Browser directory: stations
    by name, genre and country, kept with the heart.
  - **Podcasts**, by their feeds' addresses. No directory is searched.
  - **Internet Archive**: its live music archive and its netlabels.
- A radio station plays as what it is, a broadcast: the player shows
  *Live* where the length would be, there is nothing to seek to, it
  plays at normal speed, and nothing follows it by itself. MPRIS says
  the same (`CanSeek` false, no length).
- For sources: `StreamDescriptor::live`, and `ProviderError::NotForSaving`
  for a song a source plays and may not save, which is told and not
  counted against the source.
- UPnP/DLNA: the sign-in window looks for media servers on your network
  and lists them to pick from, with *Look again* and a field for the
  address of one that answers no search. It looks only when that window
  opens or you ask.
- Podcasts can be used from the window: a show is followed and let go
  of with a button on its page, an episode goes on from where it was
  left (kept when it is paused, replaced or azmusic closes), new
  episodes are looked for while the source is on show, and the shows of
  another podcast program are imported from an OPML file in the
  settings. The search field says that a feed's address can be pasted.
- For sources: `Capability::Subscriptions`, `Positions` and
  `SubscriptionImport` with `Provider::set_subscribed`, `resume_at`,
  `note_position` and `import_subscriptions`, and `Provider::search_hint`.
  An add-on source hears of them as four more calls and one more field
  of its `hello`.

### Changed

- The sign-in window asks only for what a source's servers take. Lyrion
  Music Server needs just an address where the server has no password,
  and the window now says that a password such a server asks for is
  kept as it is, where it said for every source that it is not kept.
  UPnP/DLNA asks for no user name and no password.
- The library shows the tabs its source has, and opens on the first:
  internet radio has *Liked* alone, a UPnP/DLNA server *Albums*,
  *Artists*, *Playlists* and *Songs*. A source with none has no
  *Library* in the sidebar.
- A UPnP/DLNA server's folders are called *Folders*, and the radio
  directory's genres and countries *Genres & countries*, where both
  were called *Moods & genres*.
- The Subsonic source was tried against real servers for the first
  time: Navidrome, Gonic, Koel, Ampache and Funkwhale. The guide has a
  page on what works with each.
- With *Add what I play to my history* on, a source nobody signs in to
  is told of a play too: the radio directory counts its listeners so.
- Signing out is a small button beside your name in the sidebar, in
  place of a wide one under it.
- The queue has no entry in the sidebar any more: its button is at the
  right of the player bar, and Ctrl+5 still opens it.

### Fixed

- Subsonic, from the servers tried: Ampache's playlists were taken for
  ones that cannot be changed, and its downloads of converted songs
  were named for the wrong format; Funkwhale's answer to a counted play
  was taken for a failure; Koel's AVIF covers were thrown away.
- Signing in to a Jellyfin or Subsonic server, a redirect met while
  looking for the server is followed only on the host you typed (to
  another path, or from `http` to `https`). It was followed to any
  `https` host, and the password or the Subsonic token then went to
  wherever the answer pointed. A server that has moved to another host
  is now named in the error, for you to type yourself.
- A source that is switched off no longer costs memory at start-up for
  a network client it never uses: each is made at the source's first
  request.

## [0.5.0] - 2026-12-26

The first release. The number is the owner's: the base is about half
done.

### Added

- The native rewrite: a Cargo workspace with the core, provider, audio,
  theme, plugin and interface crates.
- Search for songs, a results list and a player bar.
- Playback through libmpv.
- `--demo`, which runs the interface against a made-up catalogue.
- `install.fish`, which builds and installs azmusic on Arch Linux.
- Two Arch `PKGBUILD`s, which every release carries: `azmusic` builds
  that release and `azmusic-git` the latest commit.
- An application icon: an azalea blossom.
- Plugins: sandboxed WebAssembly components with declared permissions,
  switched on in the settings, which can show controls in the player bar,
  the sidebar, over the page and in the settings. Lyrics Overlay and
  Sleep Timer ship with azmusic.
- A plugin SDK for Rust and a guide to writing a plugin.
- Playback speed and a percentage volume in the player bar, a mini
  player (Ctrl+M), and gapless playback.
- The AppImage looks for newer releases and updates itself when asked.
- A notice in the window when yt-dlp or its JavaScript runtime is
  missing, too old or unable to run, saying how to get it, with *Check
  again*. azmusic downloads neither.
- A log and diagnostics page (Settings → About, or `Ctrl+Shift+D`):
  versions, what playback needs, the audio output, folders, plugins, the
  update state and the recent log, with *Copy everything* for bug
  reports.
- An offer to switch on the lyrics plugin that ships with azmusic: a
  *Lyrics* switch in the player bar opens a layer that lists what the
  plugin asks to be allowed, with one button to switch it on and another
  to never be asked again. The settings list the plugins that come with
  azmusic first.
- Discord Rich Presence: the song that plays on your Discord profile,
  with its cover and a link, over the local socket of Discord's app,
  Vesktop and arRPC, as "Listening to azmusic". Off until switched on
  in the settings; a settings file from an earlier build may say on.
- Launch at login: a switch in the settings that writes and removes the
  desktop's autostart entry, and keeps it pointing at the AppImage when
  that is moved.
- A second launch from a launcher brings the running window to the front
  under Wayland: the activation token is passed on.
- The AppImage's updater can check that a release was signed by the
  project: a build with the project's release key in it installs nothing
  the key has not signed. No key is built in yet, so for now updates are
  checked as before.
- Music sources beside YouTube Music, each with a switch in the
  settings: Local files (folders on this computer, read by their tags,
  with covers and `.m3u` playlists), Jellyfin and Subsonic (a server's
  music, signed in to with its address, a user name and a password;
  Subsonic covers Navidrome, Gonic and other servers that speak its
  API). With more
  than one switched on, a list in the sidebar picks the one on show; the
  queue can hold songs from all of them. A source that is off is asked
  nothing.
- Add-on sources: a music source can be a separate program you install,
  which azmusic finds, lists beside its own sources and speaks to. One
  that carries a risk says so, and stays off until you have read that
  and agreed. The settings name the add-ons there are; azmusic downloads
  none. Tidal is the first, in a
  [repository of its own](https://github.com/Azalea224/azmusic-tidal).
- Dragging a song to another place in the queue, and Alt+Up, Alt+Down and
  Delete for the same from the keyboard.
- Keyboard shortcuts in the window: play and pause, next and previous,
  seeking, volume, search, the sidebar's pages, settings, back, reload,
  the mini player and quit. They are listed at the end of the settings
  and in the user guide.
- Every control can be reached with Tab and worked from the keyboard,
  with a ring round whatever has it. Lists take the arrows, Home, End,
  Page Up, Page Down, Enter, and Menu or Shift+F10 for a row's menu.
- Search suggestions: the searches YouTube Music offers are listed under
  the search field as you type, with Down, Up, Enter and Escape to move
  through them, pick one or put the list away.
- Moods and genres: a button on Explore opens the service's moods and
  genres as a grid, and each opens its playlists.
- A press on a line of timed lyrics, on the Lyrics page, takes the song
  to that line. Plugins say when each line begins with `ui::timed_lines`;
  the `lines` widget of the plugin interface has a `starts-ms` list for
  it, so a plugin built before this has to be built again.
- The mini player shows the line being sung beside the title while
  lyrics are on, and that line between its neighbours when lyrics are
  set to scroll and the window is large enough.
- Lyrics Overlay asks NetEase Cloud Music first, then LRCLIB, then the
  music service's own lyrics, and says under the lyrics where they came
  from. The service's lyrics have no times and are shown as plain text.
- Plugins can read the music service's lyrics for the song that is
  loaded, behind a new `service_lyrics` permission.
- A choice of audio quality in the settings (low, normal, high). High
  needs a paid membership and "Fetch audio with my sign-in".
- Signing in by reading the cookies from a browser on the computer,
  beside the cookies file and pasting.
- A dislike button beside the like one, in the player bar, on song rows
  and in a song's menu.
- Making, renaming and deleting playlists: *New playlist* in the library
  and at the top of *Add to playlist...*, *Rename* and *Delete* on a
  playlist you made.
- *Add what I play to my history*, in the playback settings
  and **on by default**: while signed in, each song that starts is
  reported to the service, as its own player does. Switch it off to tell
  the service nothing.
- Comments: what listeners wrote under the song that is playing, opened
  from the player bar and fetched only when asked for.
- Podcasts: search for shows and episodes, a show's page, and the shows
  saved in the library. An episode plays and queues as a song does.
- Uploads: the songs you uploaded to YouTube Music, in the library while
  signed in.
- Dislike, the playlist changes, the history switch, the uploads and the
  browser sign-in were built without an account to try them with; please
  report what fails.

### Changed

- Lyrics no longer take the page over. While they are on, the line being
  sung floats over the foot of the page you are on, and all of them are
  on a page called **Lyrics** in the sidebar (it was named after the
  plugin). *Settings → Floating lyrics* picks one line, a scrolling
  display with the lines before and after, or nothing floating.
- Showing the song on Discord is off by default. Importing the Electron
  app's settings keeps what was set there.
- Playing a song without yt-dlp installed now says how to get it, in the
  same words as the notice.
- A search is made when you press Enter or pick a suggestion, not at
  every pause in typing.
- Lyrics Overlay asks for two more permissions (requests to
  `music.163.com`, and the service's lyrics), so it has to be switched on
  again after updating.
- The licence is now GPL-3.0-or-later. Releases of the Electron app up to
  0.4.0-beta remain MIT.

### Removed

- The Electron application. It continues in the
  [youtubemusic](https://github.com/Azalea224/youtubemusic) repository.

### Fixed

- The sound server was told a stream's address as the name of what
  azmusic plays, where any program can read it, when the audio had no
  title of its own. It is now told "azmusic", whatever plays.
- Lyrics Overlay found nothing at NetEase for a song YouTube Music shows
  under a romanised artist ("Hiiragi Magnetite" for "柊マグネタイト") or
  under a title given twice ("テトリス - Tetoris"): the names never
  matched. Such a song is now taken on its title in its own writing, or
  its album, and its length.
- F5 on the comments page fetches the comments afresh, as the guide said
  it did.
- After a mouse click on a plugin's switch or button, Space is play and
  pause again instead of pressing that control once more.
- A failure from before the window opens (the login entry could not be
  written, say) is shown when it does, instead of being told to nobody.
- Switching *Launch at login* on over an autostart entry azmusic did not
  write says that the entry is left as it is.
- A song skipped in the instant it starts is no longer reported to the
  history as the song after it.
- A song is no longer taken to have no lyrics because one reply about
  it could not be read.
- A yt-dlp that hangs is ended together with whatever it started.
- An arrow key on the seek bar or the volume slider moved it from zero
  instead of from where it was.
- The arrow keys in a song's menu stopped on entries hidden while signed
  out.
