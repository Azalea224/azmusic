// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The keyboard shortcuts, written out for the settings page. What the keys
// do is in Shortcuts.qml, TrackRow.qml and QueuePage.qml; keep this in
// step with them, and with the user guide.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

GridLayout {
    id: list

    // Each entry is the keys, then what they do.
    readonly property var entries: [
        [qsTr("Space"), qsTr("Play or pause")],
        [qsTr("Ctrl+Right, Ctrl+Left"), qsTr("Next song, previous song")],
        [qsTr("Shift+Right, Shift+Left"), qsTr("Forward or back five seconds")],
        [qsTr("Ctrl+Up, Ctrl+Down"), qsTr("Volume up or down")],
        [qsTr("Ctrl+F or /"), qsTr("Search")],
        [qsTr("Ctrl+1 to Ctrl+5"), qsTr("Home, Explore, Search, Library, Queue")],
        [qsTr("Ctrl+L"), qsTr("Lyrics, and back")],
        [qsTr("Ctrl+, or Ctrl+Shift+S"), qsTr("Settings")],
        [qsTr("Alt+Left"), qsTr("Back")],
        [qsTr("F5"), qsTr("Fetch the page again")],
        [qsTr("Escape"), qsTr("Close a menu, a dialog, the queue, the comments or the lyrics")],
        [qsTr("Ctrl+M"), qsTr("Mini player, and back")],
        [qsTr("Ctrl+Q"), qsTr("Quit")],
        [qsTr("Ctrl+Shift+D"), qsTr("Log and diagnostics")],
        [qsTr("Tab, Shift+Tab"), qsTr("To the next control, or the one before")],
        [qsTr("Up, Down, Home, End, Page Up, Page Down"), qsTr("Through a list")],
        [qsTr("Enter"), qsTr("Play or open the row; press the button")],
        [qsTr("Menu or Shift+F10"), qsTr("The row's menu")],
        [qsTr("Alt+Up, Alt+Down"), qsTr("Move a song in the queue")],
        [qsTr("Delete"), qsTr("Take a song out of the queue")]
    ]

    columns: 2
    columnSpacing: Theme.spacing * 3
    rowSpacing: Theme.spacing / 2

    Repeater {
        model: list.entries.length * 2

        Label {
            textFormat: Text.PlainText
            required property int index

            // The keys in the first column, what they do in the second.
            readonly property bool isKeys: index % 2 === 0

            Layout.fillWidth: !isKeys
            Layout.alignment: Qt.AlignTop
            Layout.maximumWidth: isKeys ? Theme.baseSize * 20 : -1
            text: list.entries[Math.floor(index / 2)][index % 2]
            color: isKeys ? Theme.text : Theme.textMuted
            font.weight: isKeys ? Font.DemiBold : Font.Normal
            wrapMode: Text.WordWrap
        }
    }
}
