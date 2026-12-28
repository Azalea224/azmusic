// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// A window over the others: a name at the top, what it is about under
// it, and its buttons at the foot. All of azmusic's dialogs are made of
// this one, so they are as wide, as spaced and as ordered as each other.
//
// What is written inside it stands from top to bottom between the name
// and the buttons. Where the window is too low for all of it that part
// scrolls, and the name and the buttons stay in sight.
//
// The `buttons` go from the one that changes nothing to the one the
// window is for, which is `primary` unless it cannot be taken back.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

Popup {
    id: dialog

    // What the window is called.
    property string heading: ""
    // What it is about, in a line under that: the name of a song.
    property string about: ""

    // How it is going, in a line over the buttons, and whether that is
    // bad news. It is outside what scrolls, to be seen when it comes.
    property string status: ""
    property bool failed: false

    default property alias body: column.data
    property alias buttons: foot.data

    // How wide it is where there is room.
    property real widest: Theme.baseSize * 34

    // How tall what is between the name and the buttons may be.
    readonly property real room: Math.max(Theme.baseSize * 5, (Overlay.overlay ? Overlay.overlay.height : 480) - Theme.spacing * 4 - dialog.topPadding - dialog.bottomPadding - top.implicitHeight - (how.visible ? how.implicitHeight + Theme.spacing * 2 : 0) - foot.implicitHeight - Theme.spacing * 4)

    // Takes the keyboard off everything in the window, for one that opens
    // on a choice nobody is to make by holding Enter: Tab goes to the
    // first of them.
    function restKeyboard() {
        name.forceActiveFocus(Qt.PopupFocusReason);
    }

    anchors.centerIn: Overlay.overlay
    width: Math.min(dialog.widest, (Overlay.overlay ? Overlay.overlay.width : 640) - Theme.spacing * 6)
    modal: true
    focus: true
    padding: Theme.spacing * 3

    onAboutToShow: scroll.contentY = 0

    Overlay.modal: Rectangle {
        color: "#99000000"
    }

    background: Rectangle {
        radius: Theme.radius
        color: Theme.surface
        border.width: 1
        border.color: Theme.border
    }

    contentItem: ColumnLayout {
        spacing: Theme.spacing * 2

        ColumnLayout {
            id: top

            Layout.fillWidth: true
            spacing: Theme.spacing / 4

            Label {
                id: name

                textFormat: Text.PlainText
                Layout.fillWidth: true
                text: dialog.heading
                color: Theme.text
                font.pixelSize: Sizes.heading
                font.weight: Font.DemiBold
                wrapMode: Text.WordWrap
                Accessible.role: Accessible.Heading
            }

            Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                visible: dialog.about.length > 0
                text: dialog.about
                color: Theme.textMuted
                elide: Text.ElideRight
            }
        }

        // Always `visible`, however little it holds: a layout says how high
        // it is only a moment after a dialog was first opened, and what is
        // given the keyboard while it cannot be seen loses it to the page
        // under the dialog.
        Flickable {
            id: scroll

            readonly property bool scrolls: scroll.contentHeight > scroll.height + 1

            Layout.fillWidth: true
            // Wider than what it holds, so that the ring drawn around it
            // while the keyboard is here touches no words, and the bar
            // stands beside them.
            Layout.leftMargin: -Theme.spacing
            Layout.rightMargin: -Theme.spacing * 2
            Layout.preferredHeight: Math.min(column.implicitHeight, dialog.room)
            contentWidth: width
            contentHeight: column.implicitHeight
            clip: true
            boundsBehavior: Flickable.StopAtBounds
            // A drag in a field picks out its words.
            interactive: scroll.scrolls
            // Reached with Tab only where there is something to scroll.
            activeFocusOnTab: scroll.scrolls

            ScrollBar.vertical: ScrollBar {
                policy: scroll.scrolls ? ScrollBar.AlwaysOn : ScrollBar.AlwaysOff
            }

            WheelScroll {
                id: paging

                view: scroll
            }

            Keys.onUpPressed: event => {
                event.accepted = scroll.activeFocus && scroll.scrolls;
                if (event.accepted)
                    paging.turn(0.5);
            }
            Keys.onDownPressed: event => {
                event.accepted = scroll.activeFocus && scroll.scrolls;
                if (event.accepted)
                    paging.turn(-0.5);
            }
            Keys.onPressed: event => {
                if (scroll.scrolls)
                    paging.key(event);
            }

            ColumnLayout {
                id: column

                x: Theme.spacing
                width: scroll.width - Theme.spacing * 3
                spacing: Theme.spacing * 2
            }

            // Where the keyboard is.
            Rectangle {
                parent: scroll
                anchors.fill: parent
                visible: scroll.activeFocus
                color: "transparent"
                radius: Theme.radius
                border.width: 2
                border.color: Theme.accent
            }
        }

        Label {
            id: how

            textFormat: Text.PlainText
            Layout.fillWidth: true
            visible: dialog.status.length > 0
            text: dialog.status
            color: dialog.failed ? Theme.danger : Theme.textMuted
            wrapMode: Text.WordWrap
            // Read out as it comes, wherever the keyboard is.
            Accessible.role: Accessible.AlertMessage
            Accessible.name: dialog.status
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: Theme.spacing

            Item {
                Layout.fillWidth: true
            }

            RowLayout {
                id: foot

                spacing: Theme.spacing
            }
        }
    }
}
