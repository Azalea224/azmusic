// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The play, pause, next and previous icons, drawn from simple shapes so
// they need no icon font or image files and follow the theme's colours.

import QtQuick

Item {
    id: icon

    // One of "play", "pause", "next" or "previous".
    property string glyph: "play"
    property color ink: "white"

    // Sized relative to the item so the icon scales with the font size.
    readonly property real side: Math.min(width, height) / 2

    // Play is a triangle. Next is a triangle pointing at a bar, and
    // previous is the same drawing mirrored.
    Canvas {
        id: shape

        anchors.centerIn: parent
        width: icon.side
        height: icon.side
        visible: icon.glyph !== "pause"
        scale: icon.glyph === "previous" ? -1 : 1

        property color ink: icon.ink
        property string glyph: icon.glyph

        onInkChanged: requestPaint()
        onGlyphChanged: requestPaint()
        onPaint: {
            const context = getContext("2d");
            context.reset();
            context.fillStyle = shape.ink;
            context.beginPath();
            if (shape.glyph === "play") {
                context.moveTo(width * 0.2, 0);
                context.lineTo(width, height / 2);
                context.lineTo(width * 0.2, height);
            } else {
                context.moveTo(0, 0);
                context.lineTo(width * 0.75, height / 2);
                context.lineTo(0, height);
            }
            context.closePath();
            context.fill();
            if (shape.glyph !== "play")
                context.fillRect(width * 0.8, 0, width * 0.2, height);
        }
    }

    // Pause is two bars.
    Row {
        anchors.centerIn: parent
        visible: icon.glyph === "pause"
        spacing: icon.side * 0.28

        Rectangle {
            width: icon.side * 0.28
            height: icon.side
            color: icon.ink
        }

        Rectangle {
            width: icon.side * 0.28
            height: icon.side
            color: icon.ink
        }
    }
}
