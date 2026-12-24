# Troubleshooting

> azmusic is in early development. This page grows as real problems show
> up.

## Nothing plays

azmusic finds audio by running [yt-dlp](https://github.com/yt-dlp/yt-dlp).
When YouTube changes something, yt-dlp needs an update before playback works
again.

1. Update yt-dlp: with your package manager, or `yt-dlp -U` if you installed
   it by hand.
2. Make sure yt-dlp has a JavaScript runtime. Current versions need one for
   YouTube: install [Deno](https://deno.com), or see yt-dlp's
   [EJS page](https://github.com/yt-dlp/yt-dlp/wiki/EJS) for other choices.
3. Try again.
4. If it still fails, check the
   [open issues](https://github.com/Azalea224/azmusic/issues?q=is%3Aissue+label%3Aplayback-broken)
   for a pinned notice. The cause is usually upstream and fixed within days.

## Songs from Tidal do not play

They play in [TIDAL Hi-Fi](https://github.com/Mastermindzh/tidal-hifi), a
separate program that azmusic starts.

1. Make sure it is version 9 or newer, and that you are signed in to Tidal
   in its window, with a subscription.
2. In its settings, under *API*, *Web API* and *Playback control* have to be
   on.
3. Play the song in its window. If it does not play there either, the
   trouble is with TIDAL Hi-Fi or Tidal, not with azmusic.

## The build cannot find Qt

Set the `QMAKE` environment variable to your Qt 6 `qmake`:

```bash
QMAKE=/usr/bin/qmake6 cargo run
```

## The build fails with "QML module not found"

Install the Qt Quick Controls and Layouts QML modules. Package names are on
the [[Install]] page.

## Getting a log

Run azmusic from a terminal with more detail switched on:

```bash
AZMUSIC_LOG=debug azmusic
```

Attach the output when you
[report a bug](https://github.com/Azalea224/azmusic/issues/new/choose).
Check it for anything private first.
