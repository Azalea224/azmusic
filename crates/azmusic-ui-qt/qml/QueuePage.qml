// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The play queue: what is playing, what comes after it, and whether the
// queue carries on with similar tracks when it runs out.
//
// A song is moved by dragging its row with the mouse, or with Alt+Up and
// Alt+Down, or from its menu. Which row is being dragged is the model's
// to know (`QueueModel.dragRow`): the queue changes while music plays, and
// the model keeps the drag on the song it began with, or ends it if that
// song has gone. This page only works out where the pointer is.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

Item {
    id: page

    // Sent when a song's menu asks for a new offline playlist to put the
    // song in: where the song is ("queue"), its row, its id, and a title
    // to start from, which is empty.
    signal offlinePlaylistRequested(string origin, int row, string trackId, string title)
    // Sent when a song's menu asks for a new playlist of its service to
    // put the song in.
    signal newPlaylistRequested(string trackId)
    // Sent when a song's menu asks for its artist or album: `kind` and
    // `id` are what `PageModel.open` takes.
    signal pageRequested(string kind, string id)

    // Gives the keyboard to the list, on the song that is playing.
    function takeFocus() {
        if (QueueModel.currentRow >= 0)
            list.currentIndex = QueueModel.currentRow;
        scroller.takeKeyboard();
    }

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
                    textFormat: Text.PlainText
                    text: qsTr("Queue")
                    color: Theme.text
                    font.pixelSize: Sizes.title
                    font.weight: Font.DemiBold
                    Accessible.role: Accessible.Heading
                }

                Label {
                    textFormat: Text.PlainText
                    color: Theme.textMuted
                    font.pixelSize: Sizes.small
                    text: {
                        if (QueueModel.length === 0)
                            return qsTr("Empty");
                        if (QueueModel.length === 1)
                            return qsTr("1 song");
                        return qsTr("%L1 songs").arg(QueueModel.length);
                    }
                }
            }

            ThemedSwitch {
                id: autoplay

                text: qsTr("Autoplay")
                Accessible.description: qsTr("When the queue ends, carry on with similar songs")
                onToggled: QueueModel.changeAutoplay(checked)

                // Follow the setting, which the click above changes by way
                // of the core.
                Binding {
                    autoplay.checked: QueueModel.autoplay
                }
            }

            PageButton {
                enabled: QueueModel.length > 0
                text: qsTr("Clear")
                Accessible.name: qsTr("Clear the queue")
                onClicked: QueueModel.clear()
            }
        }

        ListView {
            id: list

            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            // Until the page has been shown once the list has no height,
            // and a list with rows and no room for one builds them and
            // lets them go again at every frame: the whole window was
            // redrawn at the screen's rate for as long as songs were
            // queued. So it is given its rows once it has room.
            property bool placed: false
            onHeightChanged: {
                if (list.height > 0)
                    list.placed = true;
            }
            onPlacedChanged: Qt.callLater(list.begin)
            model: list.placed ? QueueModel : null
            reuseItems: true
            boundsBehavior: Flickable.StopAtBounds
            // How soon a glide after a touchpad swipe comes to rest.
            flickDeceleration: 3500
            Accessible.role: Accessible.List
            Accessible.name: qsTr("Queue")
            // The row the keyboard is on is brought into view at once.
            highlightMoveDuration: 0
            // The mouse drags a row, so it does not drag the list as
            // well. A wheel, a touchpad and a finger on a screen move the
            // list as before. The arrow keys would otherwise go the way
            // of `interactive`.
            interactive: !press.active
            keyNavigationEnabled: true

            // The title of the song being dragged.
            property string dragTitle: ""

            // The row the dragged song would go in front of if it were
            // let go now, or the number of rows for the end.
            property int gap: -1

            // Whether letting go there would move the song at all.
            readonly property bool wouldMove: QueueModel.dragRow >= 0 && list.gap >= 0 && list.gap !== QueueModel.dragRow && list.gap !== QueueModel.dragRow + 1

            // Set when a drag was taken away rather than let go: the
            // page went out of sight under it, say.
            property bool dragLost: false

            // Where the pointer of the drag is, or was pressed, in the
            // list as it is on the screen. The handler itself counts in
            // the list's contents, which scroll under a pointer that is
            // keeping still.
            function pointer() {
                return list.mapFromItem(null, reorder.centroid.scenePosition);
            }

            function pressed() {
                return list.mapFromItem(null, reorder.centroid.scenePressPosition);
            }

            // Works out `gap` from where the pointer is.
            function aim() {
                if (!reorder.active)
                    return;
                const y = Math.max(0, Math.min(list.height, list.pointer().y)) + list.contentY;
                const row = list.indexAt(list.width / 2, y);
                const item = row >= 0 ? list.itemAtIndex(row) : null;
                if (!item)
                    list.gap = y <= list.originY ? 0 : list.count;
                else
                    list.gap = y > item.y + item.height / 2 ? row + 1 : row;
            }

            // The first rows are here. The page may have been given the
            // keyboard before they were, for the song that is playing,
            // and a list with no row to be on is put on its first one.
            function begin() {
                if (QueueModel.currentRow >= 0)
                    list.currentIndex = QueueModel.currentRow;
                list.showCurrent();
            }

            // Brings the track that is playing into view. Not under a
            // drag: the list would move away from the pointer.
            function showCurrent() {
                if (list.placed && QueueModel.currentRow >= 0 && !reorder.active)
                    list.positionViewAtIndex(QueueModel.currentRow, ListView.Contain);
            }

            // The drag is over: move the song, unless the drag was lost.
            function settle() {
                if (list.dragLost)
                    QueueModel.cancelDrag();
                else
                    QueueModel.dropBefore(list.gap);
                list.dragLost = false;
                list.gap = -1;
            }

            delegate: TrackRow {
                id: queued

                // How the song stands with being saved to play offline.
                required property string saved

                savedMark: queued.saved
                savedWhy: queued.saved === "failed" ? Offline.failureOf(QueueModel.trackId(index)) : ""
                width: ListView.view.width
                current: index === QueueModel.currentRow
                movable: true
                opacity: index === QueueModel.dragRow ? 0.4 : 1
                onActivated: QueueModel.play(index)
                onMenuRequested: byKey => {
                    const rating = QueueModel.rating(index);
                    page.rowMenu().openFor(index, QueueModel.trackId(index), QueueModel.artistId(index), QueueModel.albumId(index), rating === "liked", rating === "disliked", byKey ? queued : null, title);
                }
                onMoveRequested: by => QueueModel.moveRow(index, index + by)
                onRemoveRequested: QueueModel.remove(index)
            }

            ScrollBar.vertical: ScrollBar {
                id: bar

                policy: ScrollBar.AsNeeded
            }

            WheelScroll {
                id: scroller

                view: list
            }

            // Whether a mouse button is down over the list.
            PointHandler {
                id: press

                target: null
                acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad
                acceptedButtons: Qt.LeftButton
            }

            // Dragging a row. Until the pointer has travelled a little
            // this only watches, so a click on a row is still a click;
            // then it takes the press away from the row.
            DragHandler {
                id: reorder

                target: null
                acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad
                acceptedButtons: Qt.LeftButton
                grabPermissions: PointerHandler.CanTakeOverFromAnything
                // The scroll bar is dragged too, and is not a row.
                enabled: !bar.hovered && !bar.pressed

                onActiveChanged: {
                    if (reorder.active) {
                        const at = list.pressed();
                        const row = list.indexAt(at.x + list.contentX, at.y + list.contentY);
                        const item = row >= 0 ? list.itemAtIndex(row) : null;
                        list.dragTitle = item ? item.title : "";
                        list.dragLost = false;
                        QueueModel.beginDrag(row);
                        list.aim();
                    } else {
                        // Once Qt has said whether the drag was let go or
                        // taken away, which it does around this moment.
                        Qt.callLater(list.settle);
                    }
                }
                onCentroidChanged: list.aim()
                onGrabChanged: (transition, point) => {
                    if (transition === PointerDevice.CancelGrabExclusive)
                        list.dragLost = true;
                }
            }

            // Near the top or the bottom edge a drag scrolls the list,
            // faster the nearer the edge.
            Timer {
                interval: 16
                repeat: true
                running: reorder.active && QueueModel.dragRow >= 0
                onTriggered: {
                    const edge = Theme.baseSize * 3;
                    const y = list.pointer().y;
                    const over = y < edge ? y - edge : y > list.height - edge ? y - (list.height - edge) : 0;
                    if (over === 0)
                        return;
                    const to = scroller.clamped(list.contentY + Math.max(-1, Math.min(1, over / edge)) * Theme.baseSize * 1.5);
                    if (to !== list.contentY) {
                        list.contentY = to;
                        list.aim();
                    }
                }
            }

            // Where the dragged song will land: a line between two rows,
            // which scrolls with them.
            Rectangle {
                readonly property Item under: list.wouldMove ? list.itemAtIndex(Math.min(list.gap, list.count - 1)) : null

                parent: list.contentItem
                visible: under !== null
                z: 3
                x: Theme.spacing * 2
                y: under ? (list.gap < list.count ? under.y : under.y + under.height) - height / 2 : 0
                width: list.width - Theme.spacing * 4
                height: 3
                radius: height / 2
                color: Theme.accent
            }

            // The song being dragged, beside the pointer.
            Rectangle {
                parent: list
                visible: reorder.active && QueueModel.dragRow >= 0
                z: 4
                x: Math.max(0, Math.min(list.width - width, list.pointer().x + Theme.spacing * 2))
                y: Math.max(0, Math.min(list.height - height, list.pointer().y - height / 2))
                width: Math.min(carried.implicitWidth, list.width / 2)
                height: Theme.baseSize * 2.4
                radius: Theme.radius
                color: Theme.surfaceRaised
                border.width: 1
                border.color: Theme.accent

                Label {
                    textFormat: Text.PlainText
                    id: carried

                    anchors.fill: parent
                    leftPadding: Theme.spacing * 1.5
                    rightPadding: Theme.spacing * 1.5
                    text: list.dragTitle
                    color: Theme.text
                    elide: Text.ElideRight
                    verticalAlignment: Text.AlignVCenter
                }
            }

            // Keep the track that is playing in view as the queue moves on.
            Connections {
                target: QueueModel

                function onCurrentRowChanged() {
                    list.showCurrent();
                }

                // The row menu's entries go by the row's number: it is put
                // away when the rows are no longer the ones it was opened
                // over. Songs added after its row change nothing.
                function onModelReset() {
                    page.rowMenuMade?.close();
                }

                // The rows changed places under a drag: the gap the
                // pointer is over has another number now.
                function onRowsMoved() {
                    page.rowMenuMade?.close();
                    Qt.callLater(list.aim);
                }

                function onRowsInserted(parent, first, last) {
                    if (page.rowMenuMade && first <= page.rowMenuMade.row)
                        page.rowMenuMade.close();
                    Qt.callLater(list.aim);
                }

                function onRowsRemoved() {
                    page.rowMenuMade?.close();
                    Qt.callLater(list.aim);
                }
            }

            Label {
                textFormat: Text.PlainText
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

    // The menu of a song's row, made the first time one is asked for: it is
    // over a megabyte, and there is one for each of the pages with songs.
    property TrackMenu rowMenuMade: null

    Component {
        id: rowMenuComponent

        TrackMenu {
            queued: true
            currentRow: QueueModel.currentRow
            rows: QueueModel.length
            onPlayRequested: row => QueueModel.play(row)
            onMoveRequested: (row, to) => QueueModel.moveRow(row, to)
            onRemoveRequested: row => QueueModel.remove(row)
            onRadioRequested: row => QueueModel.startRadio(row)
            onPageRequested: (kind, id) => page.pageRequested(kind, id)
            onSaveRequested: row => QueueModel.saveRow(row)
            onNewPlaylistRequested: trackId => page.newPlaylistRequested(trackId)
            onOfflineAddRequested: (row, trackId, playlistId) => QueueModel.addRowToOffline(row, trackId, playlistId)
            onNewOfflinePlaylistRequested: (row, trackId) => page.offlinePlaylistRequested("queue", row, trackId, "")
        }
    }

    function rowMenu() {
        if (!page.rowMenuMade)
            page.rowMenuMade = rowMenuComponent.createObject(page);
        return page.rowMenuMade;
    }
}
