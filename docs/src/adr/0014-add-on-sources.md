# 14. A music source can be a program installed afterwards, and Tidal is one

**Status:** Accepted, 26 December 2026. Decided by the project owner on
that day, after being shown how another client (SONE) plays Tidal
without loss and why azmusic could not do the same under
[record 12](0012-tidal.md). It replaces record 12 and the part of
[record 13](0013-saving.md) about streamrip: azmusic itself no longer
has anything to do with Tidal. The parts on when a program is ended,
on what azmusic believes of an answer and on the limits of the link were
tightened the same day, after a review of the first build, and again
after a review of that: a late call no longer ends the program.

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
source whose id is one azmusic has built in is passed over, and
`ytmusic`, `local`, `jellyfin`, `subsonic` and `offline` are never an
add-on's id, whether or not that source was set up in this run: an id is
also the key a sign-in is kept under.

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
with `AZMUSIC_SOURCE_PROTOCOL=1` in its environment. It is ended, with
everything it started:

- when azmusic quits, and when it is told to end at once (a second
  Ctrl+C, or a window that does not close);
- when the source is switched off and nothing waits for the program.
  A song queued from a source still plays after the source is switched
  off, and that starts the program again; a program that runs while its
  source is off is ended once nothing has been asked of it for three
  minutes;
- when it is stuck (below), does not read what it is sent, or sends a
  line longer than a line may be;
- when it was asked to sign out and did not say that it has, so that
  azmusic forgets the sign-in itself (below).

A program that is being ended is first told that the link has closed
and given two seconds to end by itself. If whatever was ending it stops
half way through those, or azmusic quits in them, the program is ended
on the spot: from the moment it is started until it has ended, it is
never nobody's.

azmusic ended from outside with no warning ends nothing. The program
then finds its input closed, which is when one built on `serve` ends;
another kind of program may stay.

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
  the user chose. An add-on keeps no sign-in anywhere else. A secret is
  at most 64 KiB. azmusic answers one such thing at a time and reads
  nothing else of the link while four wait; an add-on that leaves more
  than 256 lines of azmusic's unread is ended.

`hello` and `changed` carry what the provider interface answers without
waiting: `capabilities`, `sign_in_methods`, `save_notice`,
`track_url` (a pattern with `{id}` in it, or none) and `links` (the
addresses of the service's own pages: for each a host, a path that
starts so, and whether it is a track, an album, an artist or a
playlist; what follows the path is the id). Three more may be said and
are taken as the provider interface's own answers when they are not:
`server_sign_in` (whether a server of the source takes a user name and
a password, each `required`, `optional` or `unused`, and whether the
password itself is kept: `password_kept`), `library_sections` (the
parts its library has, in order) and `categories_name` (what its
categories are where they are not moods and genres, at most 40 letters).
`plays_folders` and `application` are not offered to an add-on.

A call is named after the method (`playback`, `save`, `auth_state`,
`sign_in`, `sign_out`, `sign_in_link`, `sign_in_page`, `sign_in_choices`,
`requirements`, `home`,
`explore`, `moods`, `category`, `search`, `search_suggestions`, `track`,
`album`, `artist`, `playlist`, `library`, `rate`, `playlist_add`,
`playlist_remove`, `playlist_create`, `playlist_edit`,
`playlist_delete`, `report_played`, `lyrics`, `comments`, `podcast`,
`radio`), and its arguments and its answer are the method's own, written
as serde writes them.

Since 2026-12-27 there are four more calls, for a source that keeps a
list of the podcasts the user follows and how far they got in an
episode: `set_subscribed`, `resume_at`, `note_position` (whose `heard`
is `{"so_far": …}`, `{"left_at": …}` or `"to_the_end"`) and
`import_subscriptions` (the bytes of an OPML file the user picked,
which azmusic read as far as two mebibytes). `hello` and `changed`
also carry `search_hint`: a line the search field shows while it is
empty, or none. A place azmusic is told to go on from is believed up
to seven days into a track, and the hint as any name of the add-on's
is: one line of plain words.

- **`playback` answers a stream, never a player of the add-on's own.**
  A stream may come in pieces (`StreamDescriptor::pieces`): a beginning
  and numbered parts, which is how a service that hands a song out as a
  DASH manifest is played without the add-on fetching it.
- **`save` writes on the same computer**, into the folders the target
  names, and the core believes nothing it answers, as with any provider.
- **A call is waited for two minutes, and one that is late fails by
  itself**: the add-on is sent `cancel` and nothing is ended. A save
  has the core's own limit, and the sign-in the user finishes in a
  browser waits as long as the add-on said its link lasts. `auth_state`
  and `requirements` have the two minutes of any call: an add-on may
  ask its service who is signed in and run programs to see what is
  there, the core asks its sources side by side so that a slow one
  holds up no other, and a shorter limit would only make the wrong
  answer likelier.
- **The time azmusic's own store takes is nobody's.** An add-on's
  secret is in the store the user chose, which may be a keyring that
  shows a prompt and waits for the user. While azmusic has yet to
  answer something asked about the secret, no call's two minutes run;
  the store adds five minutes to a call at most. That is also the only
  time in which azmusic does not read the link.
- **A program is ended for being stuck, and for nothing less**: a call
  waited the whole of its two minutes and in them nothing at all came
  from the program, no answer to anything, no question, no `changed`,
  not a line. Whatever else waited for it fails with it, a save
  included, so an add-on must not let its whole program wait on one
  thing. Nothing keeps time for this: it is looked at when a call's
  own wait runs out. The sign-in the user finishes in a browser is
  left out of it: that one waits for the user, and a user who never
  finished says nothing of the program. And while it waits no other
  call's silence ends the program either, or the sign-in would go with
  it: the late call fails by itself. Once it is over (answered, given
  up, or its link run out) the next call that is late with nothing
  heard ends the program as ever. A program that hangs under a sign-in
  is so ended with the first call whose two minutes run out after the
  sign-in is over, which itself lasts half an hour at most, and five
  minutes more where azmusic's own store was waited for.
- A program that ends, or was ended so, is started again the next time
  something is asked, at most once every ten seconds; what was waiting
  for it fails with words that say so.
- **Who is signed in, when the add-on does not say**: what it last
  said, or what a sign-in or sign-out that worked made of it. When
  nothing was ever heard, the add-on is asked a second time; after
  that azmusic goes by its own store. Nothing kept for the source:
  nobody is signed in. A sign-in kept: one that could not be confirmed
  (`AuthState::Expired`, under which the window offers to sign in again
  and to forget the sign-in), never "nobody". The core believes the
  answer until it asks again, which it does when the source is switched
  on; an answer of its own for "not known yet" would be the better fix
  and is the core's to have.
- **A sign-in can always be forgotten.** Signing out is the add-on's to
  do, which may have its service to tell. When it cannot be started,
  rests, ended before it answered or did not answer in time, azmusic
  takes the sign-in out of its own store, and nobody is signed in: an
  add-on keeps it nowhere else, so a program that comes back finds
  none. One that still runs is ended first, stuck or not, since it may
  hold the sign-in it read earlier and could have it kept again; what
  else waited for it fails with it. The service hears nothing of such a
  sign-out. An add-on that answers with an error, or with anything that
  is no answer to this, has been asked: the error is passed on and the
  store is left alone. When the store itself fails, or takes more than
  five minutes, the user is told so and nobody is taken for signed out.

## What azmusic believes of an answer

An answer is read as what its method answers, and then:

- **Every id in it is the add-on's own.** Everything about a track goes
  by the track's provider, so a row of another source in an add-on's
  page would be rated or deleted at that source. A row that carries
  another source's id, its own or an artist's or album's it points at,
  is dropped; the one thing that was asked for, come back as another
  source's, is refused.
- **An id's own text is plain and at most 256 bytes**: no control
  character, no line or paragraph separator, no mark that says which
  way text runs. The core writes ids to its log as they are, and a
  line's end in one would be a line in a bug report that nobody wrote.
  An id is never tidied, since it goes back to the add-on as it came:
  the row it is in is dropped like another source's, and the one thing
  that was asked for is refused.
- **A stream is at an `https` address**, or at plain `http` on
  `127.0.0.1`, `localhost` or `[::1]`: its address, its beginning and
  every part, with headers that are one line each. Anything else is
  refused; the engine would as readily open a file.
- **A picture is at an `https` address**, or it is left out.
- **Words that are shown as a message or logged are plain and short**:
  an error's, a note's, a requirement's (500 characters, on one line),
  a notice's (4,000, in paragraphs), an account's name, a code to type.
  Plain is without control characters and without the marks that turn
  a line round in a terminal; a space stands where one was.
- Where a saved file is said to be is the core's to judge, as with any
  provider.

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
