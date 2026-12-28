// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// One icon, drawn from its outline so that it needs no icon font or image
// file and takes any colour of the theme. It comes in the two sizes of
// `Sizes`, and sits in the middle of whatever room it is given.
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

    readonly property int side: icon.small ? Sizes.iconSmall : Sizes.icon
    readonly property bool solid: Icons.solids[icon.glyph] !== undefined
    readonly property string path: (icon.solid ? Icons.solids[icon.glyph] : Icons.outlines[icon.glyph]) ?? ""

    implicitWidth: icon.side
    implicitHeight: icon.side

    // A name nothing goes by draws nothing, which is easily overlooked.
    onPathChanged: {
        if (icon.path.length === 0 && icon.glyph.length > 0)
            console.warn("there is no icon called", icon.glyph);
    }

    Shape {
        // Centred on a whole pixel, and drawn from its top left corner
        // out: a line that starts between two pixels is blurred.
        x: Math.round((icon.width - icon.side) / 2)
        y: Math.round((icon.height - icon.side) / 2)
        width: 24
        height: 24
        scale: icon.side / 24
        transformOrigin: Item.TopLeft
        preferredRendererType: Shape.CurveRenderer

        ShapePath {
            strokeColor: icon.solid ? "transparent" : icon.ink
            // In pixels of the window, whatever the size.
            strokeWidth: icon.solid ? -1 : (icon.small ? 1.5 : 1.75) * 24 / icon.side
            fillColor: icon.solid ? icon.ink : "transparent"
            capStyle: ShapePath.RoundCap
            joinStyle: ShapePath.RoundJoin

            PathSvg {
                path: icon.path
            }
        }
    }
}
