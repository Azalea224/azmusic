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
