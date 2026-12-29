# Releasing

> **Status:** one release candidate is out, `v0.2.0-rc.1` (24 December
> 2026), published as a pre-release: see
> [The release candidate](#the-release-candidate) for how it was cut and
> what that showed. The first release proper is `v0.5.0`, tagged by hand
> the same way and published on 26 December 2026; the owner chose the
> number, for a base about half done. It is the rehearsal of
> [the roadmap's](https://github.com/Azalea224/azmusic/blob/main/ROADMAP.md)
> milestone 6: fix this page with what it turns up. What has run:
> `ci.yml`, the release workflow, and release-plz as a dry run on a
> developer's machine, which is where
> [The first release](#the-first-release) comes from. What has not: the
> release-plz workflow.

Releases are mostly automatic. A maintainer's job is to merge one pull
request and check the result.

## Versions

- `0.x.y` before feature parity; `1.0.0` is the parity release.
- **A `0.x` release is a plain version** (`v0.2.0`), not an alpha or a
  beta, so that an AppImage of one updates itself to the next and the
  updater has been used for real before 1.0. A tag with a pre-release part
  is for a build that users are not to be offered.
- Versions follow [Semantic Versioning](https://semver.org). For azmusic,
  "breaking" means: the settings file can no longer be read. From plugin
  API 1.0 on it also means that a plugin that worked stops loading. Until
  then the plugin API is `0.x` and a change to it is not a breaking change
  of azmusic, also after azmusic 1.0: a plugin built for API `0.1` does
  not load on a host that speaks `0.2`, and is built again
  ([decision record 5](../adr/0005-plugins.md)).
- All crates in the workspace share one version, but for
  `azmusic-plugin-api` and `azmusic-plugin-sdk`, which follow the plugin
  API's: they end up inside plugins, and the plugins' own lock file
  records their version. The plugins in `plugins/` have versions of
  their own too.

## Steps

1. **`release-plz` keeps a release pull request open.** It bumps the version
   and writes the changelog from commit titles since the last release.
2. **Read the changelog in that pull request.** Fix misleading entries by
   editing the pull request. Check the parity checklist and roadmap are up
   to date.
3. **Merge it.** `release-plz` tags the commit `vX.Y.Z`.
4. **The tag starts the release workflow.** It builds the AppImages for
   x86_64 and aarch64 with a `.zsync` file each, packs the two Arch
   `PKGBUILD`s ([The Arch packages](#the-arch-packages)), generates
   checksums and a software bill of materials, and creates a draft
   GitHub release. If the workflow does not start by itself, see
   [Setting up release-plz](ci.md#setting-up-release-plz).
5. **Test the draft.** Download each AppImage and run through the manual
   checks below.
6. **Sign it**, once there is a signing key: see
   [Signing a release](#signing-a-release). A release without its
   signature is refused by every AppImage that has the key built in.
7. **Publish the draft.** From this moment every AppImage older than it
   offers it to its user: see [What the updater expects](#what-the-updater-expects).
8. **Build the Arch package once** from the release's own
   `azmusic-<version>-archlinux.tar.gz` with `makepkg`. Carry any change
   to how it builds over to `packaging/arch/azmusic-git/PKGBUILD`, its
   twin.

## The Arch packages

A release carries both `PKGBUILD`s, each packed in a folder of its own:

| File | Holds | Builds |
|---|---|---|
| `azmusic-<version>-archlinux.tar.gz` | `azmusic/PKGBUILD` | That release, from GitHub's archive of its tag |
| `azmusic-git-<version>-archlinux.tar.gz` | `azmusic-git/PKGBUILD` | Whatever `main` is on the day it is built |

Unpack one, go into its folder and run `makepkg -si`.

`packaging/arch/release-files.sh` makes them, and the release workflow
runs it. The tagged `PKGBUILD` in the repository says
`sha256sums=('SKIP')`, because the checksum of the tag's archive is not
known before the tag is pushed and the file is inside that archive. The
workflow downloads the archive, takes its checksum and writes it into
the copy the release carries. So **`_pkgver` in
`packaging/arch/azmusic/PKGBUILD` is set in the commit that is tagged**,
beside the workspace's version: the script refuses a `PKGBUILD` that
names another version, and the release workflow fails there. Both files
are in `SHA256SUMS`.

`v0.5.0` is the first release with them. `makepkg` was run on the one of
`v0.7.0` (29 December 2026): the checksum held, the tests passed and the
package was made, in about five minutes. It was not installed. From
`v0.7.1` on neither file runs the tests, which took a second build of
nearly everything: CI has run them on the commit that is tagged.

## The first release

A release that follows another needs nothing but the steps above. The
first one differs in three ways, found in a dry run (`release-plz update`
in a scratch clone, 23 December 2026):

- **release-plz does not choose its version.** With no tag to count from
  it releases the version in `Cargo.toml` as it stands. That is why the
  workspace said `0.2.0` before anything was tagged.
- **Its changelog entry has to be rewritten in the pull request.**
  release-plz puts `## [0.2.0]` and a list made from commit titles under
  `## [Unreleased]`, above what was written there by hand. For the first
  release it only finds the commits that touched `crates/azmusic`, so the
  list is short of most of what was done. Delete the list and keep the
  hand-written entries, which then stand under the new heading. From the
  second release on the list is complete: every crate's commits are in it.
- **Two things have to be set up first:** the repository variable
  `RUN_RELEASE_PLZ` and the `RELEASE_PLZ_TOKEN` secret, both in
  [CI and automation](ci.md#setting-up-release-plz).

To try a change to `release-plz.toml`, clone the repository into a scratch
folder, run `release-plz update --allow-dirty` there and read what it did
to `CHANGELOG.md`. A tag made up in that clone (`git tag v0.2.0 <an older
commit>`) shows what a later release would look like. Nothing is pushed.

## The release candidate

`v0.2.0-rc.1` was cut by hand, without release-plz: the workspace
version set to `0.2.0-rc.1` in a commit on `main`, an annotated tag on
that commit, and the tag pushed. The release workflow started by itself
and passed at its first run, in about ten minutes; the draft it made was
marked a pre-release because of the tag's `-`. To cut another, do the
same with the next number.

What that run showed:

- The draft held the two AppImages, a `.zsync` for each, the bill of
  materials and `SHA256SUMS`, and `sha256sum --check` passed on all of
  them as downloaded.
- `gh attestation verify` passed on both AppImages with the three
  stricter flags of [Signing a release](#signing-a-release), and failed
  when asked about another tag.
- The x86_64 AppImage, on a machine it was not built on (Arch, headless,
  `--demo`): it says its version, starts, plays, and loads the plugins
  shipped inside it. Not tried: a real desktop session, sound, the real
  service, and the aarch64 AppImage, which has still never been started.
- A published pre-release is not "the latest release" to GitHub, so the
  updater of an installed AppImage is still answered "not found" and
  offers nothing.
- The notes `--generate-notes` writes list merged pull requests only,
  and nearly everything so far was pushed without one: write the notes
  by hand before publishing.

`v0.5.0` was cut the same way on 26 December 2026: the workspace
version and `_pkgver` set to `0.5.0` and the changelog given its heading
in one commit on `main`, the tag pushed once CI had passed on that
commit. No `v0.2.0` was ever tagged. What release-plz makes of tags it
did not make itself, one of them with a pre-release part, has not been
tried: run it in a scratch clone first
([The first release](#the-first-release)).

`v0.6.0` followed on 27 December 2026 and `v0.7.0` on the 29th, by hand
once more and in the same three steps. Before tagging, hold the changelog
against `git log` since the last tag: 76 commits before `v0.7.0` had
written nothing into it.

What `v0.7.0` showed:

- CI failed twice on the commit that was to be tagged, each time in a
  test that gave a disk less time than GitHub's machine took. The tag
  waited until it passed.
- **No AppImage up to `v0.7.0` opens a Wayland window.** `build.sh` put
  Qt's Wayland platform plugins in and not the ones they load in turn
  (`plugins/wayland-shell-integration`), so Qt went on to X11: through
  XWayland where there is one, and where there is none azmusic did not
  start. It went unseen since it only shows in the log, or in the first of
  the checks below. `v0.7.1`, made the same day, has them, and the build
  now starts the AppImage in a Wayland compositor with no X11 beside it.
- An AppImage of `v0.6.0` offers the update some thirty seconds after it
  was started.

## Manual checks before publishing

Done by hand on the release candidate, as its AppImage or as a package
built from it and installed (either counts since 24 December 2026), on a
home connection and signed in where a line says so. A row of the
[parity checklist](../contributing/parity.md) is ticked when its line
here passed, so write the day and the desktop beside what you tick.
What fails goes into an issue and holds the release, or is written into
the release notes as known.

Nothing here can be done by CI: it has no sound, no desktop, no account,
and an address YouTube turns away.

### Starting and playing

- The app starts on a Wayland session and on an X11 session. On the
  Wayland one its window is a Wayland window, not one of XWayland
  (`xlsclients` does not list it; `xprop` cannot pick it).
- Search: typing shows suggestions under the field, and picking one or
  pressing Enter searches. The results list songs, albums, artists and
  playlists with the top result first; each button above them narrows
  to one kind, podcasts and episodes included.
- Search for a track and play it to the end; the next one starts.
  Starting the first takes around ten seconds signed out; the one after
  it starts within about a second.
- The queue page: jump to a song, remove one, clear; **Play next** and
  **Add to queue** from a song's menu; a queued song's menu goes to its
  artist and album and likes it; drag a song to another place,
  and move one with Alt+Up and Alt+Down; shuffle on and off puts the
  order back; repeat one and repeat all do what they say; previous goes
  back.
- Start radio from a song; let the last song of a short queue end with
  autoplay on, and the music carries on.
- Home and Explore show lists under the service's headings. **Moods &
  genres** on Explore opens the grid, and one of them opens its
  playlists.
- An album, an artist and a playlist page open from a search, show
  their cover, and **Play**, **Shuffle** and **Add to queue** work on
  each; back returns through the pages opened; **Go to artist** and
  **Go to album** in a song's menu open the right page. A playlist of
  more than a hundred songs lists them all.
- The player bar: made as narrow as the window goes, and with *Large*
  text, nothing in it is cut off or laid over anything else. *Speed* in
  the **…** menu changes the pace and not the pitch, and stands in the
  bar while it is not normal. The loudspeaker mutes and brings the volume
  back; the wheel over it, the arrow keys and a typed percentage all set
  it, in a narrow window under *Volume…* in the menu. **Ctrl+M** swaps
  the window for the mini player and back, its controls work, and its
  slider goes to another place in the song.
- Audio quality: with *Low* chosen the next song is fetched at the lower
  rate, and the song playing is not interrupted. Started with
  `AZMUSIC_LOG=debug`, the log's line "yt-dlp found the stream" names
  the codec and the rate of each.
- Podcasts: a show's page lists its episodes, one plays and can be
  queued, and a long show lists more when scrolled to its end.
- Comments: *Comments* in the player bar's **…** menu shows the playing
  song's comments; **More** fetches the next twenty; another song
  starting offers **Show its comments** and fetches nothing by itself.
- Lyrics: the **Lyrics** button in the player bar offers the Lyrics
  Overlay plugin with what it asks for; **Switch on** goes straight to
  the song's lyrics. A well-known song's lines move with the singing, and
  a press on another line takes the song there; a song no source has says
  so. **Show the line over other pages** floats the line over the foot of
  the other pages, a press on it opens the Lyrics page, and *Settings →
  Appearance → Floating lyrics → Scrolling* shows it between its
  neighbours; the mini player (Ctrl+M) shows it beside the title. With
  the plugin's network access failing (unplug, or a song only the service
  has) the service's own lyrics are shown with their source line.
- Nothing asks for lyrics nobody wants: with the Lyrics page closed and
  the line over other pages off, a few songs played with
  `AZMUSIC_LOG=debug` leave no "looking for a song's lyrics" in the log.
  The same after quitting with the page open and starting again.

### Signed in

These lines need a real account. The pages behind most of them are read
without a recorded reply to test against, so this is the only check
they get.

- Sign-in works with fresh cookies: from a browser by name, which is what
  the window opens on, and behind **Use a cookies file instead** from a
  `cookies.txt` file through the desktop's file chooser, and pasted.
  The account's name and picture appear; a restart keeps the sign-in;
  **Sign out** forgets it, and the keyring no longer holds it.
- The library's tabs each list what the web app lists: playlists,
  songs, albums, artists, liked songs, history, podcasts, uploads.
- Like a song from a row, from its menu and from the player bar; it is
  on the Liked tab. Take the like back; it leaves the tab and stays
  off it. Dislike a song and take that back; the web app agrees each
  time.
- Playlists: make one (title, description, privacy), add a song to it
  with **Add to playlist…** in the song's menu, which says so when it is
  done, and remove one, rename it, delete it after the confirmation. The web
  app shows each change. A playlist that is not yours offers no rename
  or delete.
- History: with *Add what I play to my history* on, a song
  played here appears in the web app's history; with it off, a second
  song does not.
- *Fetch audio with my sign-in* on: a song plays, and one that needs
  the account (a Premium-only song, an upload of yours) plays where it
  did not before. Off again, nothing of the sign-in is left under
  `$XDG_RUNTIME_DIR/azmusic`.
- An uploaded song plays.

### Window and system

- Media keys and the lock screen's controls work, with the title, the
  artists, the cover and a position that moves. `playerctl` can seek,
  set the volume and stop.
- The tray icon appears and its menu works: Show, Play or Pause, Next,
  Previous, Settings, Quit. Closing the window leaves azmusic in the
  tray and a click on the icon brings it back. With *Start hidden in the
  tray* on it starts there. On a desktop with no tray, closing the
  window quits.
- A second launch brings the running window forward and starts nothing
  new. With a `https://music.youtube.com/watch?v=` link it plays that
  song in the running window; with an album's, an artist's or a
  playlist's link it opens that page and plays nothing; the same for
  `azmusic://` and `youtubemusic://open?url=` links opened from a
  browser.
- On a Wayland session, with azmusic running behind another window or on
  another workspace, starting it again from the application menu brings
  its window to the front (the launcher's activation token is passed
  on). From a terminal it may only be marked as wanting attention.
- *Launch at login* on: `~/.config/autostart/io.github.azalea224.azmusic.desktop`
  appears and names the program that is running; after logging out and
  in azmusic is running. Off: the file is gone.
- Every shortcut in **Settings → About → Keyboard shortcuts** does what the list says,
  and Tab reaches every control of the main window with the focus
  always visible.
- With yt-dlp taken off the `PATH`, the notice at the top of the window
  says what is missing and how to get it; put back, **Check again**
  takes the notice away.
- Signed in to YouTube Music, **Save for offline** in a song's menu asks
  once whether to save as the account; after *Save* the song is marked
  saved, a file named after artist and title is in
  `~/.local/share/azmusic/offline/files`, *Offline* appears among the
  sources, and with the network off the song plays. **Remove saved
  copy** deletes the file. Signed out, the entry is not there.
- An album's **Save for offline** saves its songs one after another,
  the sidebar says how far it has got, and **Cancel** stops it.
- **Add to playlist…** with a song of each source that is on, and then
  **New playlist…** and that playlist under *On this computer*, makes one
  playlist that lists them all; it is still there after a
  restart, and deleting it removes no file.
- A song of a Jellyfin or a Subsonic server is saved and plays with the
  server unreachable.
- **Share: copy link** in a song's menu puts a link on the clipboard
  that opens the song in a browser and has no `si=` in it.
- **Settings → About → Log and diagnostics** (or Ctrl+Shift+D) lists the
  versions, what playback needs, the folders and the log; *Copy
  everything* gives text with the home folder written as `~` and
  nothing of the account but signed in or not.

### Settings and appearance

- A change in the settings survives a restart, and `settings.toml`
  holds it.
- The settings open at the tab that was open last. *Manage sources…*
  opens *Sources*, and *Update to…* in the sidebar *About*.
- With the old app's `settings.json` in place, *Settings → About* offers
  to import it, asks before it does, and says what did not carry over.
- Theme: *Dark* and *Light* look right. *Portal* follows the desktop's
  light or dark choice, and its accent where the desktop has one, as
  they change. *System* takes the desktop's Qt colours (on Plasma, and
  with qt6ct or a generated scheme), follows a change to them without a
  restart, and stays readable. One of the other built-in themes looks
  right.
- The sidebar: the button at its top names the source on show and lists
  the others; an album or a search left open in one is there again after
  a visit to another. The gear and the way out are at the foot, and
  **Sign out** asks first. Icons are sharp, also with *Draw the window
  without the graphics card* on.
- Accent: the theme's own, a typed `#rrggbb`, a swatch; on Plasma, the
  desktop's accent is offered and followed when it changes.
- Text size: small, medium and large each change the whole window.
- A theme file edited on disk restyles the running app, and a mistake
  in one is reported with its line instead of breaking the window.

### Plugins

- **Settings → Plugins** lists the three that ship, each off, each with
  what it asks to be allowed. Switching one on starts it and off stops
  it; both survive a restart.
- A plugin folder copied into `~/.local/share/azmusic/plugins` is
  listed after a restart. The example plugin, built as the plugin guide
  says, is one to use.
- Sleep Timer, from the player bar's **…** menu: it stands in the bar
  while it runs. Fifteen minutes, left to run out, pauses the music; *the
  end of the song* pauses as the next one would start.
- The lyrics plugin shows synced lyrics (see above).

### Discord

- With Discord's own client running, and again with Vesktop: switch on
  *Settings → Desktop → Show what I am listening to* and play a song.
  The profile says *Listening to azmusic* with the title, the artists,
  the cover and a bar that moves; pausing takes the bar away; quitting
  azmusic takes the song away within a few seconds. Nothing in CI can
  check this: the tests only ever meet a stand-in for Discord. See
  [The Discord application](#the-discord-application).
- **Add a link to the song** puts one button on the profile, which
  opens the song. **Hide it for now** clears the
  profile and playing on shows nothing.
- A fresh install has the Discord switch off. Left running for five
  minutes beside arRPC or Vesktop, the song stays on the profile.

### The release itself

- The AppImage of the release before this one, kept in a folder of yours,
  offers the new release in the settings once it is published; *Update*
  fetches it, *Restart now* comes back as the new version (check
  `--version` or the settings), and the old file's name now runs the new
  one. A draft is not offered, so this check comes last, straight after
  publishing; if it fails, see [If a release is bad](#if-a-release-is-bad).
- The same older AppImage, started with `AZMUSIC_NO_UPDATE=1`, says it
  does not update itself and asks GitHub nothing.
- `gh attestation verify` passes on each AppImage (the command is under
  [Signing a release](#signing-a-release)).
- Once there is a release key: the release has `SHA256SUMS.sig`, and
  `release-signing.sh verify` says *Good* for the two files as
  downloaded from the published release.
- Both AppImages start: the x86_64 one and, on an arm64 machine, the
  aarch64 one, which no one has run yet.
- For the first release, and after a change to how the AppImage is built:
  it starts and plays on a second distribution, one it was not built on.
- The Arch package: `makepkg -si` in `packaging/arch/azmusic` builds
  from the tag and installs; the installed azmusic starts from the
  application menu, plays, and says in the settings that it was
  installed as a package and is updated the same way.

## What the updater expects

The AppImage updates itself from the GitHub release
(`crates/azmusic-integrations/src/updater.rs`, and
[Updating](../user/updating.md) for what users are told). It depends on
the release looking the way the workflow makes it:

- The tag is `v` and a semantic version. A tag with a pre-release part
  (`v0.3.0-beta.1`) is marked as a pre-release by the workflow and is then
  never offered, because the updater asks GitHub for the latest release
  and GitHub leaves pre-releases out of that. **Do not untick
  "pre-release" on an alpha or beta**, or every user is offered it.
- The AppImages are called `azmusic-<version>-<arch>.AppImage`, with
  `x86_64` and `aarch64` for `<arch>`.
- `SHA256SUMS` is a release asset and has a line for each AppImage, in
  `sha256sum`'s format. Replacing an AppImage by hand without replacing
  `SHA256SUMS` makes every update fail (safely: nothing is changed).
- `SHA256SUMS.sig` is a release asset too, once azmusic has a release key
  built in: a signature of `SHA256SUMS` exactly as it is published.
  Changing `SHA256SUMS` afterwards, by so much as a line ending, makes
  every update fail until it is signed again.
- A build with a key reads `SHA256SUMS` strictly: every line as
  `sha256sum` writes it (a lower-case sum, two spaces or a space and a
  `*`, a name with no space or backslash in it), its own AppImage named
  once, and no AppImage of any other version. A file of a new kind may
  be added to the list; a blank line, a comment or a second version's
  AppImage makes every update fail.
- A build with a key installs no pre-release, so one marked as the
  latest release by mistake is refused instead of offered.
- A build with a key takes the AppImage only under its exact name,
  `azmusic-<version>-<arch>.AppImage` with the version of the tag. That
  is what stops an old signed release from being published again under a
  newer tag, so never rename an AppImage in a release.
- The `.zsync` files are for other update tools (AppImageUpdate, Gear
  Lever), which find them through update information embedded in the
  AppImage by `packaging/appimage/build.sh`. azmusic's own updater does
  not use them.

The checksum proves that a download is whole, not where it came from: it
is published with the file. Where it came from is what the signature
proves, and the build provenance attestation, which azmusic does not
look at but anyone can:

```bash
gh attestation verify azmusic-*.AppImage --repo Azalea224/azmusic
```

## Signing a release

Every release's `SHA256SUMS` is signed with an Ed25519 key, and azmusic
refuses an update whose signature does not verify against the keys built
into it ([decision record 10](../adr/0010-signed-releases.md)). The
checking is built (`crates/azmusic-integrations/src/updater/signature.rs`).
**The key is not made yet**: `RELEASE_KEYS` in that file is empty, and
while it is, azmusic asks for no signature and this section is something
to do before 1.0.

`packaging/release-signing.sh` does the work with `openssl` alone. It
asks the network nothing.

### Once: making the key

On a machine you trust, away from the repository:

```bash
packaging/release-signing.sh new-key ~/azmusic-release.pem
```

It prints the public half. Put that line into `RELEASE_KEYS`, commit it,
and release: from that version on, an AppImage takes only signed
releases. The release that first carries the key should itself be
signed, though the versions before it cannot tell.

Where the key lives is yours to decide. What this handbook assumes is
the careful way: the key never goes to GitHub, not as a secret of the
release workflow either, and is used by hand on your own machine. Keep a
copy somewhere that survives that machine (a password manager, a
hardware token, paper). **If the key is lost, no AppImage that knows it
takes another update**, and every user has to fetch one release by hand.
If it leaks, whoever has it and the GitHub account can reach every user:
replace it, as below, and say so in the release notes.

### Each release

After the workflow has drafted the release and you have tested it:

```bash
azmusic=/path/to/your/checkout
version=1.0.0
commit=$(git -C "$azmusic" rev-parse "v$version^{commit}")
mkdir sign && cd sign
gh release download "v$version" --repo Azalea224/azmusic
for appimage in azmusic-*.AppImage; do
    gh attestation verify "$appimage" --repo Azalea224/azmusic \
        --signer-workflow Azalea224/azmusic/.github/workflows/release.yml \
        --source-ref "refs/tags/v$version" --source-digest "$commit"
done
"$azmusic/packaging/release-signing.sh" sign ~/azmusic-release.pem "$version" SHA256SUMS
gh release upload "v$version" --repo Azalea224/azmusic SHA256SUMS.sig
```

Every file of the draft is downloaded, not only the list, because
`sign` holds the list to the files: it signs only when each line is one
`sha256sum` writes, each file the list names is there and matches, no
file is named twice, and every AppImage in it is this version's. It
refuses a version with a pre-release part.

That check is what keeps the signature from saying more than you mean.
A list checked the easy way, with `sha256sum --check --ignore-missing`,
passes with a line in it for a file that is not there: a second sum for
the AppImage written so that `sha256sum` takes it for another file, or a
sum for the AppImage of a version to come. Whoever holds the account
could put such a line in the draft, wait for the signature and then
swap the file. **Do not sign a list by any other means than `sign`**,
and do not edit one.

`sign` does not know where the files came from. The attestation does,
and only as far as it is asked: `--repo` alone says that some workflow
of the repository built the file, and whoever holds the account can add
a workflow. The three other flags hold it to the release workflow, the
tag, and the commit that **your own checkout** has for that tag, which
should be one you have looked at: a tag can be moved. If the draft was
made by running the workflow by hand instead of by pushing the tag, the
attestation names the branch it was run from; leave `--source-ref` out
then and keep `--source-digest`. The `gh attestation verify` line has
been run against `v0.2.0-rc.1` and passes; the lines around it (the
download of a draft, `sign`, the upload) have not been run against a
release.

**Pre-releases are not signed.** An azmusic with the key installs no
alpha or beta whatever it carries, so a signature on one buys nothing
and `sign` refuses.

Then publish. To check what users will check, download the two files
from the published release into a fresh folder and run, there:

```bash
"$azmusic/packaging/release-signing.sh" verify "$("$azmusic/packaging/release-signing.sh" public ~/azmusic-release.pem)" SHA256SUMS SHA256SUMS.sig
```

### What a signature does not do

- It has no end. Every release ever signed stays one the key vouches
  for, so a release found to be bad cannot be taken back by deleting it:
  whoever holds the account could publish it again. The cure is a newer
  release, which every azmusic prefers.
- It cannot make GitHub show a release. Whoever holds the account can
  keep users on an old version by publishing nothing.
- It says the list is yours. That the list is right is what the checks
  above are for.

### Replacing the key

1. Make a new key and add its public half to `RELEASE_KEYS` beside the
   old one. Release that, signed with the old key.
2. Sign every release from then on with both: run `sign` once with each
   key, naming a file for each signature as the last argument, and join
   the two into one `SHA256SUMS.sig`, a line each. A build that knows
   either key takes the release. azmusic reads the first eight lines.
3. When every user can be expected to have a build that knows the new
   key, take the old one out of `RELEASE_KEYS` and sign with the new one
   alone. A user who skipped all the releases in between is refused the
   update and told why, and fetches one by hand.

Until the first release is published GitHub answers the updater with "not
found", which it takes to mean that there is no release.

## The Discord application

What a profile shows is published under a Discord application, and the
words after *Listening to* are that application's name. azmusic has one
of its own and never borrows another program's. Its id is the constant
`APPLICATION_ID` in `crates/azmusic-integrations/src/discord.rs`, filled
in on 24 December 2026; a build where that is empty says in its settings
that it is not set up for Discord, and looks for Discord not at all.

How it was set up, for whoever has to do it again or forks azmusic:

1. At <https://discord.com/developers/applications>, make an application
   named `azmusic`. The name is what people read, so no service's name
   goes in it. Its icon is azmusic's own.
2. Under *Rich Presence*, *Art Assets*, upload azmusic's icon with the
   key `azmusic` (`FALLBACK_IMAGE_KEY`). It is shown for a song that has
   no cover; a song's own cover is sent as a web address and needs no
   asset.
3. Paste the *Application ID* (a number, not a secret) into
   `APPLICATION_ID`.

No bot, no OAuth and no client secret are involved, and nothing else on
that page needs filling in. To try an id without building it in, or to
publish a fork under its own application, start azmusic with
`AZMUSIC_DISCORD_APP_ID=<id>`.

The id is public and anyone can publish under it, as with every program
that does this. The account that owns the application is what to look
after: whoever has it can rename what every user's profile says.

## Nightly builds

The nightly workflow builds `main` every night and replaces the assets of
the `nightly` pre-release. Nothing is signed or promised; it exists so
testers can try a fix without building.

A nightly AppImage does not update itself to the next nightly. Its own
updater offers it a tagged release once one is newer than the version in
`Cargo.toml` it was built from, like any other build. Its embedded update
information names the `nightly` release, so AppImageUpdate and the like
take it from one nightly to the next.

## If a release is bad

Do not delete the tag or the release. Mark the release as a pre-release,
fix forward, and publish a patch release. Marking it as a pre-release also
stops AppImages from offering it; those that already updated get the patch
release offered like any other.
