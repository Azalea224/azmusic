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
   x86_64 and aarch64, generates checksums and a software bill of
   materials, and creates a draft GitHub release. If the workflow does not
   start by itself, see
   [Setting up release-plz](ci.md#setting-up-release-plz).
5. **Test the draft.** Download each AppImage and run through the manual
   checks below.
6. **Publish the draft.**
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

## Nightly builds

The nightly workflow builds `main` every night and replaces the assets of
the `nightly` pre-release. Nothing is signed or promised; it exists so
testers can try a fix without building.

## If a release is bad

Do not delete the tag or the release. Mark the release as a pre-release,
fix forward, and publish a patch release.
