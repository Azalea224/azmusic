// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The keys that work wherever a window has the keyboard. Every shortcut of
// the interface is here, and nowhere else; the list shown in the settings
// (ShortcutList.qml) and the one in the user guide are to be kept in step
// with it. Ctrl+Shift+D is left for the diagnostics page.
//
// The player's keys act here. Where a key means something to the window
// (go to a page, go back), this only says so with a signal, and the window
// does it. The mini player has the player's keys and no pages.
//
// A key that means something to whatever has the keyboard is left to it:
// Space typed into the search field is a space, and Ctrl+Left there moves
// by a word. Nothing here works while a menu or a dialog is open: Qt Quick
// Controls gives the keys to those, which is how Escape closes them.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Templates as T
import io.github.azalea224.azmusic

Item {
    id: keys

    // Whether the window has pages to go to.
    property bool pages: true

    // Whether there is a page to fetch again, a page to go back to, and
    // something open over the page to put away.
    property bool canReload: false
    property bool canGoBack: false
    property bool canClose: false
    // Whether there is a Lyrics page.
    property bool hasLyrics: false

    // Sent for a page of the sidebar, by the name it has there.
    signal pageRequested(string name)
    // Sent to search: the search page, with the keyboard in its field.
    signal searchRequested
    // Sent to open the Lyrics page, or to put it away.
    signal lyricsRequested
    signal reloadRequested
    signal backRequested
    // Sent to put away what is open over the page.
    signal closeRequested
    // Sent to swap the window for the mini player, or back.
    signal miniRequested
    signal quitRequested

    // What has the keyboard.
    readonly property Item focused: Window.activeFocusItem

    // Whether that is somewhere to type. Qt asks a text field first about
    // keys it would use, so this is not all that keeps a typed space a
    // space; it also keeps Ctrl+Up from being the volume there.
    readonly property bool typing: keys.focused instanceof TextInput || keys.focused instanceof TextEdit

    // Whether it is a button the user went to with Tab, which Space
    // presses, as everywhere. A button that was clicked keeps the keyboard
    // too, and Space after a click on "next" is not "next" again. A row
    // of a list is played with Enter, so Space stays play and pause there.
    // The type asked about is the one every style's buttons are made
    // from: the `AbstractButton` of a style is only one of them.
    readonly property bool onButton: keys.focused instanceof T.AbstractButton && keys.focused.visualFocus && !(keys.focused instanceof TrackRow)

    // How far Shift+Left and Shift+Right seek, in seconds, and how far
    // Ctrl+Up and Ctrl+Down move the volume, in percent.
    readonly property real seekStep: 5
    readonly property real volumeStep: 5

    function seekBy(seconds) {
        Player.seek(Math.max(0, Math.min(Player.duration, Player.position + seconds)));
    }

    function turnVolume(percent) {
        Player.changeVolumePercent(Math.max(0, Math.min(100, Player.volumePercent + percent)));
    }

    // Playing.

    Shortcut {
        sequence: "Space"
        autoRepeat: false
        enabled: !keys.typing && !keys.onButton
        onActivated: Player.toggle()
    }

    Shortcut {
        sequence: "Ctrl+Right"
        autoRepeat: false
        enabled: Player.hasTrack && !keys.typing
        onActivated: Player.next()
    }

    Shortcut {
        sequence: "Ctrl+Left"
        autoRepeat: false
        enabled: Player.hasTrack && !keys.typing
        onActivated: Player.previous()
    }

    Shortcut {
        sequence: "Shift+Right"
        enabled: Player.hasTrack && Player.duration > 0 && !keys.typing
        onActivated: keys.seekBy(keys.seekStep)
    }

    Shortcut {
        sequence: "Shift+Left"
        enabled: Player.hasTrack && Player.duration > 0 && !keys.typing
        onActivated: keys.seekBy(-keys.seekStep)
    }

    Shortcut {
        sequence: "Ctrl+Up"
        enabled: !keys.typing
        onActivated: keys.turnVolume(keys.volumeStep)
    }

    Shortcut {
        sequence: "Ctrl+Down"
        enabled: !keys.typing
        onActivated: keys.turnVolume(-keys.volumeStep)
    }

    // Getting about.

    Shortcut {
        sequence: "Ctrl+F"
        enabled: keys.pages
        onActivated: keys.searchRequested()
    }

    Shortcut {
        sequence: "/"
        enabled: keys.pages && !keys.typing
        onActivated: keys.searchRequested()
    }

    // The pages by number: the sidebar's, in its order, and then the
    // queue, whose button is in the player bar.
    Repeater {
        model: ["home", "explore", "search", "library", "queue"]

        Item {
            id: entry

            required property int index
            required property string modelData

            Shortcut {
                sequence: "Ctrl+" + (entry.index + 1)
                autoRepeat: false
                enabled: keys.pages
                onActivated: {
                    if (entry.modelData === "search")
                        keys.searchRequested();
                    else
                        keys.pageRequested(entry.modelData);
                }
            }
        }
    }

    // The lyrics have no number: they cover any of those pages.
    Shortcut {
        sequence: "Ctrl+L"
        autoRepeat: false
        enabled: keys.pages && keys.hasLyrics
        onActivated: keys.lyricsRequested()
    }

    // Ctrl+Shift+S is what the Electron app opened its settings with.
    Shortcut {
        sequences: ["Ctrl+,", "Ctrl+Shift+S"]
        autoRepeat: false
        enabled: keys.pages
        onActivated: keys.pageRequested("settings")
    }

    // Alt+Left, as in a browser.
    Shortcut {
        sequences: [StandardKey.Back]
        enabled: keys.pages && keys.canGoBack
        onActivated: keys.backRequested()
    }

    // A page fetched a few minutes ago is shown again without asking the
    // service; this asks.
    Shortcut {
        sequences: [StandardKey.Refresh]
        autoRepeat: false
        enabled: keys.pages && keys.canReload
        onActivated: keys.reloadRequested()
    }

    // Left alone while there is nothing to put away, and while typing:
    // Escape in the volume's field drops what was typed.
    Shortcut {
        sequence: "Escape"
        enabled: keys.canClose && !keys.typing
        onActivated: keys.closeRequested()
    }

    // The window.

    Shortcut {
        sequence: "Ctrl+M"
        autoRepeat: false
        onActivated: keys.miniRequested()
    }

    Shortcut {
        sequence: "Ctrl+Q"
        autoRepeat: false
        onActivated: keys.quitRequested()
    }
}
