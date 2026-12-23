# 10. Releases are signed, and the updater checks

**Status:** Accepted, December 2026. Decided by the project owner. Not
built yet; it is due before 1.0.

## Context

An azmusic running from an AppImage can replace itself with a newer
release. Before it does, it checks that the download is as long as GitHub
says and that its SHA-256 matches the release's `SHA256SUMS` file.

That proves the download is whole. It does not prove who made it: the
checksums come from the same release as the file, so whoever can replace
one can replace the other. Anyone who gets hold of the project's GitHub
account, or of a token allowed to publish releases, could have every
AppImage run a program of theirs the next time its user presses *Update*.

Each release also carries GitHub's build provenance, which says the file
was built by the release workflow from the tagged source. azmusic does
not look at it; a user can, with `gh attestation verify`.

| Option | Assessment |
|---|---|
| Leave it | No work. What is trusted is GitHub and the project's account there. |
| **A signature, checked against a key built into azmusic** | An update needs the project's signing key as well as its GitHub account. Costs a key that has to be kept safe for as long as releases are made. |
| Check GitHub's provenance inside azmusic | No key to keep, but a large dependency and a tie to GitHub's signing service in a program that otherwise needs neither. |

## Decision

- **Every release's AppImages are signed with an Ed25519 key**, and the
  signatures are published with the release.
- **The public key is built into azmusic.** The updater refuses a download
  whose signature does not verify against it, and leaves the AppImage it
  is running from as it was, as it does when a checksum is wrong.
- The checksum and the length are still checked, and build provenance is
  still made.
- **This is in place before 1.0.** The `0.x` releases before it update on
  the checksum alone.

Not decided, and left to whoever builds it:

- The signature's format, and the tool that makes it.
- Where the signing key is kept: away from GitHub and used by hand at each
  release, or as a secret the release workflow may use after a person
  approves.
- How a key is replaced. At the least, a release can be signed with the
  old key and carry the new one inside.

Checking the signature must not bring in a C library built from its own
sources ([record 8](0008-packaging.md)).

## Consequences

- Taking over the GitHub account is no longer enough to reach users
  through the updater.
- There is a key to keep. If it is lost, no AppImage accepts another
  update, and every user has to fetch one release by hand.
- Releasing gains a step, and the maintainer handbook has to describe it
  before the first signed release.
- Other update tools (AppImageUpdate, Gear Lever) do not look at this
  signature. They go on trusting the release as they did.
- The first versions that check a signature can only be reached from
  versions that do not, so the changeover release itself is trusted the
  old way.
