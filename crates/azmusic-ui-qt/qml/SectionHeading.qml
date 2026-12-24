// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The heading over a group of rows in a list, such as "Top songs" on an
// artist's page. A group with no name gets a little space and no heading.
import QtQuick
import QtQuick.Controls.Basic
import io.github.azalea224.azmusic

Item {
    id: heading

    // The group's name: the list view sets it.
    required property string section

    width: ListView.view ? ListView.view.width : 0
    height: heading.section.length > 0 ? Theme.baseSize * 3.2 : Theme.spacing

    Label {
        textFormat: Text.PlainText
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.leftMargin: Theme.spacing * 3
        anchors.rightMargin: Theme.spacing * 3
        anchors.bottomMargin: Theme.spacing
        visible: heading.section.length > 0
        text: heading.section
        color: Theme.text
        elide: Text.ElideRight
        font.pixelSize: Theme.baseSize * 1.15
        font.weight: Font.DemiBold
        Accessible.role: Accessible.Heading
    }
}
