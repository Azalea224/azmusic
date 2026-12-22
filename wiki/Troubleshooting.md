# Troubleshooting

> azmusic is in early development. This page grows as real problems show
> up.

## Nothing plays

azmusic finds audio by running [yt-dlp](https://github.com/yt-dlp/yt-dlp).
When YouTube changes something, yt-dlp needs an update before playback works
again.

1. Update yt-dlp: with your package manager, or `yt-dlp -U` if you installed
   it by hand.
2. Try again.
3. If it still fails, check the
   [open issues](https://github.com/Azalea224/azmusic/issues?q=is%3Aissue+label%3Aplayback-broken)
   for a pinned notice. The cause is usually upstream and fixed within days.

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
