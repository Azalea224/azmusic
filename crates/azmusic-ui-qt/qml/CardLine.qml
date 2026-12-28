// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// A line of a list with cards on it, side by side: albums, artists,
// playlists or podcasts. The model hands the cards of a line over
// together (`cards`), as many as `grid` has columns.
//
// For the keyboard the line is what a song's row is: the list is one stop
// for Tab, Up and Down go from line to line, and Left and Right along
// this one. The keyboard itself is on a card, so that a screen reader
// says which.
import QtQuick
import io.github.azalea224.azmusic

FocusScope {
    id: line

    required property int index
    // The cards, as JSON text: see `cards_json` in items.rs.
    required property string cards

    // The columns of the page.
    required property CardGrid grid

    // Sent when the user picks a card: what `PageModel.open` takes.
    signal opened(string kind, string pageId)

    readonly property var items: line.cards.length > 0 ? JSON.parse(line.cards) : []
    // The card Tab comes to, if it comes to this line.
    readonly property int stop: Math.max(0, Math.min(line.grid.column, line.items.length - 1))
    readonly property bool current: line.ListView.isCurrentItem

    implicitHeight: line.grid.line

    // Puts the keyboard on the card it belongs on, wherever on the line
    // it has come to. A card taken away with the keyboard on it, as the
    // window is drawn narrower, hands it to the one that is there now.
    function settle() {
        const card = across.itemAt(line.stop);
        if (line.activeFocus && card && !card.activeFocus)
            card.forceActiveFocus(Qt.OtherFocusReason);
    }

    onActiveFocusChanged: line.settle()
    onStopChanged: line.settle()
    onItemsChanged: Qt.callLater(line.settle)

    // Up and Down are the list's own.
    Keys.onPressed: event => {
        const view = line.ListView.view;
        if (!view)
            return;
        const page = Math.max(1, Math.floor(view.height / line.height) - 1);
        if (event.key === Qt.Key_Left) {
            line.grid.column = Math.max(0, line.stop - 1);
        } else if (event.key === Qt.Key_Right) {
            line.grid.column = Math.max(0, Math.min(line.stop + 1, line.items.length - 1));
        } else if (event.key === Qt.Key_Home) {
            line.grid.column = 0;
            view.currentIndex = 0;
        } else if (event.key === Qt.Key_End) {
            line.grid.column = line.grid.columns - 1;
            view.currentIndex = view.count - 1;
        } else if (event.key === Qt.Key_PageUp) {
            view.currentIndex = Math.max(0, line.index - page);
        } else if (event.key === Qt.Key_PageDown) {
            view.currentIndex = Math.min(view.count - 1, line.index + page);
        } else {
            return;
        }
        event.accepted = true;
        view.positionViewAtIndex(view.currentIndex, ListView.Contain);
    }

    Row {
        x: line.grid.edge

        Repeater {
            id: across

            model: line.grid.slots

            CoverCard {
                id: card

                required property int index

                grid: line.grid
                item: line.items[card.index] ?? null
                clipped: line.grid.clips(line.y)
                reachable: line.current && card.index === line.stop
                onOpened: {
                    // Clicked, it is where the user comes back to.
                    line.grid.column = card.index;
                    line.ListView.view.currentIndex = line.index;
                    line.opened(card.item.kind, card.item.pageId);
                }
            }
        }
    }
}
