// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The menu of playback speeds, with the one in use marked. A speed other
// than normal keeps the pitch.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

ThemedMenu {
    id: menu

    // The speeds on offer, where 1 is normal.
    readonly property var presets: [0.5, 0.75, 1, 1.25, 1.5, 1.75, 2]

    // A speed as it is written: the multiplication sign, as in "1.25 times".
    function written(speed) {
        return qsTr("%L1\u00d7").arg(speed);
    }

    width: Theme.baseSize * 10

    Repeater {
        model: menu.presets

        delegate: MenuItem {
            id: entry

            required property var modelData

            readonly property bool current: Math.abs(Player.speed - entry.modelData) < 0.001

            implicitHeight: Theme.baseSize * 2.4
            leftPadding: Theme.spacing * 1.5
            rightPadding: Theme.spacing * 1.5
            text: entry.modelData === 1 ? qsTr("%1 (normal)").arg(menu.written(1)) : menu.written(entry.modelData)
            checkable: true
            checked: entry.current
            Accessible.name: entry.text
            onTriggered: Player.changeSpeed(entry.modelData)

            // No tick box: the mark is drawn below.
            indicator: null

            contentItem: RowLayout {
                spacing: Theme.spacing

                // The speed in use is marked with a dot and heavier text,
                // so the mark does not rest on colour alone.
                Item {
                    Layout.preferredWidth: Theme.spacing
                    Layout.preferredHeight: Theme.spacing

                    Rectangle {
                        anchors.centerIn: parent
                        visible: entry.current
                        width: Theme.spacing * 0.75
                        height: width
                        radius: width / 2
                        color: Theme.accent
                    }
                }

                Label {
                    textFormat: Text.PlainText
                    Layout.fillWidth: true
                    text: entry.text
                    color: Theme.text
                    font.weight: entry.current ? Font.DemiBold : Font.Normal
                    verticalAlignment: Text.AlignVCenter
                    elide: Text.ElideRight
                }
            }

            background: Rectangle {
                radius: Theme.radius / 2
                color: entry.highlighted ? Theme.border : "transparent"
            }
        }
    }
}
