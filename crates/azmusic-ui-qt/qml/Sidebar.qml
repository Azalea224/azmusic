// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The left column: the app's name, navigation, and the theme switch.
// Navigation has one entry until the library pages arrive in milestone 3.

import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

Rectangle {
    id: sidebar

    color: Theme.surface

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: Theme.spacing * 2
        spacing: Theme.spacing

        Label {
            text: App.name
            color: Theme.text
            font.pixelSize: Theme.baseSize * 1.6
            font.weight: Font.DemiBold
        }

        Label {
            text: qsTr("Version %1").arg(App.version)
            color: Theme.textMuted
            font.pixelSize: Theme.baseSize * 0.85
        }

        Item {
            Layout.preferredHeight: Theme.spacing * 2
        }

        Rectangle {
            Layout.fillWidth: true
            implicitHeight: Theme.baseSize * 2.6
            radius: Theme.radius
            color: Theme.surfaceRaised

            Label {
                anchors.fill: parent
                anchors.leftMargin: Theme.spacing * 1.5
                text: qsTr("Search")
                color: Theme.text
                verticalAlignment: Text.AlignVCenter
            }
        }

        Item {
            Layout.fillHeight: true
        }

        Button {
            id: schemeButton

            Layout.fillWidth: true
            implicitHeight: Theme.baseSize * 2.6
            text: Theme.dark ? qsTr("Use light theme") : qsTr("Use dark theme")
            onClicked: Theme.useScheme(!Theme.dark)

            contentItem: Label {
                text: schemeButton.text
                color: Theme.text
                horizontalAlignment: Text.AlignHCenter
                verticalAlignment: Text.AlignVCenter
            }

            background: Rectangle {
                radius: Theme.radius
                color: schemeButton.down || schemeButton.hovered ? Theme.surfaceRaised : "transparent"
                border.width: 1
                border.color: Theme.border
            }
        }
    }
}
