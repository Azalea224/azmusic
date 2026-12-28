// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Words to press that lead to another way of doing what a window is for:
// "Use a cookies file instead". It is less than a button on purpose, so
// that the way most people take stands out.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

AbstractButton {
    id: link

    // No wider than its words, and cut where there is no room for them.
    Layout.maximumWidth: Math.ceil(link.implicitWidth)
    Layout.minimumWidth: 0
    Layout.fillWidth: true
    implicitWidth: Math.ceil(words.implicitWidth) + link.leftPadding + link.rightPadding
    implicitHeight: Sizes.compact
    // The words line up with what stands above them; the ring around
    // them while the keyboard is here goes a little further out.
    Layout.leftMargin: -link.leftPadding
    leftPadding: Theme.spacing / 2
    rightPadding: Theme.spacing / 2
    opacity: link.enabled ? 1 : 0.5
    Keys.onReturnPressed: link.click()
    Keys.onEnterPressed: link.click()

    HoverHandler {
        cursorShape: Qt.PointingHandCursor
    }

    contentItem: Label {
        id: words

        textFormat: Text.PlainText
        text: link.text
        color: Theme.text
        font.underline: true
        verticalAlignment: Text.AlignVCenter
        elide: Text.ElideRight
    }

    background: Rectangle {
        radius: Theme.radius / 2
        color: link.down || link.hovered ? Theme.surfaceRaised : "transparent"
        border.width: link.visualFocus ? 2 : 0
        border.color: Theme.text
    }
}
