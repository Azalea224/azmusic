// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Where the user is in a list, for a model that keeps it with a page they
// leave and gives it back when they return (`PageModel`, `SearchModel`).
// Put it beside the list and point `view` at it.
//
// It goes by lines and not by how far the list is scrolled: with lines of
// several heights a list only estimates how long it is until it has made
// them all.
import QtQuick
import io.github.azalea224.azmusic

Item {
    id: place

    required property ListView view
    required property WheelScroll scroller
    // The model: it asks with `placeAsked`, is told with `notePlace` and
    // gives back with `placeFound`.
    required property QtObject model
    // The columns of a list with cards.
    property CardGrid grid: null

    // Where to go once the list is on show, if it was not when the model
    // said, as `notePlace` was told of it.
    property var waiting: null
    // Where the list was last put, until it holds other lines.
    property var last: null

    // Whether the list is at its very top, where a page starts.
    property bool atTop: true
    // Whether it was as its head grew. A list that is only just longer
    // than the view scrolls by itself then, to its end.
    property bool wasAtTop: false

    visible: false

    // Whether the list is still where it was put. Its lines may be of
    // another height since, as when the window is drawn wider.
    function unmoved() {
        if (!place.last)
            return false;
        const [line, past, keyboard, column] = place.last;
        const item = line >= 0 ? place.view.itemAtIndex(line) : null;
        return item !== null && Math.abs(item.y + past - place.view.contentY) < 1 && (keyboard < 0 || place.view.currentIndex === keyboard) && (!place.grid || place.grid.column === column);
    }

    // Tells the model what is at the top of the view, and what the
    // keyboard is on.
    function note() {
        const view = place.view;
        // Nobody has moved in a list that was not on show since.
        const known = place.waiting ?? (place.unmoved() ? place.last : null);
        if (known) {
            place.model.notePlace(...known);
            return;
        }
        let line = -1;
        let past = view.contentY - view.originY;
        let keyboard = view.currentIndex;
        // At the very top it is the page's beginning that is kept, not
        // its first line: the head of a page may be of another height
        // when it is gone back to.
        if (past > 1) {
            // The first line in sight. A heading is no part of the line
            // under it, so it may take a few looks down.
            for (let y = 0; y < view.height && line < 0; y += Theme.spacing)
                line = view.indexAt(view.width / 2, view.contentY + y);
            const item = line >= 0 ? view.itemAtIndex(line) : null;
            if (item)
                past = view.contentY - item.y;
            else
                line = -1;
        } else {
            past = 0;
        }
        // Scrolled away from, the row the keyboard was on would take the
        // view back to it. What is in sight is where the user is.
        const row = view.currentItem;
        if (line >= 0 && (!row || row.y + row.height <= view.contentY || row.y >= view.contentY + view.height))
            keyboard = line;
        place.model.notePlace(line, past, keyboard, place.grid ? place.grid.column : 0);
    }

    // Goes to a place.
    function go(to) {
        const view = place.view;
        if (!view.visible || view.height <= 0) {
            place.waiting = to;
            return;
        }
        place.waiting = null;
        place.last = to;
        const [line, past, keyboard, column] = to;
        place.scroller.glide.stop();
        if (place.grid)
            place.grid.column = column;
        // This moves the list to show that line, so it comes first.
        if (keyboard >= 0)
            view.currentIndex = keyboard;
        place.put(line, past);
        // And once more when what follows the width of the window, as the
        // height of a line does, has followed it.
        Qt.callLater(place.putAgain);
    }

    function put(line, past) {
        const view = place.view;
        place.wasAtTop = false;
        view.cancelFlick();
        if (line < 0) {
            view.positionViewAtBeginning();
            if (past > 0)
                view.contentY = place.scroller.clamped(view.originY + past);
            return;
        }
        view.positionViewAtIndex(line, ListView.Beginning);
        const item = view.itemAtIndex(line);
        if (item)
            view.contentY = place.scroller.clamped(item.y + past);
    }

    function toTop() {
        if (place.wasAtTop && !place.scroller.glide.running)
            place.view.positionViewAtBeginning();
        place.wasAtTop = false;
    }

    function putAgain() {
        if (!place.last)
            return;
        place.view.forceLayout();
        place.put(place.last[0], place.last[1]);
    }

    Connections {
        target: place.model

        function onPlaceAsked() {
            place.note();
        }

        function onPlaceFound(line, past, keyboard, column) {
            place.go([line, past, keyboard, column]);
        }

        // Another page's, or another search's.
        function onModelReset() {
            place.waiting = null;
            place.last = null;
        }

        function onRowsInserted() {
            place.last = null;
        }

        function onRowsRemoved() {
            place.last = null;
        }
    }

    Connections {
        target: place.view

        function onContentYChanged() {
            place.atTop = place.view.contentY - place.view.originY < 1;
        }

        // The head of a page grows upwards, as when the page comes and
        // there is something to do with it: at the top the list goes
        // along, or the name of the page would be cut off.
        function onOriginYChanged() {
            if (!place.atTop)
                return;
            place.wasAtTop = true;
            Qt.callLater(place.toTop);
        }

        function onVisibleChanged() {
            if (place.waiting)
                place.go(place.waiting);
        }

        function onHeightChanged() {
            if (place.waiting)
                place.go(place.waiting);
        }
    }
}
