// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The icons of the player bar and the track lists, drawn from simple shapes
// so they need no icon font or image files and follow the theme's colours.
import QtQuick

Item {
    id: icon

    // One of "play", "pause", "next", "previous", "repeat", "repeat-one",
    // "shuffle", "queue", "volume", "more", "remove", "back", "sign-out"
    // (an arrow leaving a doorway), "heart" (an
    // outline), "heart-filled", "thumb-down" (an outline),
    // "thumb-down-filled", "mini" (a small window in the corner of a
    // large one), "window", "comments" (a speech bubble), "saved" (an
    // arrow down onto a line: kept on this computer), "saving" (three
    // dots over that line: on its way there) or "save-failed" (an
    // exclamation mark).
    property string glyph: "play"
    property color ink: "white"

    // Sized relative to the item so the icon scales with the font size.
    readonly property real side: Math.min(width, height) / 2

    Canvas {
        id: shape

        anchors.centerIn: parent
        width: icon.side
        height: icon.side
        visible: icon.glyph !== "pause"
        // Previous is next, mirrored.
        scale: icon.glyph === "previous" ? -1 : 1

        property color ink: icon.ink
        property string glyph: icon.glyph

        onInkChanged: requestPaint()
        onGlyphChanged: requestPaint()

        // A filled triangle through three points, given as fractions of
        // the icon's size.
        function triangle(context, ax, ay, bx, by, cx, cy) {
            context.beginPath();
            context.moveTo(width * ax, height * ay);
            context.lineTo(width * bx, height * by);
            context.lineTo(width * cx, height * cy);
            context.closePath();
            context.fill();
        }

        onPaint: {
            const context = getContext("2d");
            context.reset();
            context.fillStyle = shape.ink;
            context.strokeStyle = shape.ink;
            context.lineCap = "round";
            switch (shape.glyph) {
            case "play":
                shape.triangle(context, 0.2, 0, 1, 0.5, 0.2, 1);
                break;
            case "next":
            case "previous":
                // A triangle pointing at a bar.
                shape.triangle(context, 0, 0, 0.75, 0.5, 0, 1);
                context.fillRect(width * 0.8, 0, width * 0.2, height);
                break;
            case "queue":
                // Three lines of a list.
                for (const y of [0.1, 0.43, 0.76])
                    context.fillRect(0, height * y, width, height * 0.14);
                break;
            case "more":
                // Three dots.
                for (const x of [0.12, 0.5, 0.88]) {
                    context.beginPath();
                    context.arc(width * x, height / 2, width * 0.11, 0, Math.PI * 2);
                    context.fill();
                }
                break;
            case "remove":
                // A cross.
                context.lineWidth = width * 0.14;
                context.beginPath();
                context.moveTo(width * 0.15, height * 0.15);
                context.lineTo(width * 0.85, height * 0.85);
                context.moveTo(width * 0.85, height * 0.15);
                context.lineTo(width * 0.15, height * 0.85);
                context.stroke();
                break;
            case "repeat":
            case "repeat-one":
                // A loop with an arrow head on its top and bottom edges,
                // and a stroke inside it when one track repeats.
                context.lineWidth = width * 0.11;
                context.beginPath();
                context.roundedRect(width * 0.06, height * 0.24, width * 0.88, height * 0.52, height * 0.26, height * 0.26);
                context.stroke();
                shape.triangle(context, 0.52, 0.02, 0.8, 0.24, 0.52, 0.46);
                shape.triangle(context, 0.48, 0.54, 0.2, 0.76, 0.48, 0.98);
                if (shape.glyph === "repeat-one")
                    context.fillRect(width * 0.45, height * 0.38, width * 0.1, height * 0.24);
                break;
            case "shuffle":
                // Two lines that cross, each ending in an arrow head.
                context.lineWidth = width * 0.11;
                context.beginPath();
                context.moveTo(width * 0.04, height * 0.24);
                context.bezierCurveTo(width * 0.45, height * 0.24, width * 0.45, height * 0.76, width * 0.78, height * 0.76);
                context.moveTo(width * 0.04, height * 0.76);
                context.bezierCurveTo(width * 0.45, height * 0.76, width * 0.45, height * 0.24, width * 0.78, height * 0.24);
                context.stroke();
                shape.triangle(context, 0.74, 0.04, 1, 0.24, 0.74, 0.44);
                shape.triangle(context, 0.74, 0.56, 1, 0.76, 0.74, 0.96);
                break;
            case "sign-out":
                // A doorway, open to the right, and an arrow leaving it.
                context.lineWidth = width * 0.11;
                context.lineCap = "round";
                context.lineJoin = "round";
                context.beginPath();
                context.moveTo(width * 0.42, height * 0.08);
                context.lineTo(width * 0.08, height * 0.08);
                context.lineTo(width * 0.08, height * 0.92);
                context.lineTo(width * 0.42, height * 0.92);
                context.moveTo(width * 0.4, height / 2);
                context.lineTo(width * 0.94, height / 2);
                context.moveTo(width * 0.7, height * 0.26);
                context.lineTo(width * 0.94, height / 2);
                context.lineTo(width * 0.7, height * 0.74);
                context.stroke();
                break;
            case "back":
                // An arrow pointing left.
                context.lineWidth = width * 0.12;
                context.lineCap = "round";
                context.lineJoin = "round";
                context.beginPath();
                context.moveTo(width * 0.94, height / 2);
                context.lineTo(width * 0.08, height / 2);
                context.moveTo(width * 0.44, height * 0.14);
                context.lineTo(width * 0.08, height / 2);
                context.lineTo(width * 0.44, height * 0.86);
                context.stroke();
                break;
            case "heart":
            case "heart-filled":
                // Two lobes that meet in a point at the bottom.
                context.lineWidth = width * 0.11;
                context.lineJoin = "round";
                context.beginPath();
                context.moveTo(width * 0.5, height * 0.94);
                context.bezierCurveTo(width * -0.22, height * 0.5, width * 0.12, height * -0.08, width * 0.5, height * 0.28);
                context.bezierCurveTo(width * 0.88, height * -0.08, width * 1.22, height * 0.5, width * 0.5, height * 0.94);
                context.closePath();
                if (shape.glyph === "heart-filled")
                    context.fill();
                context.stroke();
                break;
            case "thumb-down":
            case "thumb-down-filled":
                // A fist with its thumb pointing down, and a cuff beside
                // it.
                context.lineWidth = width * 0.1;
                context.lineJoin = "round";
                context.beginPath();
                context.moveTo(width * 0.36, height * 0.06);
                context.lineTo(width * 0.36, height * 0.56);
                context.lineTo(width * 0.56, height * 0.95);
                context.lineTo(width * 0.7, height * 0.88);
                context.lineTo(width * 0.64, height * 0.62);
                context.lineTo(width * 0.95, height * 0.62);
                context.lineTo(width * 0.86, height * 0.06);
                context.closePath();
                if (shape.glyph === "thumb-down-filled")
                    context.fill();
                context.stroke();
                if (shape.glyph === "thumb-down-filled")
                    context.fillRect(width * 0.02, height * 0.01, width * 0.2, height * 0.58);
                else
                    context.strokeRect(width * 0.07, height * 0.06, width * 0.1, height * 0.48);
                break;
            case "mini":
                // The outline of a window with a small one in its corner.
                context.lineWidth = width * 0.1;
                context.lineJoin = "round";
                context.strokeRect(width * 0.05, height * 0.14, width * 0.9, height * 0.72);
                context.fillRect(width * 0.48, height * 0.48, width * 0.36, height * 0.27);
                break;
            case "window":
                // The outline of a window with its title bar.
                context.lineWidth = width * 0.1;
                context.lineJoin = "round";
                context.strokeRect(width * 0.05, height * 0.14, width * 0.9, height * 0.72);
                context.fillRect(width * 0.05, height * 0.14, width * 0.9, height * 0.22);
                break;
            case "comments":
                // A speech bubble: a rounded box with a tail at its
                // lower left, and two lines of writing in it.
                context.lineWidth = width * 0.1;
                context.lineJoin = "round";
                context.beginPath();
                context.roundedRect(width * 0.05, height * 0.08, width * 0.9, height * 0.64, height * 0.14, height * 0.14);
                context.stroke();
                shape.triangle(context, 0.2, 0.7, 0.2, 0.98, 0.48, 0.7);
                context.fillRect(width * 0.26, height * 0.28, width * 0.48, height * 0.08);
                context.fillRect(width * 0.26, height * 0.46, width * 0.32, height * 0.08);
                break;
            case "saved":
                // An arrow pointing down at a line under it.
                context.fillRect(width * 0.4, 0, width * 0.2, height * 0.42);
                shape.triangle(context, 0.12, 0.34, 0.88, 0.34, 0.5, 0.76);
                context.fillRect(width * 0.06, height * 0.86, width * 0.88, height * 0.14);
                break;
            case "saving":
                // Three dots over the same line.
                for (const x of [0.16, 0.5, 0.84]) {
                    context.beginPath();
                    context.arc(width * x, height * 0.42, width * 0.11, 0, Math.PI * 2);
                    context.fill();
                }
                context.fillRect(width * 0.06, height * 0.86, width * 0.88, height * 0.14);
                break;
            case "save-failed":
                // An exclamation mark.
                context.fillRect(width * 0.41, 0, width * 0.18, height * 0.62);
                context.beginPath();
                context.arc(width * 0.5, height * 0.88, width * 0.12, 0, Math.PI * 2);
                context.fill();
                break;
            case "volume":
                // A loudspeaker and one sound wave.
                context.fillRect(0, height * 0.33, width * 0.26, height * 0.34);
                shape.triangle(context, 0.2, 0.5, 0.58, 0.06, 0.58, 0.94);
                context.lineWidth = width * 0.1;
                context.beginPath();
                context.arc(width * 0.58, height / 2, width * 0.3, -Math.PI / 4, Math.PI / 4);
                context.stroke();
                break;
            }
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
