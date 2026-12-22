// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The play queue: what is playing, what comes after it, and whether the
// queue carries on with similar tracks when it runs out.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

Item {
    id: page

    ColumnLayout {
        anchors.fill: parent
        anchors.topMargin: Theme.spacing * 3
        spacing: Theme.spacing * 2

        RowLayout {
            Layout.fillWidth: true
            Layout.leftMargin: Theme.spacing * 3
            Layout.rightMargin: Theme.spacing * 3
            spacing: Theme.spacing * 2

            ColumnLayout {
                Layout.fillWidth: true
                spacing: Theme.spacing / 4

                Label {
                    text: qsTr("Queue")
                    color: Theme.text
                    font.pixelSize: Theme.baseSize * 1.6
                    font.weight: Font.DemiBold
                    Accessible.role: Accessible.Heading
                }

                Label {
                    color: Theme.textMuted
                    font.pixelSize: Theme.baseSize * 0.9
                    text: {
                        if (QueueModel.length === 0)
                            return qsTr("Empty");
                        if (QueueModel.length === 1)
                            return qsTr("1 song");
                        return qsTr("%L1 songs").arg(QueueModel.length);
                    }
                }
            }

            Switch {
                id: autoplay

                text: qsTr("Autoplay")
                spacing: Theme.spacing
                Accessible.description: qsTr("When the queue ends, carry on with similar songs")
                onToggled: QueueModel.changeAutoplay(checked)

                // Follow the setting, which the click above changes by way
                // of the core.
                Binding {
                    autoplay.checked: QueueModel.autoplay
                }

                indicator: Rectangle {
                    x: autoplay.leftPadding
                    y: autoplay.topPadding + (autoplay.availableHeight - height) / 2
                    implicitWidth: Theme.baseSize * 2.6
                    implicitHeight: Theme.baseSize * 1.4
                    radius: height / 2
                    color: autoplay.checked ? Theme.accent : Theme.border
                    border.width: autoplay.visualFocus ? 2 : 0
                    border.color: Theme.text

                    Rectangle {
                        x: autoplay.checked ? parent.width - width - 3 : 3
                        y: 3
                        width: parent.height - 6
                        height: width
                        radius: width / 2
                        color: autoplay.checked ? Theme.accentText : Theme.text
                    }
                }

                contentItem: Label {
                    leftPadding: autoplay.indicator.width + autoplay.spacing
                    text: autoplay.text
                    color: Theme.text
                    verticalAlignment: Text.AlignVCenter
                }
            }

            Button {
                id: clear

                implicitHeight: Theme.baseSize * 2.4
                leftPadding: Theme.spacing * 2
                rightPadding: Theme.spacing * 2
                enabled: QueueModel.length > 0
                opacity: enabled ? 1 : 0.5
                text: qsTr("Clear")
                Accessible.name: qsTr("Clear the queue")
                onClicked: QueueModel.clear()

                contentItem: Label {
                    text: clear.text
                    color: Theme.text
                    horizontalAlignment: Text.AlignHCenter
                    verticalAlignment: Text.AlignVCenter
                }

                background: Rectangle {
                    radius: Theme.radius
                    color: clear.down || clear.hovered ? Theme.surfaceRaised : "transparent"
                    border.width: clear.visualFocus ? 2 : 1
                    border.color: clear.visualFocus ? Theme.text : Theme.border
                }
            }
        }

        ListView {
            id: list

            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            model: QueueModel
            reuseItems: true
            boundsBehavior: Flickable.StopAtBounds
            // How soon a glide after a touchpad swipe comes to rest.
            flickDeceleration: 3500
            Accessible.role: Accessible.List
            Accessible.name: qsTr("Queue")

            delegate: TrackRow {
                width: ListView.view.width
                current: index === QueueModel.currentRow
                onActivated: QueueModel.play(index)
                onMenuRequested: {
                    rowMenu.row = index;
                    rowMenu.popup();
                }
            }

            ScrollBar.vertical: ScrollBar {
                policy: ScrollBar.AsNeeded
            }

            WheelScroll {
                view: list
            }

            // Keep the track that is playing in view as the queue moves on.
            Connections {
                target: QueueModel

                function onCurrentRowChanged() {
                    if (QueueModel.currentRow >= 0)
                        list.positionViewAtIndex(QueueModel.currentRow, ListView.Contain);
                }
            }

            Label {
                anchors.centerIn: parent
                width: Math.min(parent.width - Theme.spacing * 6, 420)
                visible: QueueModel.length === 0
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.WordWrap
                color: Theme.textMuted
                text: qsTr("Nothing is queued. Search for a song and play it, or add songs from their menus.")
            }
        }
    }

    ThemedMenu {
        id: rowMenu

        // The row the menu was opened for.
        property int row: -1

        Action {
            text: qsTr("Play now")
            onTriggered: QueueModel.play(rowMenu.row)
        }

        Action {
            text: qsTr("Play next")
            // Behind the song that is playing, wherever this one is now.
            enabled: rowMenu.row !== QueueModel.currentRow && rowMenu.row !== QueueModel.currentRow + 1
            onTriggered: QueueModel.moveRow(rowMenu.row, rowMenu.row > QueueModel.currentRow ? QueueModel.currentRow + 1 : QueueModel.currentRow)
        }

        Action {
            text: qsTr("Move up")
            enabled: rowMenu.row > 0
            onTriggered: QueueModel.moveRow(rowMenu.row, rowMenu.row - 1)
        }

        Action {
            text: qsTr("Move down")
            enabled: rowMenu.row >= 0 && rowMenu.row < QueueModel.length - 1
            onTriggered: QueueModel.moveRow(rowMenu.row, rowMenu.row + 1)
        }

        Action {
            text: qsTr("Remove from queue")
            onTriggered: QueueModel.remove(rowMenu.row)
        }
    }
}
