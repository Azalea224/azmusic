// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The menu at the end of the player bar: what is wanted now and then, and
// what the bar has no room for. It only says what was picked, but for the
// dislike, which goes straight to `Account`.
//
// An entry that is not shown is switched off as well: the arrow keys pass
// over an entry that is off, and would stop on one that is only out of
// sight.
import QtQuick
import QtQuick.Controls.Basic
import io.github.azalea224.azmusic

ThemedMenu {
    id: menu

    // The speed as it is written, and whether what plays has only the one.
    property string speed: ""
    property bool speedFixed: false
    // Whether the comments are on show.
    property bool commentsOpen: false
    // Whether a sleep timer is there, and how it stands.
    property bool timerThere: false
    property string timerNote: ""
    // Whether plugins show something the bar had no room for.
    property bool guestsThere: false
    // Whether the volume is here, the bar having no room for it.
    property bool volumeThere: false
    // Whether the track that is playing can be rated.
    property bool canRate: false

    signal speedRequested
    signal commentsRequested
    signal miniRequested
    signal timerRequested
    signal guestsRequested
    signal volumeRequested

    // Opens it, on its first entry when it was asked for with the
    // keyboard.
    function openFor(byKey) {
        menu.byKey = byKey;
        menu.open();
        if (byKey)
            menu.markFirst();
    }

    // The song the menu was opened on, and how it was rated: another one
    // may be playing by the time an entry is pressed.
    property string trackId: ""
    property bool disliked: false

    onAboutToShow: {
        menu.trackId = Player.trackId;
        menu.disliked = Player.disliked;
    }

    width: Theme.baseSize * 21
    // A press on the button is the button's to answer.
    closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutsideParent

    // The first menu closes as this is picked; the speeds open where it
    // was. Which of the two reasons it is said that there is only one.
    ThemedMenuItem {
        glyph: "speed"
        text: qsTr("Speed")
        note: !menu.speedFixed ? menu.speed : Player.live ? qsTr("Normal only: it is live") : qsTr("Normal only: service's player")
        enabled: !menu.speedFixed
        onTriggered: menu.speedRequested()
    }

    // What listeners wrote under the track that is playing. Not there for
    // a service that has no comments.
    ThemedMenuItem {
        readonly property bool there: CommentsModel.available && (Player.hasTrack || menu.commentsOpen)

        visible: there
        enabled: there
        glyph: "comments"
        text: qsTr("Comments")
        chosen: menu.commentsOpen
        Accessible.checkable: true
        Accessible.checked: menu.commentsOpen
        onTriggered: menu.commentsRequested()
    }

    ThemedMenuItem {
        glyph: "mini"
        text: qsTr("Mini player")
        note: qsTr("Ctrl+M")
        onTriggered: menu.miniRequested()
    }

    ThemedMenuItem {
        visible: menu.timerThere
        enabled: menu.timerThere
        glyph: "timer"
        text: qsTr("Sleep timer\u2026")
        note: menu.timerNote
        onTriggered: menu.timerRequested()
    }

    ThemedMenuItem {
        visible: menu.guestsThere
        enabled: menu.guestsThere
        glyph: "puzzle"
        text: qsTr("From plugins\u2026")
        onTriggered: menu.guestsRequested()
    }

    ThemedMenuItem {
        visible: menu.volumeThere
        enabled: menu.volumeThere
        glyph: Player.volumePercent === 0 ? "volume-off" : "volume"
        text: qsTr("Volume\u2026")
        note: qsTr("%1%").arg(Player.volumePercent)
        onTriggered: menu.volumeRequested()
    }

    MenuSeparator {
        visible: menu.canRate
        height: visible ? implicitHeight : 0
        padding: Theme.spacing / 2

        contentItem: Rectangle {
            implicitHeight: 1
            color: Theme.border
        }
    }

    ThemedMenuItem {
        visible: menu.canRate
        enabled: menu.canRate
        glyph: menu.disliked ? "thumb-down-filled" : "thumb-down"
        text: menu.disliked ? qsTr("Remove dislike") : qsTr("Dislike")
        onTriggered: Account.dislike(menu.trackId, !menu.disliked)
    }
}
