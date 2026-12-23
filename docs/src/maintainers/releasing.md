# Releasing

> **Status:** no release has been cut yet. The first, `v0.2.0`, is a
> rehearsal ([roadmap](https://github.com/Azalea224/azmusic/blob/main/ROADMAP.md),
> milestone 6): fix this page with what it turns up. What has run: `ci.yml`,
> and release-plz as a dry run on a developer's machine, which is where
> [The first release](#the-first-release) comes from. What has not: the
> release-plz workflow and the release workflow.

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

## The first release

A release that follows another needs nothing but the steps above. The
first one differs in three ways, found in a dry run (`release-plz update`
in a scratch clone, 23 December 2026):

- **release-plz does not choose its version.** With no tag to count from
  it releases the version in `Cargo.toml` as it stands. That is why the
  workspace already says `0.2.0`.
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

## Manual checks before publishing

- The app starts on a Wayland session and on an X11 session.
- Search for a track and play it to the end; the next one starts.
- Media keys work. The tray icon appears and its menu works; closing the
  window leaves azmusic in the tray and a click on the icon brings it back.
- Start radio from a song; let the last song of a short queue end with
  autoplay on, and the music carries on.
- A second launch with a `https://music.youtube.com/watch?v=` link plays
  that song in the running window.
- On a Wayland session, with azmusic running behind another window or on
  another workspace, starting it again from the application menu brings
  its window to the front (the launcher's activation token is passed
  on). From a terminal it may only be marked as wanting attention.
- *Launch at login* on: `~/.config/autostart/io.github.azalea224.azmusic.desktop`
  appears and names the program that is running; after logging out and
  in azmusic is running. Off: the file is gone.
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
- `gh attestation verify` passes on each AppImage (the command is under
  [What the updater expects](#what-the-updater-expects)).
- For the first release, and after a change to how the AppImage is built:
  it starts and plays on a second distribution, one it was not built on.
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
the stronger check. azmusic does not look at it; anyone can:

```bash
gh attestation verify azmusic-*.AppImage --repo Azalea224/azmusic
```

Releases are to be signed as well, with a key built into azmusic that the
updater checks, before 1.0
([decision record 10](../adr/0010-signed-releases.md)). That is not built
yet.

Until the first release is published GitHub answers the updater with "not
found", which it takes to mean that there is no release.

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
