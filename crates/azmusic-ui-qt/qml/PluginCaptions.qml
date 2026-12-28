// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Lyrics as captions: the line being sung, floating over the foot of
// whatever page is on show, so that reading along does not mean leaving
// the page. The lyrics' own page has all of them.
//
// It takes no keyboard and holds no control: a press on it opens the
// lyrics' page, which the button in the player bar does too.

import QtQuick
import QtQuick.Controls.Basic
import io.github.azalea224.azmusic

Item {
    id: captions

    // The lines, and which of them is being sung (-1: none is picked out).
    property var words: []
    property int highlighted: -1
    // What the plugin says in words when there is no line to show: that
    // it is looking, that it found nothing, where the lyrics are from.
    property string note: ""
    // Whether the line comes with the one before and the one after.
    property bool scrolling: false
    // The widest the pill may be.
    property real room: 600

    // Asked for by a press.
    signal opened

    readonly property bool singing: captions.highlighted >= 0 && captions.highlighted < captions.words.length
    readonly property string line: captions.singing ? captions.words[captions.highlighted] : ""
    // A note is read once and then goes; a line stays until the next.
    property bool noteRead: false
    // Whether there is anything to float just now.
    readonly property bool wanted: captions.singing || (captions.note.length > 0 && !captions.noteRead)

    // The longest line, by which the scrolling pill is sized once for
    // the whole song, so that it does not change width at every line.
    readonly property string longest: {
        let found = "";
        for (const words of captions.words) {
            if (words.length > found.length)
                found = words;
        }
        return found;
    }

    // Never drawn: it measures that line as the pill would write it.
    Label {
        id: widest

        textFormat: Text.PlainText
        visible: false
        font.pixelSize: Theme.baseSize * 1.25
        font.weight: Font.DemiBold
        text: captions.longest
    }

    readonly property real rowHeight: Math.round(Theme.baseSize * 2.1)
    readonly property real inset: Theme.spacing * 2.5

    // Shows the note for a while from now.
    function renew() {
        captions.noteRead = false;
        noteTime.restart();
    }

    onNoteChanged: captions.renew()
    // A note shown again after the lines stop is new to the eye.
    onSingingChanged: {
        if (!captions.singing)
            captions.renew();
    }

    Timer {
        id: noteTime

        interval: 6000
        onTriggered: captions.noteRead = true
    }

    implicitWidth: pill.width
    implicitHeight: pill.height
    opacity: captions.wanted ? 1 : 0
    // Gone, it must not take a press meant for the page under it.
    enabled: captions.wanted

    Behavior on opacity {
        NumberAnimation {
            duration: 200
        }
    }

    Rectangle {
        id: pill

        readonly property bool rolling: captions.scrolling && captions.singing

        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        width: pill.rolling ? Math.min(captions.room, Math.max(Theme.baseSize * 16, widest.implicitWidth + captions.inset * 2 + Theme.spacing)) : Math.min(captions.room, single.implicitWidth + captions.inset * 2)
        height: pill.rolling ? captions.rowHeight * 3 + Theme.spacing * 2 : single.implicitHeight + Theme.spacing * 2
        radius: pill.rolling ? Theme.radius * 2 : Math.min(pill.height / 2, captions.rowHeight)
        color: Theme.surfaceRaised
        border.color: Theme.border
        border.width: 1

        Accessible.role: Accessible.StaticText
        Accessible.name: captions.singing ? captions.line : captions.note

        // One line, or a note.
        Label {
            id: single

            textFormat: Text.PlainText
            anchors.centerIn: parent
            width: Math.min(single.implicitWidth, captions.room - captions.inset * 2)
            visible: !pill.rolling
            text: captions.singing ? captions.line : captions.note
            color: captions.singing ? Theme.text : Theme.textMuted
            font.pixelSize: Theme.baseSize * (captions.singing ? 1.25 : 1.0)
            font.weight: captions.singing ? Font.DemiBold : Font.Normal
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.WordWrap
            maximumLineCount: 2
            elide: Text.ElideRight
            Accessible.ignored: true
        }

        // The line among its neighbours, moving up as the song goes on.
        ListView {
            id: roll

            anchors.fill: parent
            anchors.margins: Theme.spacing
            anchors.leftMargin: captions.inset
            anchors.rightMargin: captions.inset
            visible: pill.rolling
            clip: true
            interactive: false
            model: pill.rolling ? captions.words : []
            highlightRangeMode: ListView.StrictlyEnforceRange
            preferredHighlightBegin: captions.rowHeight
            preferredHighlightEnd: captions.rowHeight * 2
            highlightMoveDuration: 350
            Accessible.ignored: true

            // Given its words afresh, a list goes to the first of them, and
            // says that this is the current one once it has laid them out.
            function follow() {
                roll.currentIndex = captions.highlighted;
            }

            Binding {
                roll.currentIndex: captions.highlighted
            }
            onModelChanged: Qt.callLater(roll.follow)

            delegate: Label {
                id: row

                required property int index
                required property string modelData

                readonly property bool current: row.index === captions.highlighted

                textFormat: Text.PlainText
                width: roll.width
                height: captions.rowHeight
                text: row.modelData
                color: row.current ? Theme.text : Theme.textMuted
                font.pixelSize: Theme.baseSize * (row.current ? 1.25 : 1.0)
                font.weight: row.current ? Font.DemiBold : Font.Normal
                horizontalAlignment: Text.AlignHCenter
                verticalAlignment: Text.AlignVCenter
                // A long line is drawn smaller before it is cut short.
                fontSizeMode: Text.HorizontalFit
                minimumPixelSize: Math.round(Theme.baseSize * 0.8)
                elide: Text.ElideRight
                Accessible.ignored: true
            }
        }

        MouseArea {
            anchors.fill: parent
            cursorShape: Qt.PointingHandCursor
            onClicked: captions.opened()
        }
    }
}
