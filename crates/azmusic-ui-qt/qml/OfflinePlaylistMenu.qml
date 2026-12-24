// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The offline playlists a song can be added to, as the second menu that
// "Add to offline playlist..." opens. It only says what was picked: the
// list that holds the song does the adding, since it has the whole song.
import QtQuick
import QtQuick.Controls.Basic
import io.github.azalea224.azmusic

ThemedMenu {
    id: playlistMenu

    // Sent when the user asks for a new offline playlist to put the song
    // in.
    signal newRequested
    // Sent when the user picks a playlist: its id.
    signal picked(string playlistId)

    // Opens where the menu before it was: under the same row when that
    // one was opened from the keyboard, and at the pointer otherwise.
    function follow(before) {
        if (before.byKey) {
            playlistMenu.popup(before.parent, before.x, before.y);
            playlistMenu.currentIndex = 0;
        } else {
            playlistMenu.popup();
        }
    }

    // Always there, so a song can be put in a playlist by somebody who
    // has none yet. The playlists follow it.
    ThemedMenuItem {
        text: qsTr("New offline playlist...")
        onTriggered: playlistMenu.newRequested()
    }

    Instantiator {
        model: Offline.playlistNames

        delegate: Action {
            required property int index
            required property string modelData

            text: modelData
            onTriggered: playlistMenu.picked(Offline.playlistIds[index])
        }

        onObjectAdded: (index, object) => playlistMenu.insertAction(index + 1, object)
        onObjectRemoved: (index, object) => playlistMenu.removeAction(object)
    }
}
