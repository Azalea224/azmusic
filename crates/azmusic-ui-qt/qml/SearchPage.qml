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
    // Sent when a song's menu asks for a new playlist to put the song in.
    signal newPlaylistRequested(string trackId)
    // Sent when a song's menu asks for a new offline playlist to put the
    // song in: where the song is ("search"), its row, its id, and a
    // title to start from, which is empty.
    signal offlinePlaylistRequested(string origin, int row, string trackId, string title)

    // Gives the keyboard to the search field, with what is in it
    // selected, to type over.
    function takeFocus() {
        field.forceActiveFocus(Qt.ShortcutFocusReason);
        field.selectAll();
    }

    // Puts what was searched for in the field, where that is not what the
    // user has just typed there: another source has come on show.
    function showQuery() {
        field.text = SearchModel.query;
    }

    // Gives the keyboard back after a visit to another page: to what was
    // found, on the row it was on, or to the field when nothing was.
    function resume() {
        if (results.count > 0)
            scroller.takeKeyboard();
        else
            page.takeFocus();
    }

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
            // A source that takes something other than words to look
            // for says so itself, below.
            placeholderText: Sources.searchHint.length > 0 ? "" : Sources.hasPodcasts ? qsTr("Search for songs, albums, artists, playlists and podcasts") : qsTr("Search for songs, albums, artists and playlists")
            placeholderTextColor: Theme.textMuted
            color: Theme.text
            selectionColor: Theme.accent
            selectedTextColor: Theme.accentText
            font.pixelSize: Theme.baseSize * 1.1
            Accessible.name: qsTr("Search")
            Accessible.description: Sources.searchHint

            // A search is made when it is asked for, with Enter or by
            // picking a suggestion, as in the service's own web app.
            // While typing only the suggestions are asked for: a search
            // at every pause as well would be two requests a pause.
            onAccepted: SearchModel.search(text)
            // Down goes on to what was found.
            Keys.onDownPressed: {
                if (results.count > 0)
                    scroller.takeKeyboard();
            }

            // The suggestions see the field's keys first, and take the
            // ones that move through them or put them away.
            Keys.forwardTo: [suggestions]
            Keys.onShortcutOverride: event => event.accepted = suggestions.wants(event)

            // The source's own words, so drawn as plain text, which
            // the field's own placeholder is not held to.
            Label {
                anchors.fill: parent
                anchors.leftMargin: field.leftPadding
                anchors.rightMargin: field.rightPadding
                visible: Sources.searchHint.length > 0 && field.text.length === 0 && field.preeditText.length === 0
                textFormat: Text.PlainText
                text: Sources.searchHint
                color: Theme.textMuted
                font: field.font
                elide: Text.ElideRight
                verticalAlignment: Text.AlignVCenter
                // The field says what it is; this is not read twice.
                Accessible.ignored: true
            }

            SearchSuggestions {
                id: suggestions

                input: field
                onChosen: query => {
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
                    },
                    {
                        "name": "podcasts",
                        "label": qsTr("Podcasts")
                    },
                    {
                        "name": "episodes",
                        "label": qsTr("Episodes")
                    }
                ]

                delegate: Button {
                    id: chip

                    required property var modelData
                    readonly property bool chosen: SearchModel.filter === modelData.name

                    text: modelData.label
                    // A source without podcasts has none to look for.
                    visible: Sources.hasPodcasts || (modelData.name !== "podcasts" && modelData.name !== "episodes")
                    leftPadding: Theme.spacing * 2
                    rightPadding: Theme.spacing * 2
                    implicitHeight: Theme.baseSize * 2.2
                    onClicked: SearchModel.changeFilter(modelData.name)
                    Keys.onReturnPressed: chip.click()
                    Keys.onEnterPressed: chip.click()
                    Accessible.name: chip.chosen ? qsTr("%1, chosen").arg(text) : text

                    contentItem: Label {
                        textFormat: Text.PlainText
                        text: chip.text
                        color: chip.chosen ? Theme.accentText : Theme.text
                        horizontalAlignment: Text.AlignHCenter
                        verticalAlignment: Text.AlignVCenter
                        font.pixelSize: Sizes.small
                    }

                    background: Rectangle {
                        radius: height / 2
                        color: chip.chosen ? Theme.accent : chip.down || chip.hovered ? Theme.surfaceRaised : "transparent"
                        border.width: chip.visualFocus ? 2 : chip.chosen ? 0 : 1
                        border.color: chip.visualFocus ? Theme.text : Theme.border
                    }
                }
            }

            Item {
                Layout.fillWidth: true
            }
        }

        Label {
            textFormat: Text.PlainText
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
            // The row the keyboard is on is brought into view at once.
            highlightMoveDuration: 0
            // Another search starts at its first row: `WheelScroll`
            // puts the list on it once there is one.
            Connections {
                target: SearchModel

                function onModelReset() {
                    results.currentIndex = -1;
                    // Its entries go by the row's number, and the rows
                    // are other rows now.
                    rowMenu.close();
                }

                function onRowsRemoved() {
                    rowMenu.close();
                }
            }
            // Up from the first result is back to the field.
            Keys.onUpPressed: event => {
                if (results.currentIndex <= 0)
                    field.forceActiveFocus(Qt.TabFocusReason);
                else
                    event.accepted = false;
            }

            section.property: "section"
            section.delegate: SectionHeading {}

            delegate: ItemRow {
                id: result

                width: ListView.view.width
                showArt: true
                current: kind === "track" && Player.hasTrack && Player.trackId === trackId
                onActivated: {
                    if (kind === "track")
                        SearchModel.play(index);
                    else
                        page.pageRequested(kind, pageId);
                }
                onMenuRequested: byKey => rowMenu.openFor(index, trackId, artistId, albumId, liked, disliked, byKey ? result : null, title)
            }

            ScrollBar.vertical: ScrollBar {
                policy: ScrollBar.AsNeeded
            }

            WheelScroll {
                id: scroller

                view: results
            }

            Label {
                textFormat: Text.PlainText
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
        onNewPlaylistRequested: trackId => page.newPlaylistRequested(trackId)
        onSaveRequested: row => SearchModel.saveRow(row)
        onOfflineAddRequested: (row, trackId, playlistId) => SearchModel.addRowToOffline(row, trackId, playlistId)
        onNewOfflinePlaylistRequested: (row, trackId) => page.offlinePlaylistRequested("search", row, trackId, "")
    }
}
