# 15. Streams that carry a sign-in are fetched by azmusic, not by mpv

**Status:** Accepted, 27 December 2026. It narrows
[record 4](0004-audio-engine.md): mpv still decodes and plays everything,
and still fetches every stream that nothing says carries a sign-in.

## Context

A song from the user's own server comes with what signs them in: a header
for Jellyfin, Emby and Lyrion, the address itself for Subsonic. azmusic's
own requests to such a server follow no redirect with it, and go past the
system's proxy when the server is on the user's network. The audio was
handed to mpv, which does neither:

- mpv follows redirects by itself. mpv 0.37, which the AppImage has, sends
  every header along to wherever one leads, to another host and from
  `https` to `http` too. mpv 0.42 drops `Authorization` and `Cookie`
  whenever host, scheme or port changes and sends every other header on.
  So a server that only moves from `http` to `https` could not be played
  from, and Emby's key still went anywhere.
- Both ask the proxy the environment names for everything. For a server at
  home over plain `http` that proxy reads the sign-in.

There is no option of mpv's for either that works on both versions. A
server may also answer the second request, as at a seek, otherwise than
the first, so looking at the address once before playing it proves
nothing.

| Option | Assessment |
|---|---|
| Look where the address leads, then hand mpv the last one | One look says nothing about the next request, nor about the parts of an HLS playlist |
| A stream callback of libmpv | Its Rust binding needs `unsafe`, which azmusic denies; it says nothing of HLS and has no way to carry a type |
| Download the song first | No quick start, no seeking ahead, and a file of every song played |
| **A relay on 127.0.0.1** | Works the same on every mpv, and every request goes by azmusic's own rules. Something listens on the computer |

## Decision

1. **mpv is given neither the sign-in nor the address of the user's own
   server.** For such a stream it opens an address of a relay inside
   azmusic, which asks the server and passes on the answer as it comes.
2. **What needs that is told by the stream** (`needs_care`): its provider
   says it is from a server of the user's own, or it has a header that is
   not on a short list of harmless ones. A header nobody knows is taken for
   a secret. Jellyfin, Emby, Lyrion, Subsonic and UPnP say it of every
   stream, and Podcasts of an episode on the user's own network. An
   add-on may say it, and where it says nothing it is taken as said of a
   stream that is wholly on this computer.
3. **Each request is judged by itself, at each step.** The sign-in goes to
   the host, scheme and port the provider named, and from `http` to
   `https` on the same host. A redirect to anywhere else is followed
   without it, and it does not come back in that request. A redirect from
   `https` to `http` is not followed. What an HLS playlist names is held to
   the same rules.
4. **The relay is there for azmusic alone.** It listens on 127.0.0.1, on a
   port the system picks, only while such a stream is loaded or queued.
   A connection is answered only if this very process made it, which
   `/proc` says, and only for addresses the relay made up, each with 128
   random bits in it. Another program that knows the whole address gets
   nothing.
5. **Where that cannot be had, the stream is refused**, never played the
   old way.
6. **The proxy is the provider's to say** for its own server. The whole
   host is asked that way: a redirect to another port of it gets no
   header, but the address it names may hold a sign-in. Wherever else a
   redirect leads is asked the way the system says.

## Consequences

- The audio of a user's own server passes through azmusic's memory, a
  piece at a time: the next is read when mpv has taken the last.
- Going from a stream in pieces or an HLS playlist to one that is asked for
  otherwise has a short gap: mpv 0.42 opens the parts of a playlist with
  whatever headers are set by then, so those of another service may not be
  set while it plays. That was so before the relay as well, and nothing
  held it back for HLS.
- A redirect to another host is still followed. That host learns the
  address it is asked for, and that somebody plays it.
- Every other stream, those of YouTube Music, of radio stations, of the
  Internet Archive and of podcasts out on the web among them, goes to mpv
  as before, redirects, proxy and all. That is not to say that there is
  nothing secret in any: a private podcast is told from others by nothing,
  and the addresses of its episodes may be as good as a password.
- Some of what mpv plays by itself does not play by way of the relay. That
  is so for every stream the relay fetches: those of the user's own
  servers, of an add-on on this computer and of a podcast at home.
  - A playlist that is not of the M3U kind, such as a `.pls`: mpv asks the
    relay for the songs in it, which knows only its own addresses.
  - A playlist that the server compresses although it is asked not to.
  - An answer that begins with `ICY` in place of `HTTP/1.1`, as old
    Shoutcast servers write it. mpv 0.37 took it; 0.42 does not either.
  - A server over `https` with a certificate of its owner's making that the
    system does not trust. mpv 0.37 did not look at certificates; 0.42
    refuses it as well, and so do azmusic's own requests to such a server.
- A program running as the same user could read azmusic's memory anyway.
  The relay keeps out other users, other programs and web pages, and
  claims no more than that.
