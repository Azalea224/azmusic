// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The foot of a list that comes in parts, while there is more of it: that
// the next is on its way, or why it could not be had with a button to try
// again.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

ColumnLayout {
    id: foot

    // Whether anything follows what is in the list, and why that could not
    // be had, if it could not.
    required property bool hasMore
    required property string error
    // Whether there is a button here for the keyboard to go to.
    readonly property bool offers: again.visible

    // The rest was asked for once more: with a key, or else the mouse.
    signal askedAgain(bool byKey)
    // Up was pressed on the button.
    signal leftUp

    function takeKeyboard() {
        again.forceActiveFocus(Qt.TabFocusReason);
    }

    spacing: Theme.spacing

    Label {
        Layout.fillWidth: true
        Layout.topMargin: Theme.spacing * 2
        Layout.leftMargin: Theme.spacing * 3
        Layout.rightMargin: Theme.spacing * 3
        Layout.bottomMargin: again.visible ? 0 : Theme.spacing * 2
        visible: foot.hasMore
        text: foot.error.length > 0 ? qsTr("The rest could not be read: %1").arg(foot.error) : qsTr("Loading more...")
        textFormat: Text.PlainText
        wrapMode: Text.WordWrap
        color: foot.error.length > 0 ? Theme.danger : Theme.textMuted
    }

    PageButton {
        id: again

        Layout.leftMargin: Theme.spacing * 3
        Layout.bottomMargin: Theme.spacing * 2
        // Not hidden with the keyboard on it, which whoever holds the list
        // takes to where the rest begins.
        visible: foot.error.length > 0 || again.activeFocus
        text: qsTr("Try again")
        Accessible.name: qsTr("Try again to read the rest")
        Keys.onUpPressed: foot.leftUp()
        onClicked: foot.askedAgain(again.visualFocus)
    }
}
