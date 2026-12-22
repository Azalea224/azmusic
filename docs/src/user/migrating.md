# Coming from the Electron app

azmusic replaces the Electron application published as "YouTube Music
Desktop Client" (the
[youtubemusic](https://github.com/Azalea224/youtubemusic) repository). That
app showed the YouTube Music website inside a window. azmusic is a different
kind of program: it draws its own interface and plays audio itself.

## What carries over

When `~/.config/youtube-music-client/settings.json` is there, *Settings*
offers to import it, under *Coming from the Electron app*. It keeps:

- start minimised, minimise to tray, launch at login
- theme (light, dark, or "system", which becomes the Portal theme),
  accent colour and its source, font size
- all Discord settings
- which bundled plugins were enabled

Importing replaces azmusic's settings apart from the volume, the speed
and autoplay, which the old app did not have. Launch at login, the
Discord settings and the plugins are carried over now and take effect
when those parts are built (see the roadmap).

## What changes

| In the Electron app | In azmusic |
|---|---|
| Sign in on Google's page | [Import cookies](signing-in.md) |
| Ad blocking | Not needed; the audio azmusic plays has no ads |
| Custom CSS | A [theme file](../themes/index.md) |
| Custom JavaScript | A [plugin](../plugins/index.md) |
| Plugins that edit the page | Rewritten as azmusic plugins. Lyrics and the sleep timer ship with azmusic; volume percentage, playback speed and the mini player are built in |
| `youtubemusic://open?url=...` links | Still work; `azmusic://open?url=...` works too |
| Music videos | Audio only at 1.0; video is planned afterwards |
| Windows build | Planned after 1.0 |

The importer tells you about anything it could not carry over, such as
custom CSS, instead of dropping it silently.
