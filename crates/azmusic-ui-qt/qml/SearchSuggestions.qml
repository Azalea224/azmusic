// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The searches the service offers while one is typed, hung under the
// search field.
//
// The keyboard never leaves the field. The field forwards its keys here
// (`Keys.forwardTo`), and Down and Up move a mark through the rows: Enter
// on a marked row picks it, Enter with none marked is the field's own, and
// Escape puts the list away. This item is always there and has no size,
// since keys are only forwarded to an item that is visible; what comes and
// goes is the panel, which hangs from the field itself.

import QtQuick
import QtQuick.Controls.Basic
import io.github.azalea224.azmusic

Item {
    id: list

    // The field the list belongs to.
    required property TextField input

    // Sent when a row is picked, with the search it stands for.
    signal chosen(string query)

    // Whether the user is after suggestions: typing says so; Escape, a
    // search and leaving the field say otherwise.
    property bool wanted: false

    // Whether the list was put away with Escape and nothing has happened
    // since: only then does Down bring it back. After a search Down is
    // the way from the field to what was found.
    property bool putAway: false

    // The row the mark is on, or -1 while it is on none and Enter means
    // what was typed.
    property int current: -1

    // What the service offered for exactly the text the field holds now.
    // An answer for any other text is not shown, however late it comes.
    readonly property var rows: Suggestions.prefix === list.input.text ? list.parse(Suggestions.rows) : []

    readonly property bool open: list.wanted && list.input.activeFocus && list.rows.length > 0

    onRowsChanged: list.current = -1

    function parse(text) {
        try {
            const rows = JSON.parse(text);
            return Array.isArray(rows) ? rows : [];
        } catch (error) {
            return [];
        }
    }

    function close() {
        pause.stop();
        list.wanted = false;
        list.putAway = false;
        list.current = -1;
    }

    function choose(row) {
        const query = list.rows[row].query;
        list.close();
        list.chosen(query);
    }

    // Down from the last row and Up from the first lead back to what was
    // typed, and on round from there.
    function move(by) {
        const places = list.rows.length + 1;
        list.current = (list.current + 1 + by + places) % places - 1;
    }

    // Whether a key is one the list would use now. The field answers a
    // shortcut's claim to the key with this, so that no shortcut of the
    // window takes Escape, say, from under an open list.
    function wants(event) {
        if (!list.open || (event.modifiers !== Qt.NoModifier && event.modifiers !== Qt.KeypadModifier))
            return false;
        switch (event.key) {
        case Qt.Key_Down:
        case Qt.Key_Up:
        case Qt.Key_Escape:
            return true;
        case Qt.Key_Return:
        case Qt.Key_Enter:
            return list.current >= 0;
        }
        return false;
    }

    Keys.onPressed: event => {
        if (list.wants(event)) {
            if (event.key === Qt.Key_Escape) {
                list.close();
                list.putAway = true;
            }
            else if (event.key === Qt.Key_Down || event.key === Qt.Key_Up)
                list.move(event.key === Qt.Key_Down ? 1 : -1);
            else
                list.choose(list.current);
            event.accepted = true;
        } else if (list.putAway && !list.open && event.key === Qt.Key_Down && event.modifiers === Qt.NoModifier && list.input.text.trim().length > 0) {
            // Down brings back a list that was put away, asking afresh if
            // the text has changed since.
            list.putAway = false;
            list.wanted = true;
            if (Suggestions.prefix !== list.input.text)
                pause.restart();
            event.accepted = true;
        }
    }

    // Ask a little after the last key, so that a word typed in one go is
    // one request and not one for each letter.
    Timer {
        id: pause

        interval: 200
        onTriggered: Suggestions.ask(list.input.text)
    }

    Connections {
        target: list.input

        function onTextEdited() {
            list.putAway = false;
            list.wanted = true;
            list.current = -1;
            pause.restart();
        }

        // A search was run for what was typed.
        function onAccepted() {
            list.close();
        }

        function onActiveFocusChanged() {
            if (!list.input.activeFocus)
                list.close();
        }
    }

    Popup {
        id: panel

        parent: list.input
        y: list.input.height + Theme.spacing / 2
        width: list.input.width
        padding: Theme.spacing / 2
        visible: list.open
        // The keyboard stays in the field.
        focus: false
        // A press anywhere but in the field and the list puts the list
        // away, and still does what it was meant to where it landed.
        closePolicy: Popup.CloseOnPressOutsideParent
        onClosed: {
            if (list.open)
                list.close();
        }

        background: Rectangle {
            radius: Theme.radius
            color: Theme.surfaceRaised
            border.width: 1
            border.color: Theme.border
        }

        contentItem: Column {
            id: column

            Accessible.role: Accessible.List
            Accessible.name: qsTr("Search suggestions")

            Repeater {
                model: list.rows

                ItemDelegate {
                    id: row

                    required property int index
                    required property var modelData

                    readonly property bool current: row.index === list.current
                    readonly property string shown: row.modelData.text ?? ""

                    width: column.width
                    implicitHeight: Theme.baseSize * 2.4
                    topPadding: 0
                    bottomPadding: 0
                    leftPadding: Theme.spacing * 2
                    rightPadding: Theme.spacing * 2
                    // A press must not take the keyboard from the field:
                    // the list would be gone before the click landed.
                    focusPolicy: Qt.NoFocus
                    Accessible.name: row.current ? qsTr("%1, chosen").arg(row.shown) : row.shown
                    onClicked: list.choose(row.index)

                    // The text in pieces, side by side: what was typed is
                    // in bold, as the service marks it and its own web
                    // app shows it. Each piece is
                    // plain text whatever it holds.
                    contentItem: Item {
                        clip: true

                        Row {
                            anchors.verticalCenter: parent.verticalCenter

                            Repeater {
                                model: row.modelData.parts ?? []

                                Label {
                                    id: piece

                                    required property var modelData

                                    text: piece.modelData.text ?? ""
                                    textFormat: Text.PlainText
                                    color: Theme.text
                                    font.bold: piece.modelData.typed ?? false
                                }
                            }
                        }
                    }

                    background: Rectangle {
                        radius: Theme.radius / 2
                        color: row.current || row.hovered || row.down ? Theme.border : "transparent"

                        // The mark: the row Enter would pick. The mouse
                        // resting on a row does not move it.
                        Rectangle {
                            visible: row.current
                            anchors.verticalCenter: parent.verticalCenter
                            width: 3
                            height: parent.height * 0.6
                            radius: width / 2
                            color: Theme.accent
                        }
                    }
                }
            }
        }
    }
}
