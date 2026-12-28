// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// How the cards of a page stand side by side: how many fit, and how large
// each then is. One for all the lines of a list, so that they are in
// columns from the top of the page to its end. It draws nothing.
import QtQuick
import QtQuick.Controls.Basic
import io.github.azalea224.azmusic

Item {
    id: grid

    // The list the cards are in.
    required property ListView view
    // Which column the arrow keys are in. A line that is shorter has the
    // keyboard on its last card, and the next one in this column again.
    property int column: 0

    // The space inside a card's edge. The covers, and not the edges, are
    // in line with the page's title.
    readonly property real pad: Theme.spacing
    readonly property real edge: Theme.spacing * 3 - grid.pad
    readonly property real across: Math.max(0, grid.view.width - grid.edge * 2)

    // As many as fit with a cover this wide, and in a small window three
    // of smaller ones where there is room for those.
    readonly property real narrowest: Theme.baseSize * 11
    readonly property real smallest: Theme.baseSize * 7.5
    readonly property int columns: Math.max(1, grid.fit(grid.narrowest), Math.min(3, grid.fit(grid.smallest)))

    readonly property real cell: Math.floor(grid.across / grid.columns)
    readonly property real cover: Math.max(1, grid.cell - grid.pad * 2)
    // Every line is as tall as every other, whatever is on it: a list
    // then knows how long it is without having made them all.
    readonly property real title: Math.round(Theme.baseSize * 1.5)
    readonly property real words: Math.round(Sizes.small * 1.5)
    readonly property real line: grid.pad + grid.cover + Theme.spacing + grid.title + grid.words + grid.pad

    // How large the covers are read, which is the same at every width: a
    // picture that is read at the size it is drawn at is read again for
    // every pixel the window is drawn wider. A third over the narrowest
    // is about as wide as a cover gets.
    readonly property int read: Math.ceil(grid.narrowest * 1.35 * Math.max(1, Screen.devicePixelRatio))

    // Whether an icon on a cover on a line at `y` may be drawn. The
    // software renderer clips one to the list only while a part of it is
    // in sight, and draws it over whatever is beside the list when none
    // is, as on the last line of a page that is half in view (Qt 6.12).
    readonly property bool software: GraphicsInfo.api === GraphicsInfo.Software

    function clips(y) {
        if (!grid.software)
            return true;
        const middle = y + grid.pad + grid.cover / 2 - grid.view.contentY;
        return middle > -Sizes.icon && middle < grid.view.height + Sizes.icon;
    }

    // Says all of a name that a card has no room for, once the pointer or
    // the keyboard has been on it for a moment.
    function explain(card, words) {
        tip.parent = card;
        tip.text = words;
        tip.open();
    }

    function explained(card) {
        if (tip.parent === card)
            tip.close();
    }

    // Not the one Qt attaches, which takes a name with a tag in it for
    // markup.
    ToolTip {
        id: tip

        delay: 600

        contentItem: Label {
            textFormat: Text.PlainText
            text: tip.text
            color: Theme.text
            font.pixelSize: Sizes.small
        }

        background: Rectangle {
            radius: Theme.radius / 2
            color: Theme.surfaceRaised
            border.width: 1
            border.color: Theme.border
        }
    }

    // One entry for each column. With a number for a model a line would
    // make all its cards anew when there is room for one more.
    readonly property ListModel slots: ListModel {}

    function fit(cover) {
        return Math.floor(grid.across / (cover + grid.pad * 2));
    }

    function fill() {
        while (grid.slots.count < grid.columns)
            grid.slots.append({});
        if (grid.slots.count > grid.columns)
            grid.slots.remove(grid.columns, grid.slots.count - grid.columns);
    }

    visible: false
    onColumnsChanged: grid.fill()
    Component.onCompleted: grid.fill()
}
