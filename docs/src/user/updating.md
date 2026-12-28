# Updating

How azmusic is kept up to date depends on how it was installed.

| Installed as | Updated by |
|---|---|
| AppImage | azmusic itself, when you say so |
| Arch package (`azmusic`, `azmusic-git`) | pacman, or building the package again |
| A build from a checkout | `git pull` and building again |

Only the AppImage updates itself. Everywhere else *Settings → About*
says so and azmusic never asks anyone about new versions.

yt-dlp is separate from all of this: it is its own program, and you update
it the way you installed it.

## The AppImage

About half a minute after it starts, azmusic asks GitHub once which
release is the latest. If that is newer than what is running, the sidebar
says so, and a press there opens *Settings → About*, with a link to what
changed. Nothing is downloaded at that point.

Press **Update** and azmusic downloads the new AppImage, checks it, and
puts it where the old one is: same folder, same file name. The file name
does not change, so one that has a version number in it will be out of
date; rename it if that bothers you, while azmusic is closed. The azmusic
that is running carries on as it was. **Restart now** closes it and starts
the new version; or just carry on, and the new version runs the next time
you start azmusic.

**Check now** in *Settings → About* looks straight away.

If an update fails, the settings say why and the AppImage you have is left
exactly as it was.

### Which versions are offered

Tagged releases that are not marked as pre-releases, when they are newer
than what you are running. If you run an alpha, a beta or a nightly build,
you are offered the next full release once there is one, and never another
pre-release or nightly; get those from the
[releases page](https://github.com/Azalea224/azmusic/releases) by hand.

### Where the AppImage is kept

azmusic can only replace an AppImage it is allowed to write: the file must
be yours, and so must the folder it is in. One kept in your home folder
(`~/Applications`, say) is fine. One that an administrator put in `/opt`
is not, and azmusic then behaves like a packaged one and leaves updating
to whoever put it there.

### What is sent

One request to `api.github.com` for the check, and requests to GitHub for
the files when you update. They carry the name `azmusic` and its version,
and nothing else: no sign-in, no identifier, nothing about your machine or
your music. GitHub sees your address, as any site you visit does.

### What is checked, and what that proves

- Everything is fetched from GitHub over HTTPS. A link that leads anywhere
  else is refused.
- The download must be exactly as long as GitHub says the file is.
- Its SHA-256 checksum must match the release's `SHA256SUMS` file.
- It must be a program, not an error page.

This catches a download that was cut short or damaged. It does not protect
against a release that was itself tampered with: the checksums come from
the same release as the file, so whoever could replace one could replace
the other.

That is what a release's signature is for. Each release is to carry
`SHA256SUMS.sig`, a signature of the checksum file made with a key that
is kept away from GitHub, and azmusic has the other half of that key
built in. An azmusic with the key:

- installs nothing whose checksum file the key has not signed, so taking
  over the project's GitHub account is not enough to reach you through
  the updater;
- installs only an AppImage named for the version the release claims to
  be, from a list that names no other version's, so an old release
  cannot be offered to you again under a newer number;
- installs no alpha or beta, even one marked as the latest release;
- says why in the settings when you press **Check now** or **Update** and
  a release fails one of these, and leaves your AppImage as it was. The
  look at start-up says nothing about a release it will not install.

A release that was signed stays signed. One that turns out to be bad is
put right by a newer one, which azmusic prefers; the signature cannot
stop whoever holds the GitHub account from keeping an old release on
show, only from passing off something the project never released.

**The versions before the key exists have none built in.** They ask for no
signature, and what you are trusting with them is GitHub and the azmusic
project's account there. The release notes say from which version on
updates are signed. The first signed version can only be reached from
one that is not, so that one step is trusted the old way.

Other update tools (AppImageUpdate, Gear Lever) do not look at the
signature.

To check a download against how it was built, use GitHub's build
provenance, which each release's AppImages are signed with:

```bash
gh attestation verify azmusic-*.AppImage --repo Azalea224/azmusic
```

That proves the file was built by azmusic's release workflow from the
tagged source. azmusic does not run this check itself.

### Switching it off

- **Settings → About → Look for a newer version when azmusic starts** stops the look at start-up.
  *Check now* still works.
- Starting azmusic with `AZMUSIC_NO_UPDATE=1` in the environment switches
  the whole thing off, as if it were not an AppImage. This is meant for
  people who hand out the AppImage some other way.

### Other update tools

A release AppImage also carries the standard AppImage update information,
and each release has a `.zsync` file beside it, so AppImageUpdate, Gear
Lever and similar tools can update it too. They download only the parts
that changed. Use them or azmusic's own updater, whichever you like; they
do not get in each other's way.
