// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The window for putting a song in a playlist: one of the song's own
// service, or one that is kept on this computer.
//
// The two are shown here one under the other and are kept apart
// everywhere else. The service's come from `Account` and only for a song
// of the source on show, since a service's playlist takes its own songs;
// the ones kept here come from `Offline` and take a song of any source.
// Each row says which list it is of, and what is picked goes back the way
// it came: to `Account`, which needs the song's id alone, or to the list
// that holds the song (`offlinePicked`), which has the whole song. A list
// with nothing to offer is not shown at all, its name included.
//
// The song is carried by its id beside the row it was on, since that row
// may be another song by the time a playlist is picked.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

ThemedDialog {
    id: dialog

    property int row: -1
    property string trackId: ""
    property string title: ""

    // Sent when the user asks for a new playlist of the service, or for a
    // new one on this computer, to put the song in.
    signal newRequested(string trackId)
    signal newOfflineRequested(int row, string trackId)
    // Sent when the user picks one of the playlists on this computer.
    signal offlinePicked(int row, string trackId, string playlistId)

    // Opens the window for the song on a row. `title` may be empty.
    function openFor(row, trackId, title) {
        dialog.row = row;
        dialog.trackId = trackId;
        dialog.title = title;
        find.clear();
        dialog.steered = false;
        dialog.savesToo = Offline.available && Sources.canSave(trackId);
        dialog.saved = Offline.available && Offline.stateOf(trackId) === "saved";
        dialog.open();
    }

    // Whether the song would be saved as well by going into a playlist
    // on this computer, and whether it is saved already: both as they
    // were when the window was opened.
    property bool savesToo: false
    property bool saved: false

    // Whether the service's playlists can take the song.
    readonly property bool byService: Account.state === "in" && Account.editsPlaylists && dialog.trackId.split(":")[0] === Sources.current

    // Whether there are more playlists than are found at a glance.
    readonly property bool many: (dialog.byService ? Account.playlistIds.length : 0) + (Offline.available ? Offline.playlistIds.length : 0) > 8

    // What is typed to narrow the lists by.
    readonly property string wanted: dialog.many ? find.text.trim().toLowerCase() : ""

    // Whether the row that is marked was gone to by the user. Marked by
    // the window itself, a row that makes a new playlist is not what
    // Enter means after a name nothing goes by.
    property bool steered: false
    // Which one the user went to, and what the lists were narrowed by
    // then: it stays marked when the lists change under it.
    property string steeredTo: ""
    property string steeredIn: ""

    function key(entry) {
        return entry ? entry.list + " " + entry.id : "";
    }

    // The rows of one list: a new playlist first, then the ones there
    // are, or those whose name has what is typed in it.
    function rowsOf(list, names, ids) {
        const rows = [
            {
                "list": list,
                "id": "",
                "name": qsTr("New playlist\u2026"),
                "first": true
            }
        ];
        for (let i = 0; i < ids.length; i++) {
            if (dialog.wanted.length === 0 || names[i].toLowerCase().indexOf(dialog.wanted) >= 0)
                rows.push({
                    "list": list,
                    "id": ids[i],
                    "name": names[i],
                    "first": false
                });
        }
        return rows;
    }

    // Nothing while the window is closed: it is kept, and would otherwise
    // be filled anew at every change to a playlist.
    readonly property var rows: !dialog.visible ? [] : (dialog.byService ? dialog.rowsOf("service", Account.playlistNames, Account.playlistIds) : []).concat(Offline.available ? dialog.rowsOf("offline", Offline.playlistNames, Offline.playlistIds) : [])

    // Whether any playlist is left to pick.
    readonly property bool found: dialog.rows.some(entry => entry.id.length > 0)

    // Marks the row the user went to, or else the first playlist there is,
    // or the way to a new one.
    function mark() {
        if (dialog.steered) {
            playlists.currentIndex = dialog.rows.findIndex(entry => dialog.key(entry) === dialog.steeredTo);
            playlists.positionViewAtIndex(playlists.currentIndex, ListView.Contain);
            return;
        }
        playlists.currentIndex = Math.max(0, dialog.rows.findIndex(entry => entry.id.length > 0));
        playlists.positionViewAtBeginning();
        playlists.positionViewAtIndex(playlists.currentIndex, ListView.Contain);
    }

    function step(by) {
        const to = Math.max(0, Math.min(playlists.count - 1, playlists.currentIndex + by));
        if (to !== playlists.currentIndex) {
            playlists.currentIndex = to;
            dialog.steered = true;
            dialog.steeredTo = dialog.key(dialog.rows[to]);
            dialog.steeredIn = dialog.wanted;
        }
    }

    // The keys that go further than one row. Home and End are the
    // field's own while the keyboard is there.
    function leap(event, inField) {
        const page = Math.max(1, Math.floor(playlists.height / Sizes.control) - 1);
        if (event.key === Qt.Key_PageUp)
            dialog.step(-page);
        else if (event.key === Qt.Key_PageDown)
            dialog.step(page);
        else if (event.key === Qt.Key_Home && !inField)
            dialog.step(-playlists.count);
        else if (event.key === Qt.Key_End && !inField)
            dialog.step(playlists.count);
        else
            return;
        event.accepted = true;
    }

    // Puts the song where a row says, and closes.
    function pick(index) {
        const entry = dialog.rows[index];
        if (!entry)
            return;
        dialog.close();
        if (entry.list === "service") {
            if (entry.id.length === 0)
                dialog.newRequested(dialog.trackId);
            else
                Account.addToPlaylist(entry.id, dialog.trackId, dialog.title);
        } else if (entry.id.length === 0) {
            dialog.newOfflineRequested(dialog.row, dialog.trackId);
        } else {
            // It is said once it was done, which only the core knows.
            Offline.sayWhenAdded(entry.id, dialog.title);
            dialog.offlinePicked(dialog.row, dialog.trackId, entry.id);
        }
    }

    // Enter, wherever the keyboard is. The one that opened this window
    // may still be held down, and picks nothing here.
    function pickMarked(event) {
        if (!event.isAutoRepeat && (dialog.found || dialog.steered || dialog.wanted.length === 0))
            dialog.pick(playlists.currentIndex);
        event.accepted = true;
    }

    function takeKeyboard() {
        if (dialog.many)
            find.forceActiveFocus(Qt.TabFocusReason);
        else
            playlists.forceActiveFocus(Qt.TabFocusReason);
    }

    heading: qsTr("Add to playlist")
    about: dialog.title
    widest: Theme.baseSize * 28
    closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutside

    onAboutToShow: dialog.takeKeyboard()
    onOpened: dialog.mark()
    // The lists can come, or go, while the window is open.
    onManyChanged: {
        if (dialog.visible)
            dialog.takeKeyboard();
    }
    onRowsChanged: {
        dialog.steered = dialog.steered && dialog.steeredIn === dialog.wanted && dialog.rows.some(entry => dialog.key(entry) === dialog.steeredTo);
        dialog.mark();
        Qt.callLater(dialog.mark);
        if (dialog.visible && dialog.rows.length === 0)
            dialog.close();
    }

    ThemedField {
        id: find

        visible: dialog.many
        placeholderText: qsTr("Find a playlist")
        Accessible.name: qsTr("Find a playlist by its name")
        inputMethodHints: Qt.ImhNoPredictiveText
        // The keyboard stays here while the arrows go through the list.
        Keys.onUpPressed: dialog.step(-1)
        Keys.onDownPressed: dialog.step(1)
        Keys.onReturnPressed: event => dialog.pickMarked(event)
        Keys.onEnterPressed: event => dialog.pickMarked(event)
        Keys.onPressed: event => dialog.leap(event, true)
    }

    Label {
        textFormat: Text.PlainText
        Layout.fillWidth: true
        visible: dialog.wanted.length > 0 && !dialog.found
        text: qsTr("No playlist has that in its name.")
        color: Theme.textMuted
        wrapMode: Text.WordWrap
    }

    ListView {
        id: playlists

        // The most it may take of the window, under the field where there
        // is one.
        readonly property real most: Math.min(Theme.baseSize * 26, dialog.room - (dialog.many ? find.implicitHeight + Theme.spacing * 2 : 0))

        Layout.fillWidth: true
        // With a field over it the list keeps its height, however few
        // rows are left: the window would jump at every letter.
        Layout.preferredHeight: Math.max(Sizes.control, dialog.many ? playlists.most : Math.min(playlists.contentHeight, playlists.most))
        clip: true
        model: dialog.rows
        boundsBehavior: Flickable.StopAtBounds
        flickDeceleration: 3500
        highlightMoveDuration: 0
        activeFocusOnTab: true
        Accessible.role: Accessible.List
        Accessible.name: qsTr("Playlists")
        Keys.onUpPressed: dialog.step(-1)
        Keys.onDownPressed: dialog.step(1)
        Keys.onReturnPressed: event => dialog.pickMarked(event)
        Keys.onEnterPressed: event => dialog.pickMarked(event)
        Keys.onPressed: event => dialog.leap(event, false)

        delegate: Column {
            id: entry

            required property int index
            required property var modelData

            readonly property bool offline: entry.modelData.list === "offline"
            readonly property bool marked: entry.ListView.isCurrentItem

            width: ListView.view.width

            // Whose playlists the ones from here on are.
            Label {
                textFormat: Text.PlainText
                visible: entry.modelData.first
                width: parent.width
                topPadding: entry.index > 0 ? Theme.spacing * 2 : 0
                bottomPadding: Theme.spacing / 2
                text: entry.offline ? qsTr("On this computer") : Account.service
                color: Theme.text
                font.weight: Font.DemiBold
                elide: Text.ElideRight
                Accessible.role: Accessible.Heading
            }

            Label {
                textFormat: Text.PlainText
                visible: entry.modelData.first && entry.offline && text.length > 0
                width: parent.width
                bottomPadding: Theme.spacing / 2
                text: dialog.saved ? "" : dialog.savesToo ? qsTr("This also saves the song to play offline.") : qsTr("This song can be listed here, not saved.")
                color: Theme.textMuted
                font.pixelSize: Sizes.small
                wrapMode: Text.WordWrap
            }

            ItemDelegate {
                id: button

                width: parent.width
                height: Sizes.control
                leftPadding: Theme.spacing
                rightPadding: Theme.spacing
                topPadding: 0
                bottomPadding: 0
                // The list is what Tab stops at.
                focusPolicy: Qt.NoFocus
                focus: entry.marked
                onClicked: dialog.pick(entry.index)
                Accessible.name: entry.offline ? qsTr("%1, on this computer").arg(entry.modelData.name) : qsTr("%1, %2").arg(entry.modelData.name).arg(Account.service)

                contentItem: RowLayout {
                    spacing: Theme.spacing * 1.5

                    Icon {
                        small: true
                        glyph: entry.modelData.id.length === 0 ? "add" : "queue"
                        ink: Theme.textMuted
                    }

                    Label {
                        textFormat: Text.PlainText
                        Layout.fillWidth: true
                        text: entry.modelData.name
                        color: Theme.text
                        elide: Text.ElideRight
                        horizontalAlignment: Text.AlignLeft
                    }
                }

                background: Rectangle {
                    radius: Theme.radius
                    color: button.down || button.hovered || entry.marked ? Theme.surfaceRaised : "transparent"
                    // The row Enter means, while the keyboard is on the
                    // list or on the field over it.
                    border.width: entry.marked && (playlists.activeFocus || find.activeFocus) ? 2 : 0
                    border.color: Theme.text
                }
            }
        }

        ScrollBar.vertical: ScrollBar {
            policy: ScrollBar.AsNeeded
        }

        WheelScroll {
            view: playlists
        }
    }

    buttons: PageButton {
        text: qsTr("Cancel")
        onClicked: dialog.close()
    }
}
