// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The heading over a group of rows in a list, such as "Top songs" on an
// artist's page. A group with no name gets a little space and no heading.
//
// A group of cards may have more of them than are shown; its heading then
// has a button that shows them all, or puts them away again. That is no
// stop for Tab, since the list is one: the page hands the keyboard here
// when Up or Down passes the heading.
import QtQuick
import QtQuick.Controls.Basic
import io.github.azalea224.azmusic

Item {
    id: heading

    // The group's name: the list view sets it.
    required property string section

    // Whether the group has more than is shown, and whether all of it is
    // shown because the user asked.
    property bool folded: false
    property bool unfolded: false
    readonly property bool foldable: heading.folded || heading.unfolded

    // Sent when the user asks for all of the group, or for less of it.
    signal allAsked(bool all)
    // Sent when the keyboard leaves the button: `by` is -1 for up and 1
    // for down.
    signal passed(int by)

    function takeKeyboard() {
        more.forceActiveFocus(Qt.TabFocusReason);
    }

    width: ListView.view ? ListView.view.width : 0
    height: heading.section.length > 0 ? Theme.baseSize * 3.2 : Theme.spacing

    Label {
        id: name

        textFormat: Text.PlainText
        anchors.left: parent.left
        anchors.right: more.visible ? more.left : parent.right
        anchors.bottom: parent.bottom
        anchors.leftMargin: Theme.spacing * 3
        anchors.rightMargin: more.visible ? Theme.spacing : Theme.spacing * 3
        anchors.bottomMargin: Theme.spacing
        visible: heading.section.length > 0
        text: heading.section
        color: Theme.text
        elide: Text.ElideRight
        font.pixelSize: Sizes.heading
        font.weight: Font.DemiBold
        Accessible.role: Accessible.Heading
    }

    AbstractButton {
        id: more

        anchors.right: parent.right
        // Its last letter is in line with the edge of the page.
        anchors.rightMargin: Theme.spacing * 3 - more.rightPadding
        anchors.verticalCenter: name.verticalCenter
        visible: heading.foldable
        leftPadding: Theme.spacing
        rightPadding: Theme.spacing
        implicitHeight: Sizes.compact
        focusPolicy: Qt.NoFocus
        text: heading.folded ? qsTr("Show all") : qsTr("Show less")
        Accessible.name: heading.folded ? qsTr("Show all of %1").arg(heading.section) : qsTr("Show less of %1").arg(heading.section)
        onClicked: heading.allAsked(heading.folded)
        Keys.onReturnPressed: more.click()
        Keys.onEnterPressed: more.click()
        Keys.onUpPressed: heading.passed(-1)
        Keys.onDownPressed: heading.passed(1)

        contentItem: Label {
            textFormat: Text.PlainText
            text: more.text
            color: more.hovered || more.down || more.visualFocus ? Theme.text : Theme.textMuted
            font.pixelSize: Sizes.small
            verticalAlignment: Text.AlignVCenter
        }

        background: Rectangle {
            radius: Theme.radius
            color: more.hovered || more.down ? Theme.surfaceRaised : "transparent"
            border.width: more.visualFocus ? 2 : 0
            border.color: Theme.text
        }
    }
}
