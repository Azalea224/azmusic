// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Search: a text field and the list of tracks it found.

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

        TextField {
            id: field

            Layout.fillWidth: true
            Layout.leftMargin: Theme.spacing * 3
            Layout.rightMargin: Theme.spacing * 3
            implicitHeight: Theme.baseSize * 3
            leftPadding: Theme.spacing * 2
            rightPadding: Theme.spacing * 2
            focus: true
            placeholderText: qsTr("Search for songs")
            placeholderTextColor: Theme.textMuted
            color: Theme.text
            selectionColor: Theme.accent
            selectedTextColor: Theme.accentText
            font.pixelSize: Theme.baseSize * 1.1
            Accessible.name: qsTr("Search")

            onAccepted: {
                typingPause.stop();
                SearchModel.search(text);
            }
            onTextEdited: typingPause.restart()

            background: Rectangle {
                radius: Theme.radius
                color: Theme.surface
                border.width: field.activeFocus ? 2 : 1
                border.color: field.activeFocus ? Theme.accent : Theme.border
            }

            // Search shortly after the user stops typing, so not every key
            // press becomes a request.
            Timer {
                id: typingPause

                interval: 350
                onTriggered: SearchModel.search(field.text)
            }
        }

        Label {
            id: status

            Layout.fillWidth: true
            Layout.leftMargin: Theme.spacing * 3
            Layout.rightMargin: Theme.spacing * 3
            visible: text.length > 0
            wrapMode: Text.WordWrap
            color: SearchModel.error.length > 0 ? Theme.danger : Theme.textMuted
            text: {
                if (SearchModel.error.length > 0)
                    return qsTr("Search failed: %1").arg(SearchModel.error);
                if (SearchModel.busy)
                    return qsTr("Searching...");
                if (SearchModel.query.length === 0)
                    return "";
                if (results.count === 0)
                    return qsTr("Nothing found for \"%1\"").arg(SearchModel.query);
                if (results.count === 1)
                    return qsTr("1 song");
                return qsTr("%L1 songs").arg(results.count);
            }
        }

        ListView {
            id: results

            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            model: SearchModel
            reuseItems: true
            boundsBehavior: Flickable.StopAtBounds
            Accessible.role: Accessible.List
            Accessible.name: qsTr("Search results")

            delegate: TrackRow {
                width: ListView.view.width
                onActivated: SearchModel.play(index)
                onMenuRequested: {
                    rowMenu.row = index;
                    rowMenu.popup();
                }
            }

            ScrollBar.vertical: ScrollBar {
                policy: ScrollBar.AsNeeded
            }

            Label {
                anchors.centerIn: parent
                width: Math.min(parent.width - Theme.spacing * 6, 420)
                visible: SearchModel.query.length === 0
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.WordWrap
                color: Theme.textMuted
                text: qsTr("Type the name of a song or an artist, then press Enter.")
            }
        }
    }

    ThemedMenu {
        id: rowMenu

        // The row the menu was opened for.
        property int row: -1

        Action {
            text: qsTr("Play next")
            onTriggered: SearchModel.playNext(rowMenu.row)
        }

        Action {
            text: qsTr("Add to queue")
            onTriggered: SearchModel.enqueue(rowMenu.row)
        }

        Action {
            text: qsTr("Start radio")
            onTriggered: SearchModel.startRadio(rowMenu.row)
        }
    }
}
