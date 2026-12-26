# 13. Songs are saved by programs the user installs, and kept by azmusic

**Status:** [Record 14](0014-add-on-sources.md) replaced the part on streamrip on 26 December 2026.
Accepted, 25 December 2026. Asked for by the project owner
([issue 1](https://github.com/Azalea224/azmusic/issues/1), then the
roadmap, then in so many words on this day), who named yt-dlp and
streamrip as the programs to save with. It amends
[record 12](0012-tidal.md) in one place: a Tidal song that was saved
plays in azmusic's own engine. What was found in streamrip while this
was built is set out below; **the owner was shown it on the same day
and decided to keep saving from Tidal through streamrip.**

## Context

People want their music with no network: on a train, when a service is
down, when YouTube refuses the address for a while. They also want one
list that holds songs from several places, which no service's playlists
can: a service only lists its own.

The roadmap had sketched saving as "ordinary local files that the local
files provider plays". Building it that way would have made a saved song
a different song: another id, no like button, no radio, no page at its
service, and a playlist that mixes sources would have had to wait for
each download before it could list a song at all.

## Decision

- **A saved song stays the song it was.** It keeps its id and its
  source. The core keeps an offline library (an index and a folder of
  files under `$XDG_DATA_HOME/azmusic/offline`) and, when a track with a
  saved file is to play, opens the file and asks its source nothing.
  Everything else about the song still goes to its source when there is
  a network.
- **The files are ordinary files.** Audio as it came, named after the
  artist and the title, which a person can copy elsewhere. azmusic adds
  no protection of its own.
- **Each source saves in its own way** (`Provider::save`), and the core
  believes nothing it is handed: a source is told a folder and a plain
  name, and what comes back is checked to be that file and nothing else.

  | Source | How | Whose sign-in |
  |---|---|---|
  | YouTube Music | yt-dlp, the audio as it is | The account's, always, after a notice the first time |
  | Jellyfin | The server's download of the original file | The key azmusic holds; a server that forbids downloads is obeyed |
  | Subsonic | The server's download of the original file | As for streams |
  | Tidal | [streamrip](https://github.com/nathom/streamrip) | streamrip's own, which the user makes in streamrip |
  | Local files | Nothing to do: they are files already | |

- **One song at a time, with a pause between two, and three failures in
  a row from one source end the batch for that source's songs.** Every
  save from YouTube is a request to YouTube; this is the same care the
  core takes over streams. A failure the source was not asked about (it
  is switched off, it cannot save) does not count, and another source's
  songs go on.
- **Saving from YouTube Music always goes as the signed-in account**,
  whatever "Fetch audio with my sign-in" says, and only somebody signed
  in can save. The user is told so once, before the first save, and
  nothing is saved until they agree (`Provider::save_notice`).
- **streamrip is to saving what TIDAL Hi-Fi is to playing.** The user
  installs it, signs it in to Tidal and updates it. azmusic never
  downloads or bundles it, offers saving from Tidal only while it is
  installed, and hands it a track's number, a folder and a quality:
  nothing about the account, no token and no application id.
- **Offline playlists are kept on this computer only** and hold songs of
  any source, local files among them. Adding a song saves it where its
  source can. They and the saved songs are shown as one more source,
  *Offline*, which appears by itself the first time something is saved.

## What the services' terms say of this

- **YouTube.** Its terms of service allow downloading only where YouTube
  itself offers it. Saving with yt-dlp is outside that, as finding
  streams with it already is ([record 3](0003-no-web-view.md)), and
  saving goes as the account, which is what YouTube could act against.
  The notice says so.
- **Tidal.** The Developer Terms quoted in records 11 and 12 allow no
  copies of its catalogue to be kept. azmusic's own application, the
  one each user registers, is not used for saving at all.
- **Jellyfin and Subsonic** are the user's own servers and their own
  files.

## What was found in streamrip

Read in its source (2.2.0) on 25 December 2026, while this was built:

- It asks Tidal in the name of **an application id that is built into
  it**, not one its user registered. Record 12 ruled that out for
  azmusic itself.
- It has a step, with a key written into the source, that **undoes the
  encryption of files Tidal hands it encrypted**. azmusic asks for CD
  quality at most, below the tier that step was written for, but cannot
  tell whether a given file went through it.

Neither is in azmusic, and azmusic passes it nothing to do either with.
But azmusic starts the program that does both, and that is as near as
this project has come to the two things record 12 said it would not do.
The owner asked for streamrip by name before this was known in this
detail, was then shown the two points above, and decided on 25 December
2026 to keep it. That decision is about starting a program the user
installed and signed in to. It does not move either thing into azmusic:
no application id from anywhere but the user's own registration, no
decryption, and streamrip's sign-in is never read. Taking Tidal saving
out again, should that be wanted, is one module (`streamrip.rs` in the
Tidal provider) and a capability.

## Consequences

- A Tidal song that was saved plays in azmusic's engine, gapless and at
  any speed, where record 12 has Tidal's songs play in TIDAL Hi-Fi only.
- Saved songs take disk space until the user removes them. Taking a song
  out of an offline playlist, or deleting the playlist, removes no file.
- What is saved from YouTube is the stream as YouTube gives it (Opus in
  WebM, or AAC), with no tags inside the file: azmusic keeps what it
  knows of the song in its own index. Files from the other sources carry
  their tags.
- yt-dlp and streamrip change without notice, and so do the services.
  **None of it has met the real service**: no song was fetched from
  YouTube while this was built, so as not to draw on the owner's
  address; there is no Tidal account and streamrip was not installed;
  Jellyfin and Subsonic met stand-in servers only. The command line
  yt-dlp is given did meet yt-dlp itself (2026.12.12, on 2026-12-25),
  saving a made-up song from a local file with no network, also under
  a configuration of the kind that would spoil a save.
- **What has met the real thing since (2026-12-26).** The owner saved a
  song from YouTube Music the day before: Opus at 132 kbit/s, the best
  there is without a Premium membership. streamrip 2.2.0 was installed
  and given azmusic's command line with no network and no account: it
  took every option and went on to ask Tidal's sign-in host. A
  subscriber's save from Tidal was reported to have come as an `.m4a`
  file. That run was not seen; what fits it is a fault of streamrip's
  that azmusic cannot get around (its issue 974: Tidal now lists a
  lossless song's pieces in XML, streamrip reads JSON only and steps
  down a quality without failing, which its source bears out).
- **A save that worked may still have something to say.** A provider
  hands back a note with the file (`SavedFile::note`), in words of its
  own, and the core passes on the first of a batch, as it does with
  failures. Tidal's saver says when a song asked for without loss came
  otherwise. The song is kept: the quality is a wish, and refusing it
  would count as a failure and end the batch.
