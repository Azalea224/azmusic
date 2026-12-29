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

    // What there is to search for. A source without podcasts has none to
    // look for.
    readonly property var filters: [
        {
            "name": "all",
            "text": qsTr("All")
        },
        {
            "name": "songs",
            "text": qsTr("Songs")
        },
        {
            "name": "albums",
            "text": qsTr("Albums")
        },
        {
            "name": "artists",
            "text": qsTr("Artists")
        },
        {
            "name": "playlists",
            "text": qsTr("Playlists")
        },
        {
            "name": "podcasts",
            "text": qsTr("Podcasts")
        },
        {
            "name": "episodes",
            "text": qsTr("Episodes")
        }
    ].filter(kind => Sources.hasPodcasts || (kind.name !== "podcasts" && kind.name !== "episodes"))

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
        PageTabs {
            // Its first word stands under the field's edge, as under the
            // title of any other page.
            Layout.topMargin: -Theme.spacing
            Layout.leftMargin: Theme.spacing * 1.5
            Layout.rightMargin: Theme.spacing * 3
            label: qsTr("Search for")
            options: page.filters
            current: SearchModel.filter
            onOpened: name => SearchModel.changeFilter(name)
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
            // puts the list on it once there is one. Another source's
            // starts where it was left, which `ListPlace` sees to.
            Connections {
                target: SearchModel

                function onModelReset() {
                    results.currentIndex = -1;
                    // Its entries go by the row's number, and the rows
                    // are other rows now.
                    page.rowMenuMade?.close();
                }

                function onRowsRemoved() {
                    page.rowMenuMade?.close();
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
                        SearchModel.play(place);
                    else
                        result.leave();
                }
                onMenuRequested: byKey => {
                    results.currentIndex = index;
                    page.rowMenu().openFor(place, trackId, artistId, albumId, liked, disliked, byKey ? result : null, title);
                }

                // Clicked, it is where the user comes back to.
                function leave() {
                    results.currentIndex = index;
                    page.pageRequested(kind, pageId);
                }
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

    ListPlace {
        view: results
        scroller: scroller
        model: SearchModel
    }

    // The menu of a song's row, made the first time one is asked for: it is
    // over a megabyte, and there is one for each of the pages with songs.
    property TrackMenu rowMenuMade: null

    Component {
        id: rowMenuComponent

        TrackMenu {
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

    function rowMenu() {
        if (!page.rowMenuMade)
            page.rowMenuMade = rowMenuComponent.createObject(page);
        return page.rowMenuMade;
    }
}
