// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Search: a text field and the list of tracks it found.

import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

Item {
    id: page

    // Sent when a result that is not a song is chosen, or a song's menu
    // asks for its artist or album: `kind` and `id` are what
    // `PageModel.open` takes.
    signal pageRequested(string kind, string id)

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
            placeholderText: qsTr("Search for songs, albums, artists and playlists")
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

            // The suggestions see the field's keys first, and take the
            // ones that move through them or put them away.
            Keys.forwardTo: [suggestions]
            Keys.onShortcutOverride: event => event.accepted = suggestions.wants(event)

            SearchSuggestions {
                id: suggestions

                input: field
                onChosen: query => {
                    typingPause.stop();
                    field.text = query;
                    SearchModel.search(query);
                }
            }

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

        // What to search for.
        RowLayout {
            Layout.fillWidth: true
            Layout.leftMargin: Theme.spacing * 3
            Layout.rightMargin: Theme.spacing * 3
            spacing: Theme.spacing

            Repeater {
                model: [
                    {
                        "name": "all",
                        "label": qsTr("All")
                    },
                    {
                        "name": "songs",
                        "label": qsTr("Songs")
                    },
                    {
                        "name": "albums",
                        "label": qsTr("Albums")
                    },
                    {
                        "name": "artists",
                        "label": qsTr("Artists")
                    },
                    {
                        "name": "playlists",
                        "label": qsTr("Playlists")
                    }
                ]

                delegate: Button {
                    id: chip

                    required property var modelData
                    readonly property bool chosen: SearchModel.filter === modelData.name

                    text: modelData.label
                    leftPadding: Theme.spacing * 2
                    rightPadding: Theme.spacing * 2
                    implicitHeight: Theme.baseSize * 2.2
                    onClicked: SearchModel.changeFilter(modelData.name)
                    Accessible.name: chip.chosen ? qsTr("%1, chosen").arg(text) : text

                    contentItem: Label {
                        text: chip.text
                        color: chip.chosen ? Theme.accentText : Theme.text
                        horizontalAlignment: Text.AlignHCenter
                        verticalAlignment: Text.AlignVCenter
                        font.pixelSize: Theme.baseSize * 0.9
                    }

                    background: Rectangle {
                        radius: height / 2
                        color: chip.chosen ? Theme.accent : chip.down || chip.hovered ? Theme.surfaceRaised : "transparent"
                        border.width: chip.chosen ? 0 : 1
                        border.color: chip.visualFocus ? Theme.accent : Theme.border
                    }
                }
            }

            Item {
                Layout.fillWidth: true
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
                    return qsTr("1 result");
                return qsTr("%L1 results").arg(results.count);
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
            // How soon a glide after a touchpad swipe comes to rest.
            flickDeceleration: 3500
            Accessible.role: Accessible.List
            Accessible.name: qsTr("Search results")

            section.property: "section"
            section.delegate: SectionHeading {}

            delegate: ItemRow {
                width: ListView.view.width
                showArt: true
                current: kind === "track" && Player.hasTrack && Player.trackId === trackId
                onActivated: {
                    if (kind === "track")
                        SearchModel.play(index);
                    else
                        page.pageRequested(kind, pageId);
                }
                onMenuRequested: rowMenu.openFor(index, trackId, artistId, albumId, liked)
            }

            ScrollBar.vertical: ScrollBar {
                policy: ScrollBar.AsNeeded
            }

            WheelScroll {
                view: results
            }

            Label {
                anchors.centerIn: parent
                width: Math.min(parent.width - Theme.spacing * 6, 420)
                visible: SearchModel.query.length === 0
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.WordWrap
                color: Theme.textMuted
                text: qsTr("Type the name of a song, an album or an artist, then press Enter.")
            }
        }
    }

    TrackMenu {
        id: rowMenu

        onPlayNextRequested: row => SearchModel.playNext(row)
        onEnqueueRequested: row => SearchModel.enqueue(row)
        onRadioRequested: row => SearchModel.startRadio(row)
        onPageRequested: (kind, id) => page.pageRequested(kind, id)
    }
}
