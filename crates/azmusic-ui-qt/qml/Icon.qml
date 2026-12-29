// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// One icon, drawn from its outline so that it needs no icon font or image
// file and takes any colour of the theme. It comes in the two sizes of
// `Sizes`, or as large as it is told (`side`, never `scale`), and sits in
// the middle of whatever room it is given.
import QtQuick
import QtQuick.Shapes
import io.github.azalea224.azmusic

Item {
    id: icon

    // Which one: a name from `Icons`.
    property string glyph: ""
    property color ink: Theme.text
    // Whether it is the smaller of the two.
    property bool small: false

    property int side: icon.small ? Sizes.iconSmall : Sizes.icon
    // How wide its lines are, in pixels of the window.
    property real weight: icon.small ? 1.5 : 1.75
    readonly property bool solid: Icons.solids[icon.glyph] !== undefined
    readonly property string path: (icon.solid ? Icons.solids[icon.glyph] : Icons.outlines[icon.glyph]) ?? ""

    implicitWidth: icon.side
    implicitHeight: icon.side

    // A name nothing goes by draws nothing, which is easily overlooked.
    onPathChanged: {
        if (icon.path.length === 0 && icon.glyph.length > 0)
            console.warn("there is no icon called", icon.glyph);
    }

    // Centred on a whole pixel, and drawn from its top left corner out: a
    // line that starts between two pixels is blurred.
    Loader {
        x: Math.round((icon.width - icon.side) / 2)
        y: Math.round((icon.height - icon.side) / 2)
        sourceComponent: GraphicsInfo.api === GraphicsInfo.Software ? painted : outline
    }

    Component {
        id: outline

        Shape {
            // From its top left corner out: see above.
            width: 24
            height: 24
            scale: icon.side / 24
            transformOrigin: Item.TopLeft
            preferredRendererType: Shape.CurveRenderer

            ShapePath {
                strokeColor: icon.solid ? "transparent" : icon.ink
                strokeWidth: icon.solid ? -1 : icon.weight * 24 / icon.side
                fillColor: icon.solid ? icon.ink : "transparent"
                capStyle: ShapePath.RoundCap
                joinStyle: ShapePath.RoundJoin

                PathSvg {
                    path: icon.path
                }
            }
        }
    }

    // The software renderer clips a shape to a list only while a part of it
    // is in sight, and draws the icons of a row that has just scrolled out
    // over whatever is beside the list. In a layer it is clipped, and on a
    // screen of another scale than 1 drawn too high or not at all (Qt 6.12).
    // So that renderer is given a picture.
    Component {
        id: painted

        Canvas {
            id: canvas

            width: icon.side
            height: icon.side

            readonly property var look: [icon.path, icon.ink, icon.weight, icon.side]

            onLookChanged: canvas.requestPaint()
            onPaint: {
                const context = canvas.getContext("2d");
                context.reset();
                context.scale(icon.side / 24, icon.side / 24);
                context.path = icon.path;
                if (icon.solid) {
                    context.fillStyle = icon.ink;
                    context.fill();
                } else {
                    context.strokeStyle = icon.ink;
                    context.lineWidth = icon.weight * 24 / icon.side;
                    context.lineCap = "round";
                    context.lineJoin = "round";
                    context.stroke();
                }
            }
        }
    }
}
