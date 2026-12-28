// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// One entry of a menu, in the theme's colours. An entry that is not
// `visible` takes no room.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

MenuItem {
    id: entry

    // An icon before the words, for a menu whose entries have them.
    property string glyph: ""
    // Whether this is the one in use, of a menu that chooses between its
    // entries: it is ticked, and heavier.
    property bool chosen: false
    // A few words at the end that are part of it: what it stands at, or
    // the keys that do the same.
    property string note: ""
    // A few words at the end, where something is the matter with it.
    property string trouble: ""

    implicitHeight: Sizes.compact
    height: entry.visible ? entry.implicitHeight : 0
    leftPadding: Theme.spacing * 1.5
    rightPadding: Theme.spacing * 1.5

    contentItem: RowLayout {
        spacing: Theme.spacing * 1.5

        // Made only where there is one: most entries have words alone.
        Loader {
            active: entry.glyph.length > 0
            visible: active

            sourceComponent: Icon {
                small: true
                glyph: entry.glyph
                ink: entry.chosen ? Theme.text : Theme.textMuted
            }
        }

        Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            text: entry.text
            color: entry.enabled ? Theme.text : Theme.textMuted
            font.weight: entry.chosen ? Font.DemiBold : Font.Normal
            verticalAlignment: Text.AlignVCenter
            elide: Text.ElideRight
        }

        Label {
            textFormat: Text.PlainText
            visible: entry.note.length > 0
            text: entry.note
            color: Theme.textMuted
            font.pixelSize: Sizes.small
        }

        Label {
            textFormat: Text.PlainText
            visible: entry.trouble.length > 0
            text: entry.trouble
            color: Theme.danger
            font.pixelSize: Sizes.small
        }

        Loader {
            active: entry.chosen
            visible: active

            sourceComponent: Icon {
                small: true
                glyph: "check"
            }
        }
    }

    background: Rectangle {
        radius: Theme.radius / 2
        color: entry.highlighted ? Theme.border : "transparent"
    }
}
