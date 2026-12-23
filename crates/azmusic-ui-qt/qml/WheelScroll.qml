// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Scrolls a list the way browsers do. Put it inside the list and point
// `view` at it.
//
// A mouse wheel moves the list a fixed distance for each notch, eased over
// a moment. Left to itself Qt Quick treats a notch as a small flick, which
// moves a list less than one row.
//
// A touchpad moves the list with the fingers, further than they travel,
// and the list glides on when they lift (how far is the list's own
// `flickDeceleration`). Left to itself Qt Quick moves one pixel for each
// unit the desktop reports and stops dead, which is several times slower
// than other applications.
//
// The two are told apart by the scroll phase, not by whether the event
// carries a distance in pixels: under Wayland a wheel notch carries one
// too (about 15), and reading it as finger travel makes the wheel crawl.
//
// To see what arrives, run with QT_LOGGING_RULES="azmusic.wheel.debug=true".
import QtQuick
import io.github.azalea224.azmusic

WheelHandler {
    id: wheel

    // The list to scroll.
    required property Flickable view

    // How far one notch of a mouse wheel moves the list.
    property real notch: Theme.baseSize * 10

    // How much further than the fingers a touchpad moves the list.
    property real touchpadGain: 2.5

    // Where the list is heading while a notch is being eased.
    property real goal: 0

    // The last few touchpad movements, as [time in ms, distance], for
    // working out how fast the list was going when the fingers lifted.
    property var recent: []

    // The furthest the list can be scrolled each way.
    readonly property real top: view.originY - view.topMargin
    readonly property real bottom: Math.max(top, view.originY + view.contentHeight + view.bottomMargin - view.height)

    property NumberAnimation glide: NumberAnimation {
        target: wheel.view
        property: "contentY"
        to: wheel.goal
        duration: 160
        easing.type: Easing.OutCubic
    }

    property LoggingCategory log: LoggingCategory {
        name: "azmusic.wheel"
        defaultLogLevel: LoggingCategory.Warning
    }

    function clamped(y) {
        return Math.max(wheel.top, Math.min(wheel.bottom, y));
    }

    // What has the keyboard. When Tab or an arrow key takes it to
    // something in the list that is out of sight, the list moves just far
    // enough to show it, as a page in a browser does.
    readonly property Item focused: wheel.view.Window.activeFocusItem

    // A moment later: a row made for the occasion is not yet in its
    // place when the keyboard reaches it.
    onFocusedChanged: {
        Qt.callLater(wheel.reveal);
        wheel.placed.restart();
        Qt.callLater(wheel.handOn);
    }

    // And once more a little after that, for a control built this
    // instant and given the keyboard its forerunner had: its layout has
    // yet to put it in its place.
    property Timer placed: Timer {
        interval: 60
        onTriggered: wheel.reveal()
    }

    // The view, when it is a list of rows; and the row the arrow keys
    // are on, and how many rows there are.
    readonly property ListView list: wheel.view as ListView
    readonly property Item row: wheel.list ? wheel.list.currentItem : null
    readonly property int rows: wheel.list ? wheel.list.count : 0

    onRowChanged: Qt.callLater(wheel.handOn)
    onRowsChanged: Qt.callLater(wheel.handOn)

    // Page Up, Page Down, Home and End for a page that is not a list of
    // rows, whose view hands its key presses here: such a page can end in
    // words with no control among them for Tab to bring into sight.
    function key(event) {
        let to = wheel.view.contentY;
        if (event.key === Qt.Key_PageDown)
            to += wheel.view.height * 0.9;
        else if (event.key === Qt.Key_PageUp)
            to -= wheel.view.height * 0.9;
        else if (event.key === Qt.Key_Home)
            to = wheel.top;
        else if (event.key === Qt.Key_End)
            to = wheel.bottom;
        else
            return;
        event.accepted = true;
        glide.stop();
        wheel.view.cancelFlick();
        wheel.view.contentY = wheel.clamped(to);
    }

    // Gives the keyboard to the list: to the row the arrow keys are on,
    // or to the list itself, to hand on when it has a row.
    function takeKeyboard() {
        const list = wheel.list;
        if (!list)
            return;
        if (list.currentItem) {
            list.currentItem.forceActiveFocus(Qt.TabFocusReason);
            return;
        }
        list.forceActiveFocus(Qt.TabFocusReason);
        // A list passes the keyboard to whatever in it had it last, which
        // may be a button of its heading that is not shown on this page.
        const got = list.Window.activeFocusItem;
        if (got && got !== list && !got.visible)
            got.focus = false;
    }

    // Keeps a list that has rows on one of them, and the keyboard on
    // that row. A list filled anew keeps the number of the row it was
    // on, which it may no longer have, and one filled for the first time
    // is on none; Tab then passes the whole list by. And a list holds the
    // keyboard itself only while it has no row to hold it: a page opened
    // with Enter is given the keyboard before the service has said what
    // is on it.
    function handOn() {
        const list = wheel.list;
        if (!list)
            return;
        if (list.count > 0 && !list.currentItem) {
            list.currentIndex = -1;
            list.currentIndex = 0;
        }
        if (list.currentItem && wheel.focused === list && list.visible)
            list.currentItem.forceActiveFocus(Qt.TabFocusReason);
    }

    function reveal() {
        const item = wheel.focused;
        if (!item || !wheel.view.visible)
            return;
        let inside = false;
        for (let up = item.parent; up && !inside; up = up.parent)
            inside = up === wheel.view.contentItem;
        if (!inside)
            return;
        const margin = Theme.spacing;
        const at = item.mapToItem(wheel.view.contentItem, 0, 0);
        const y = at.y;
        // Not put in its place yet: `placed` comes back for it. The
        // first row of a list does belong in that corner.
        if (!wheel.list && at.x === 0 && at.y === 0)
            return;
        let to = wheel.view.contentY;
        if (y - margin < to)
            to = y - margin;
        else if (y + item.height + margin > to + wheel.view.height)
            to = y + item.height + margin - wheel.view.height;
        else
            return;
        glide.stop();
        wheel.view.cancelFlick();
        wheel.view.contentY = wheel.clamped(to);
    }

    // A mouse wheel: `notches` is 1 for one notch away from the user.
    function turn(notches) {
        view.cancelFlick();
        // Notches that arrive while the list is still moving add up.
        const from = glide.running ? wheel.goal : view.contentY;
        wheel.goal = wheel.clamped(from - notches * wheel.notch);
        glide.restart();
    }

    // Fingers on a touchpad: `distance` is how far they moved, in the
    // desktop's units, since the last event.
    function drag(distance) {
        const moved = distance * wheel.touchpadGain;
        const now = Date.now();
        // Fingers back on the pad stop a glide from the swipe before.
        glide.stop();
        view.cancelFlick();
        const kept = wheel.recent.filter(sample => now - sample[0] < 120);
        kept.push([now, moved]);
        wheel.recent = kept;
        view.contentY = wheel.clamped(view.contentY - moved);
    }

    // The fingers lifted: carry on at the speed the list was moving.
    function release() {
        const now = Date.now();
        const samples = wheel.recent.filter(sample => now - sample[0] < 120);
        wheel.recent = [];
        if (samples.length < 2)
            return;
        const span = Math.max(16, now - samples[0][0]);
        const speed = samples.reduce((sum, sample) => sum + sample[1], 0) / span * 1000;
        // A slow, deliberate stop stays where it was put.
        if (Math.abs(speed) > 250)
            view.flick(0, speed);
    }

    target: null
    orientation: Qt.Vertical
    acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad

    onWheel: event => {
        console.debug(wheel.log, "phase", event.phase, "angle", event.angleDelta.y, "pixel", event.pixelDelta.y);
        switch (event.phase) {
        case Qt.NoScrollPhase:
            if (event.angleDelta.y !== 0)
                wheel.turn(event.angleDelta.y / 120);
            break;
        case Qt.ScrollBegin:
            // Not every desktop sends this, so nothing depends on it.
            break;
        case Qt.ScrollEnd:
            wheel.release();
            break;
        default:
            // An update. A touchpad that gives no distance in pixels
            // gives an angle, eight to the pixel.
            wheel.drag(event.pixelDelta.y !== 0 ? event.pixelDelta.y : event.angleDelta.y / 8);
        }
    }
}
