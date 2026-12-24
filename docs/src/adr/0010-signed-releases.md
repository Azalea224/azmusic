# 10. Releases are signed, and the updater checks

**Status:** Accepted, December 2026. Decided by the project owner. The
checking was built on 24 December 2026; **the key is not made yet**, so
no release is signed and no build asks for a signature. See *As built*
at the end.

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

## As built

What was left to whoever built it, and how it was settled
(`crates/azmusic-integrations/src/updater/signature.rs`):

- **What is signed is `SHA256SUMS`**, not each AppImage. The updater
  already holds a download to that list, so one signature of a small
  file covers every processor's AppImage, and signing needs no
  hundred-megabyte file on the machine that holds the key.
- **The format is bare Ed25519**: the 64 bytes of the signature in
  base64, one line of `SHA256SUMS.sig` for each key; a public key is its
  32 bytes in base64. `openssl` alone makes and checks one
  (`packaging/release-signing.sh`). minisign and OpenSSH's signature
  format were the other candidates; each would have needed its tool on
  the maintainer's machine or a parser of its envelope in azmusic, for
  nothing this needs.
- **The checking is the system's OpenSSL's**, through the binding HTTPS
  already brings in. No new library, and none built from its own sources.
- **A signed list only vouches for the names in it**, so a build with a
  key takes the AppImage only under `azmusic-<version>-<arch>.AppImage`
  with the version of the release's tag. Otherwise an old release, signed
  in its day, could be published again under a newer tag and be taken as
  an update. Withholding a release altogether is not something a
  signature can stop.
- **The list is read strictly, and as one release's.** Whoever signs
  checks a list with `sha256sum`, and a looser reader would take a line
  that `sha256sum` reads as another file, or passes over as missing. So
  a build with a key takes a list only when every line is exactly what
  `sha256sum` writes, its AppImage is named once, and every AppImage in
  it is that version's; and the signing script signs only such a list,
  with every file it names beside it. An independent review found the
  gap on the day the checking was written, before any key existed.
- **No pre-release is installed by a build with a key.** A signature has
  no end, so every signed beta would stay something the account's holder
  could mark as the latest release. Pre-releases are not signed.
- **A signature cannot take a release back.** There is no expiry and no
  list of withdrawn releases; a bad release is answered with a newer
  one. Withholding and replaying the newest signed release are what
  holding the account still allows.
- **A degenerate key is refused.** OpenSSL accepts the handful of public
  keys anyone can sign for; one of those in the list of keys counts as a
  key that cannot be read.
- **Several keys may be built in, and a release may carry several
  signatures**; any pair that verifies will do. That is how a key is
  replaced.
- **A key that cannot be read stops updates.** A slip in the list of keys
  makes azmusic stricter, never laxer, and a test reads every key in it.
- **With no key built in, no signature is asked for.** That is every
  build until the owner has made the key.
- **Where the key is kept is still the owner's to decide.** The handbook
  describes keeping it away from GitHub and signing each release by hand
  after checking the draft's provenance, which is the option that makes
  the signature worth something if the GitHub account is taken over. A
  key held as a workflow secret would sign whatever the account's holder
  asked it to.
