// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// A strip across the top of the window that says what playback needs and
// does not have: yt-dlp is missing, say, and how to get it.
//
// It is part of the window's layout, so it covers nothing, and it takes
// no focus unless the user goes to it. With everything there it is not
// shown at all. Putting it away lasts until azmusic closes or the answer
// changes: a different thing going missing is said again.

import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

Rectangle {
    id: notice

    // Asked for by "Details".
    signal detailsRequested

    // What is not met, from the `Diagnostics` singleton's JSON.
    readonly property var unmet: {
        try {
            return JSON.parse(Diagnostics.requirements).filter(requirement => requirement.met !== true);
        } catch (error) {
            return [];
        }
    }

    // The answer the user put away.
    property string putAway: ""

    // What is wrong with one requirement, in a few words.
    function wrong(requirement) {
        switch (requirement.state) {
        case "missing":
            return qsTr("%1 is missing").arg(requirement.name);
        case "too_old":
            return requirement.version.length > 0 ? qsTr("%1 %2 is too old").arg(requirement.name).arg(requirement.version) : qsTr("%1 is too old").arg(requirement.name);
        default:
            return qsTr("%1 does not run").arg(requirement.name);
        }
    }

    visible: notice.unmet.length > 0 && Diagnostics.requirements !== notice.putAway
    implicitHeight: content.implicitHeight + Theme.spacing * 3
    color: Theme.surfaceRaised
    Accessible.role: Accessible.AlertMessage
    Accessible.name: qsTr("Songs may not play: %1").arg(notice.unmet.map(requirement => notice.wrong(requirement)).join(", "))

    RowLayout {
        id: content

        anchors.left: parent.left
        anchors.right: parent.right
        anchors.verticalCenter: parent.verticalCenter
        anchors.leftMargin: Theme.spacing * 3
        anchors.rightMargin: Theme.spacing * 2
        spacing: Theme.spacing * 2

        // A mark in the colour of things gone wrong.
        Rectangle {
            Layout.alignment: Qt.AlignTop
            Layout.topMargin: Theme.baseSize * 0.35
            implicitWidth: Theme.baseSize * 0.7
            implicitHeight: implicitWidth
            radius: width / 2
            color: Theme.danger
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: Theme.spacing / 2

            Repeater {
                model: notice.unmet

                ColumnLayout {
                    id: need

                    required property var modelData

                    Layout.fillWidth: true
                    spacing: Theme.spacing / 4

                    Label {
                        Layout.fillWidth: true
                        text: qsTr("%1, so songs may not play.").arg(notice.wrong(need.modelData))
                        textFormat: Text.PlainText
                        color: Theme.text
                        font.weight: Font.DemiBold
                        wrapMode: Text.WordWrap
                    }

                    Label {
                        Layout.fillWidth: true
                        text: need.modelData.advice
                        textFormat: Text.PlainText
                        color: Theme.textMuted
                        wrapMode: Text.Wrap
                    }
                }
            }
        }

        PageButton {
            Layout.alignment: Qt.AlignTop
            // Not disabled while it looks: the keyboard would leave it.
            text: Diagnostics.checking ? qsTr("Checking…") : qsTr("Check again")
            Accessible.description: qsTr("Looks again for what playback needs, after you have installed it")
            onClicked: {
                if (!Diagnostics.checking)
                    Diagnostics.checkRequirements();
            }
        }

        PageButton {
            Layout.alignment: Qt.AlignTop
            text: qsTr("Details")
            Accessible.description: qsTr("Opens the diagnostics page")
            onClicked: notice.detailsRequested()
        }

        PageButton {
            Layout.alignment: Qt.AlignTop
            text: qsTr("Dismiss")
            Accessible.description: qsTr("Puts this notice away until azmusic is started again")
            onClicked: notice.putAway = Diagnostics.requirements
        }
    }

    // A line under the strip, as between the page and the player bar.
    Rectangle {
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        height: 1
        color: Theme.border
    }
}
