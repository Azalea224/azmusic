# Coming from the Electron app

azmusic replaces the Electron application published as "YouTube Music
Desktop Client" (the
[youtubemusic](https://github.com/Azalea224/youtubemusic) repository). That
app showed the YouTube Music website inside a window. azmusic is a different
kind of program: it draws its own interface and plays audio itself.

## What carries over

When `~/.config/youtube-music-client/settings.json` is there, *Settings →
About* offers to import it, under *Settings from the Electron app*. It
keeps:

- start minimised, minimise to tray, launch at login
- theme (light, dark, or "system", which becomes the Portal theme),
  accent colour and its source, font size
- the Discord settings: whether your song is shown (on in the old app
  unless you switched it off), the link button and hiding
- which bundled plugins were enabled

Importing replaces what you have set in azmusic under *Appearance* and
*Desktop*, so it asks first. The rest stays as it is: your sources, what
is under *Playback*, and the plugins that are on. Launch at login takes
effect at once: with it on, azmusic writes its autostart entry ([starting at
login](launch-at-login.md)). A plugin the old app had on is switched on
here too, and then waits under *Plugins* for you to agree to what it
asks. azmusic by itself shows nothing on Discord until you
switch that on; importing is what keeps it on for you. Your song then
appears as *Listening to azmusic*, since azmusic is not published under
the old app's name.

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
