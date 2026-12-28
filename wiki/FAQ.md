# FAQ

### Is this an official YouTube Music app?

No. azmusic is an independent project, not affiliated with or endorsed by
YouTube or Google.

### How is it different from the old "YouTube Music Desktop Client"?

That app showed the YouTube Music website inside a window. azmusic is a
native application: it draws its own interface and plays audio itself. See
[Coming from the Electron app](https://github.com/Azalea224/azmusic/blob/main/docs/src/user/migrating.md).

### Do I need YouTube Music Premium?

No. Signed in with Premium, and with **Fetch audio with my sign-in**
switched on in the settings (*Sources*, under YouTube Music), you can play
what only members may hear, and the *High* audio quality gives you more than
*Normal* does.

### Why are there no ads?

azmusic plays the audio stream directly, and that stream has no ads in it.

### Can I use my custom CSS from the old app?

Not directly; there is no web page to style. A
[theme file](https://github.com/Azalea224/azmusic/blob/main/docs/src/themes/index.md)
can change colours, fonts and spacing.

### Can I use my old plugins?

The bundled ones come back as azmusic plugins or built-in features. Plugins
you wrote for the old app need rewriting against the
[plugin API](https://github.com/Azalea224/azmusic/blob/main/docs/src/plugins/index.md).

### Will there be a Windows or macOS version?

Windows is planned after 1.0. macOS is not planned.

### Could my account be affected by using this?

azmusic uses interfaces YouTube does not publish for this purpose, as other
unofficial clients do. The yt-dlp project warns that accounts used this way
can be restricted. Use it at your own risk; you can also use azmusic without
signing in.

### What other music services will it support?

YouTube Music first. The design allows more; Subsonic, Jellyfin and local
files are the first candidates after 1.0.
