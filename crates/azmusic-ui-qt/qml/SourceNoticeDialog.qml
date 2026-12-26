// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// What a music source wants the user to read and agree to before it is
// switched on at all, and the question whether to go on.
//
// The words are the source's own: they are drawn as plain text, and given
// back to the core as they came, which takes an agreement only to the
// words the source has at that moment. Any answer but the one button
// leaves the source off.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

Popup {
    id: dialog

    property string sourceId: ""
    property string sourceName: ""
    property string words: ""

    // Asks about the source with this id, which is called `name` and has
    // `words` to be agreed to.
    function openFor(id, name, words) {
        dialog.sourceId = id;
        dialog.sourceName = name;
        dialog.words = words;
        dialog.open();
    }

    readonly property real room: Overlay.overlay ? Overlay.overlay.height : 480

    anchors.centerIn: Overlay.overlay
    width: Math.min(Theme.baseSize * 34, (Overlay.overlay ? Overlay.overlay.width : 640) - Theme.spacing * 6)
    modal: true
    focus: true
    padding: Theme.spacing * 3
    closePolicy: Popup.CloseOnEscape

    onAboutToShow: {
        scroll.contentY = 0;
        // The safe answer is the one Space and Enter give.
        notNow.forceActiveFocus(Qt.TabFocusReason);
    }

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

        Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            text: qsTr("Switch on %1?").arg(dialog.sourceName)
            color: Theme.text
            font.pixelSize: Theme.baseSize * 1.4
            font.weight: Font.DemiBold
            wrapMode: Text.WordWrap
            Accessible.role: Accessible.Heading
        }

        // The source's own words, as many as there are: a long notice
        // scrolls, and the buttons stay in sight.
        Flickable {
            id: scroll

            readonly property bool scrolls: scroll.contentHeight > scroll.height + 1

            Layout.fillWidth: true
            // Wider than the words, so that the ring drawn around them
            // while the keyboard is here touches none.
            Layout.leftMargin: -Theme.spacing
            Layout.rightMargin: -Theme.spacing
            Layout.preferredHeight: Math.min(notice.implicitHeight, dialog.room * 0.5)
            contentWidth: width
            contentHeight: notice.implicitHeight
            clip: true
            boundsBehavior: Flickable.StopAtBounds
            // Reached with Tab only where there is something to scroll.
            activeFocusOnTab: scroll.scrolls

            ScrollBar.vertical: ScrollBar {
                policy: scroll.scrolls ? ScrollBar.AlwaysOn : ScrollBar.AlwaysOff
            }

            WheelScroll {
                id: paging

                view: scroll
            }

            Keys.onUpPressed: paging.turn(0.5)
            Keys.onDownPressed: paging.turn(-0.5)
            Keys.onPressed: event => paging.key(event)

            Label {
                id: notice

                textFormat: Text.PlainText
                x: Theme.spacing
                width: scroll.width - Theme.spacing * 3
                text: dialog.words.trim()
                color: Theme.text
                wrapMode: Text.WordWrap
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

        RowLayout {
            Layout.fillWidth: true
            spacing: Theme.spacing

            Item {
                Layout.fillWidth: true
            }

            PageButton {
                id: notNow

                text: qsTr("Not now")
                Accessible.description: qsTr("The source stays off")
                onClicked: dialog.close()
            }

            PageButton {
                text: qsTr("I understand, switch it on")
                primary: true
                Accessible.name: qsTr("I understand, switch %1 on").arg(dialog.sourceName)
                onClicked: {
                    Sources.agree(dialog.sourceId, dialog.words);
                    dialog.close();
                }
            }
        }
    }
}
