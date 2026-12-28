# Starting at login

*Settings → Desktop → Launch at login* makes your desktop start azmusic
when you log in.

## How it works

Desktops start, at login, every application that has an entry in the
autostart folder. With the setting on, azmusic writes its entry there:

```
~/.config/autostart/io.github.azalea224.azmusic.desktop
```

(under `$XDG_CONFIG_HOME/autostart` if you have set that), and removes
it when you switch the setting off. Nothing else is involved: no
background service, and not the desktop portal. Starting the entry is
your desktop's part, so whether azmusic really comes up at login depends
on the desktop: see [desktops that need a helper](#desktops-that-need-a-helper).

Started at login, azmusic behaves as on any other start. To have it come
up out of the way, also switch on **Start hidden in the tray**. That
needs a tray: if none has appeared a few seconds after azmusic starts,
the window opens after all, so that azmusic never runs where you cannot
reach it.

## Which azmusic is started

The entry names the program that wrote it, by its full path:

- **The AppImage**: the AppImage file itself. Updating keeps the file's
  name, so the entry stays right. If you move or rename the AppImage,
  start it once from its new place: azmusic looks at the entry at every
  start and writes it afresh when it names another place. Until then
  nothing starts at login.
- **A package**: `/usr/bin/azmusic`, or wherever it is installed.
- **A build from the source tree**: that build, where it lies. Starting
  an installed azmusic afterwards points the entry back at the installed
  one.

azmusic started with `--demo` or `--new-instance` leaves the entry
alone. The switch still changes the setting, and the next ordinary start
acts on it.

A few paths cannot be written into an entry in a way every desktop reads
the same: ones with `%`, `\`, `=` or a line break in them. azmusic then
says so and leaves the setting off. Move the AppImage somewhere else.

## An entry of your own

azmusic only ever changes or removes an entry it wrote itself, which it
knows by the line `X-Azmusic-Managed=true`.

- An entry of that name without the line is left exactly as it is,
  whatever the setting says. That is what you get when you add azmusic
  through your desktop's own settings (KDE's *Autostart*, GNOME Tweaks'
  *Startup Applications*), which put a copy of the launcher's entry
  there. Manage such an entry where you made it. When you switch
  azmusic's setting, on or off, and one is in the way, azmusic tells you
  that it is left as it is and that it, not the switch, decides.
- In an entry azmusic wrote, the setting wins: whatever you change in
  the file, `Hidden=true` included, is written over while the setting is
  on. To start azmusic at login your own way (after a delay, through a
  wrapper), switch the setting off and write your own entry without that
  line.

If the entry cannot be written or removed (a read-only home folder, say),
azmusic tells you why and puts the switch back to what is true.

## Desktops that need a helper

KDE Plasma, GNOME, Xfce, Cinnamon, MATE, LXQt and the other full desktops
start what is in the autostart folder themselves. A bare compositor or
window manager (Hyprland, Sway, niri, i3) does not, and on one of those
the settings page has a note under the switch. There the entry is only
acted on when your session also runs something that does it:

- **[uwsm](https://github.com/Vladimir-csp/uwsm)**: a session started
  through uwsm starts autostart entries with nothing more to set up. It
  does so through systemd, which turns each entry into a unit.
- **[dex](https://github.com/jceb/dex)**: run `dex --autostart` from the
  compositor's own start-up, for example in Hyprland's configuration:

  ```
  exec-once = dex --autostart
  ```

- **systemd by itself** makes a unit of each entry
  (`systemd-xdg-autostart-generator`), but starts them only for a session
  that asks for `xdg-desktop-autostart.target`, and that target cannot be
  started by hand. Without uwsm it takes a session target of your own
  that wants it.

Use one of them, not two: a second start only brings the first one's
window forward, but there is no need for it.

Or skip the setting and start azmusic from the compositor's
configuration yourself (`exec-once = azmusic` in Hyprland).
