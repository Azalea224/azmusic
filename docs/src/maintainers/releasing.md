# Releasing

> **Status:** the workflows exist but no release has been cut with them yet.
> The x86_64 AppImage build is tested; the aarch64 build, release-plz and
> the release workflow itself have never run. Treat the first release as a
> rehearsal and fix this page afterwards.

Releases are mostly automatic. A maintainer's job is to merge one pull
request and check the result.

## Versions

- `0.x.y` before feature parity; `1.0.0` is the parity release.
- Versions follow [Semantic Versioning](https://semver.org). For azmusic,
  "breaking" means: the settings file can no longer be read, or a plugin
  that worked stops loading.
- All crates in the workspace share one version.

## Steps

1. **`release-plz` keeps a release pull request open.** It bumps the version
   and writes the changelog from commit titles since the last release.
2. **Read the changelog in that pull request.** Fix misleading entries by
   editing the pull request. Check the parity checklist and roadmap are up
   to date.
3. **Merge it.** `release-plz` tags the commit `vX.Y.Z`.
4. **The tag starts the release workflow.** It builds the AppImages for
   x86_64 and aarch64 with a `.zsync` file each, generates checksums and
   a software bill of materials, and creates a draft GitHub release. If the workflow does not
   start by itself, see
   [Setting up release-plz](ci.md#setting-up-release-plz).
5. **Test the draft.** Download each AppImage and run through the manual
   checks below.
6. **Publish the draft.** From this moment every AppImage older than it
   offers it to its user: see [What the updater expects](#what-the-updater-expects).
7. **Update `packaging/arch/azmusic/PKGBUILD`**: set `pkgver` and the
   checksum, and build it once with `makepkg`. Carry any change to how it
   builds over to `packaging/arch/azmusic-git/PKGBUILD`, its twin.

## Manual checks before publishing

- The app starts on a Wayland session and on an X11 session.
- Search for a track and play it to the end; the next one starts.
- Media keys work. The tray icon appears and its menu works; closing the
  window leaves azmusic in the tray and a click on the icon brings it back.
- Start radio from a song; let the last song of a short queue end with
  autoplay on, and the music carries on.
- A second launch with a `https://music.youtube.com/watch?v=` link plays
  that song in the running window.
- Sign-in still works with fresh cookies.
- A theme file edited on disk restyles the running app.
- The lyrics plugin shows synced lyrics.
- The AppImage of the release before this one, kept in a folder of yours,
  offers the new release in the settings once it is published; *Update*
  fetches it, *Restart now* comes back as the new version (check
  `--version` or the settings), and the old file's name now runs the new
  one. A draft is not offered, so this check comes last, straight after
  publishing; if it fails, see [If a release is bad](#if-a-release-is-bad).
- The same older AppImage, started with `AZMUSIC_NO_UPDATE=1`, says it
  does not update itself and asks GitHub nothing.
- With Discord's own client running, and again with Vesktop: switch on
  *Show what I am listening to on my Discord profile* and play a song.
  The profile says *Listening to azmusic* with the title, the artists,
  the cover and a bar that moves; pausing takes the bar away; quitting
  azmusic takes the song away within a few seconds. Nothing in CI can
  check this: the tests only ever meet a stand-in for Discord. See
  [The Discord application](#the-discord-application).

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
- The `.zsync` files are for other update tools (AppImageUpdate, Gear
  Lever), which find them through update information embedded in the
  AppImage by `packaging/appimage/build.sh`. azmusic's own updater does
  not use them.

The updater proves that a download is whole, not where it came from: the
checksum is published with the file. The build provenance attestation is
the stronger check, and is made only on a public repository:

```bash
gh attestation verify azmusic-*.AppImage --repo Azalea224/azmusic
```

While the repository is private GitHub answers the updater with "not
found", which it takes to mean that there is no release. Self-updating
starts working when the repository is public.

## The Discord application

What a profile shows is published under a Discord application, and the
words after *Listening to* are that application's name. azmusic has one
of its own and never borrows another program's. Its id is the constant
`APPLICATION_ID` in `crates/azmusic-integrations/src/discord.rs`; while
that is empty the settings say that this build is not set up for
Discord, and nothing looks for Discord at all.

To set it up, once:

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
