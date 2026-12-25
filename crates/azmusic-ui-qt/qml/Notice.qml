// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Something said in passing, over the foot of the page: that a link was
// copied, say. It goes away by itself, takes no keyboard and lets a press
// through to what is under it.
import QtQuick
import QtQuick.Controls.Basic
import io.github.azalea224.azmusic

Rectangle {
    id: notice

    // The most room the words may take.
    property real room: Theme.baseSize * 40

    // Shows `text` for a few seconds, in place of what was showing.
    function show(text) {
        words.text = text;
        notice.opacity = 1;
        away.restart();
    }

    width: Math.min(words.implicitWidth + Theme.spacing * 4, notice.room)
    height: words.implicitHeight + Theme.spacing * 2
    radius: Theme.radius
    color: Theme.surfaceRaised
    border.width: 1
    border.color: Theme.border
    opacity: 0
    visible: notice.opacity > 0
    // Read out when it appears, and not a stop for anything.
    Accessible.role: Accessible.AlertMessage
    Accessible.name: words.text

    Behavior on opacity {
        NumberAnimation {
            duration: 150
        }
    }

    Label {
        id: words

        anchors.centerIn: parent
        width: Math.min(words.implicitWidth, notice.room - Theme.spacing * 4)
        textFormat: Text.PlainText
        color: Theme.text
        elide: Text.ElideMiddle
        horizontalAlignment: Text.AlignHCenter
    }

    Timer {
        id: away

        interval: 4000
        onTriggered: notice.opacity = 0
    }
}
