# 14. A music source can be a program installed afterwards, and Tidal is one

**Status:** Accepted, 26 December 2026. Decided by the project owner on
that day, after being shown how another client (SONE) plays Tidal
without loss and why azmusic could not do the same under
[record 12](0012-tidal.md). It replaces record 12 and the part of
[record 13](0013-saving.md) about streamrip: azmusic itself no longer
has anything to do with Tidal.

## Context

Tidal was built in twice over, and neither way was good. Playing went
through TIDAL Hi-Fi, a second player that azmusic steered from outside,
because Tidal's developer terms allow playback only in Tidal's own
player. Saving went through streamrip, which signs in by a code and,
with version 2.2, brings AAC where FLAC was asked for.

SONE, another client for Linux, plays Tidal without loss in its own
engine. It signs in as one of Tidal's own applications, whose ids it
carries, and asks the interface those applications use. That breaks
Tidal's terms of use, and azmusic's rule was never to use an application
id taken from Tidal's own programs.

The owner wants that way of playing, and does not want azmusic to carry
it.

## Decision

1. **azmusic can load a music source that was installed after it.** An
   *add-on source* is a program in a folder of its own, with a
   `source.toml` beside it. azmusic starts the program when the source
   is on and something is asked of it, and speaks to it over its
   standard input and output. To the core it is a `Provider` like any
   other: the `azmusic-provider-remote` crate holds both ends, so a
   provider written for azmusic becomes an add-on with one call
   (`serve`), and the same conformance suite judges it.
2. **Tidal is such an add-on, in a repository of its own**
   (`azmusic-tidal`), and nothing of Tidal stays here: not the provider,
   not TIDAL Hi-Fi, not streamrip, not the developer application. What
   that add-on does, and what it risks, is its repository's to record.
3. **A source may have something the user must agree to before it is
   switched on** (`Provider::notice`). The core keeps such a source off,
   and asks it nothing, until the user has agreed to those very words;
   changed words are agreed to afresh. An add-on says its notice in
   `source.toml`, so it is shown before the program is ever started.
4. **azmusic says that the add-on exists, and does not install it.** The
   settings list the add-ons azmusic knows of that are not installed,
   with what each is and where to get it. azmusic downloads no program:
   an add-on is installed as yt-dlp is, by a package or by hand.

## How an add-on is found

In `<folder>/<name>/source.toml`, where `<folder>` is, in this order:
each folder in `AZMUSIC_SOURCES` (for development),
`$XDG_DATA_HOME/azmusic/sources`, and `lib/azmusic/sources` beside the
program's prefix. The first folder that has a source of an id wins. A
source whose id is one azmusic has built in is passed over.

```toml
id = "tidal"                # the provider id: lowercase letters, digits, '-'
name = "Tidal"              # shown in the window
version = "0.1.0"
protocol = 1                # the version of the link it speaks
program = "azmusic-tidal"   # a file in this folder; no '/' in it
notice = """
Whole sentences the user agrees to before the source is switched on.
"""

# What the source is before its program has said so itself (see `hello`
# below, which takes over once it has). All of it may be left out.
capabilities = ["search", "library"]
sign_in_methods = ["pasted_link", "link"]
track_url = "https://tidal.com/browse/track/{id}"

[[links]]
host = "tidal.com"
path = "/browse/track/"
kind = "track"
```

The program is started with no arguments, in a process group of its own,
with `AZMUSIC_SOURCE_PROTOCOL=1` in its environment. It is ended when
azmusic quits, and when the source is switched off.

## The link

Lines of JSON, one message a line, UTF-8, at most 16 MiB a line. What the
program writes to its standard error is its log: azmusic passes the
lines on to its own at debug level, and the program must write nothing
there that a provider would not log.

azmusic to the add-on:

- `{"id": 7, "call": "search", "args": {…}}`: one method of the provider
  interface. Answered by `{"id": 7, "ok": …}` or
  `{"id": 7, "err": <ProviderError>}`.
- `{"cancel": 7}`: the answer to 7 is no longer wanted. The add-on stops
  the work and need not answer.
- `{"answer": 3, "ok": …}` or `{"answer": 3, "err": "…"}`: the answer to
  something the add-on asked.

The add-on to azmusic:

- `{"hello": {…}}`, once, first: what the provider is. See below.
- `{"changed": {…}}`: the same, whenever any of it changes.
- `{"ask": 3, "secret": {"get": null}}`, `{"set": "…"}`, `{"delete":
  null}`: the one secret azmusic keeps for this source, in the store
  the user chose. An add-on keeps no sign-in anywhere else.

`hello` and `changed` carry what the provider interface answers without
waiting: `capabilities`, `sign_in_methods`, `save_notice`,
`track_url` (a pattern with `{id}` in it, or none) and `links` (the
addresses of the service's own pages: for each a host, a path that
starts so, and whether it is a track, an album, an artist or a
playlist; what follows the path is the id). `plays_folders` and
`application` are not offered to an add-on.

A call is named after the method (`playback`, `save`, `auth_state`,
`sign_in`, `sign_out`, `sign_in_link`, `sign_in_page`, `requirements`, `home`,
`explore`, `moods`, `category`, `search`, `search_suggestions`, `track`,
`album`, `artist`, `playlist`, `library`, `rate`, `playlist_add`,
`playlist_remove`, `playlist_create`, `playlist_edit`,
`playlist_delete`, `report_played`, `lyrics`, `comments`, `podcast`,
`radio`), and its arguments and its answer are the method's own, written
as serde writes them.

- **`playback` answers a stream, never a player of the add-on's own.**
  A stream may come in pieces (`StreamDescriptor::pieces`): a beginning
  and numbered parts, which is how a service that hands a song out as a
  DASH manifest is played without the add-on fetching it.
- **`save` writes on the same computer**, into the folders the target
  names, and the core believes nothing it answers, as with any provider.
- An add-on that does not answer is given up on after two minutes a
  call (a save has the core's own limit). One that ends is started
  again the next time something is asked, at most once every ten
  seconds; what was waiting for it fails with words that say so.

## Consequences

- An add-on runs with all the user's rights. It is not a plugin and
  nothing confines it: installing one is trusting it, as with yt-dlp.
  The notice is for a risk the user takes with a service, not for that.
- The provider interface is now also a wire format. A change to a type
  it carries is a change to the link; `protocol` is raised when an old
  add-on would misread a new azmusic.
- What plays in a provider's own player (`Capability::OwnPlayer`,
  record 12) stays in the core, tested with the made-up service, and is
  not offered over the link. No provider uses it for now.
- Whoever had Tidal switched on finds it gone after an update, with the
  add-on offered in the settings. `tidal` stays in their
  `settings.sources.enabled`, as a name of no provider there is, and
  takes effect again once the add-on is installed and agreed to.
- TIDAL Hi-Fi and streamrip are no longer optional dependencies of the
  packages.
