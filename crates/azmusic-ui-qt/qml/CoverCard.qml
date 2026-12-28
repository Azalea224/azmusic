// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// An album, an artist, a playlist or a podcast as a card: its picture, its
// name, and a line about it. An artist's picture is round.
//
// It is pressed with the mouse or with Enter. It is no button to Qt, so
// that Space is play and pause here as on every row of a list: see
// Shortcuts.qml.
import QtQuick
import QtQuick.Controls.Basic
import io.github.azalea224.azmusic

Control {
    id: card

    // What the card is of, as `cards_json` in items.rs writes it, or null
    // for a place on the line with nothing in it.
    property var item: null
    required property CardGrid grid
    // Whether an icon is kept inside the list: see `CardGrid.clips`.
    property bool clipped: true
    // Whether this is the one card of the list Tab comes to.
    property bool reachable: false

    signal opened

    // A click does not give a card the keyboard, so one that has it was
    // gone to with keys.
    readonly property bool keyboardLed: true
    readonly property bool round: card.item?.kind === "artist"
    // What is behind the picture, which its corners are rounded with.
    readonly property color ground: press.pressed || card.hovered || card.activeFocus ? Theme.surface : Theme.background

    visible: card.item !== null
    width: card.grid.cell
    height: card.grid.line
    padding: card.grid.pad
    hoverEnabled: true
    focusPolicy: card.reachable || card.activeFocus ? Qt.TabFocus : Qt.NoFocus
    Keys.onReturnPressed: card.opened()
    Keys.onEnterPressed: card.opened()

    Accessible.role: Accessible.Button
    Accessible.name: !card.item ? "" : card.item.says.length > 0 ? qsTr("%1, %2").arg(card.item.title).arg(card.item.says) : card.item.title
    Accessible.focusable: true
    Accessible.focused: card.activeFocus
    Accessible.onPressAction: card.opened()

    // A name cut short can be read in full by resting on it, or by going
    // to it with the keyboard.
    readonly property bool explained: card.visible && (card.hovered || card.activeFocus) && (title.truncated || about.truncated)
    onExplainedChanged: {
        if (card.explained)
            card.grid.explain(card, about.text.length > 0 ? title.text + "\n" + about.text : title.text);
        else
            card.grid.explained(card);
    }
    Component.onDestruction: card.grid?.explained(card)

    TapHandler {
        id: press

        onTapped: card.opened()
    }

    background: Rectangle {
        radius: Theme.radius
        color: card.ground
        border.width: card.activeFocus ? 2 : 0
        border.color: Theme.text
    }

    contentItem: Item {
        CoverArt {
            id: art

            width: card.grid.cover
            height: card.grid.cover
            radius: card.round ? width / 2 : Theme.radius
            ground: card.ground
            read: card.grid.read
            source: card.item?.art ?? ""
            glyph: card.clipped ? Icons.ofItem(card.item?.kind ?? "") : ""
        }

        Label {
            id: title

            anchors.top: art.bottom
            anchors.topMargin: Theme.spacing
            width: art.width
            height: card.grid.title
            textFormat: Text.PlainText
            text: card.item?.title ?? ""
            color: Theme.text
            elide: Text.ElideRight
            verticalAlignment: Text.AlignVCenter
            // A name in a right-to-left script stays under its picture.
            horizontalAlignment: card.round ? Text.AlignHCenter : Text.AlignLeft
        }

        Label {
            id: about

            anchors.top: title.bottom
            width: art.width
            height: card.grid.words
            textFormat: Text.PlainText
            text: card.item?.line ?? ""
            color: Theme.textMuted
            elide: Text.ElideRight
            verticalAlignment: Text.AlignVCenter
            horizontalAlignment: card.round ? Text.AlignHCenter : Text.AlignLeft
            font.pixelSize: Sizes.small
        }
    }
}
