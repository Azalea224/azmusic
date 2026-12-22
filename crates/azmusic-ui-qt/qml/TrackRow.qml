// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// One track in a list. The properties marked `required` are filled in from
// the model's roles of the same names.

import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

ItemDelegate {
    id: row

    required property int index
    required property string title
    required property string artists
    required property string duration
    required property bool explicit

    // Sent when the user picks this track, by mouse or keyboard.
    signal activated

    implicitHeight: Theme.baseSize * 4
    leftPadding: Theme.spacing * 3
    rightPadding: Theme.spacing * 3
    Accessible.name: qsTr("%1 by %2").arg(row.title).arg(row.artists)

    onClicked: row.activated()

    background: Rectangle {
        color: row.down || row.hovered || row.visualFocus ? Theme.surfaceRaised : "transparent"
    }

    contentItem: RowLayout {
        spacing: Theme.spacing * 2

        Label {
            Layout.preferredWidth: Theme.baseSize * 3.5
            text: row.index + 1
            color: Theme.textMuted
            horizontalAlignment: Text.AlignRight
            font.pixelSize: Theme.baseSize * 0.9
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: Theme.spacing / 4

            Label {
                Layout.fillWidth: true
                text: row.title
                color: Theme.text
                elide: Text.ElideRight
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: Theme.spacing

                Label {
                    visible: row.explicit
                    leftPadding: Theme.spacing / 2
                    rightPadding: Theme.spacing / 2
                    text: qsTr("E")
                    color: Theme.textMuted
                    font.pixelSize: Theme.baseSize * 0.7
                    font.weight: Font.DemiBold
                    Accessible.name: qsTr("Explicit")

                    background: Rectangle {
                        radius: Theme.radius / 3
                        color: Theme.border
                    }
                }

                Label {
                    Layout.fillWidth: true
                    text: row.artists
                    color: Theme.textMuted
                    elide: Text.ElideRight
                    font.pixelSize: Theme.baseSize * 0.9
                }
            }
        }

        Label {
            text: row.duration
            color: Theme.textMuted
            font.pixelSize: Theme.baseSize * 0.9
        }
    }
}
