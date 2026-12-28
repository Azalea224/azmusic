// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// Lyrics in the mini player: the line being sung in the room beside the
// title, or that line with its neighbours when lyrics are set to scroll
// and the window has been made large enough for three rows.
// The same lines the captions float in the main window
// (`PluginCaptions.qml`), without a frame and fitted to what room there
// is. It holds no control and takes no press.

import QtQuick
import QtQuick.Controls.Basic
import io.github.azalea224.azmusic

Item {
    id: lyrics

    // The lines, and which of them is being sung (-1: none is picked out).
    property var words: []
    property int highlighted: -1
    // What the plugin says in words when there is no line to show.
    property string note: ""
    // Whether the line comes with the ones around it.
    property bool scrolling: false

    readonly property bool singing: lyrics.highlighted >= 0 && lyrics.highlighted < lyrics.words.length
    readonly property string line: lyrics.singing ? lyrics.words[lyrics.highlighted] : ""
    // A note is read once and then goes; a line stays until the next.
    property bool noteRead: false
    readonly property bool wanted: lyrics.singing || (lyrics.note.length > 0 && !lyrics.noteRead)

    // The least a row needs, and the most it is given in a tall window.
    readonly property real leastRow: Math.round(Theme.baseSize * 1.45)
    readonly property real mostRow: Math.round(Theme.baseSize * 2.1)
    // As many rows as there is room for, three at most.
    readonly property int rows: Math.max(1, Math.min(3, Math.floor(lyrics.height / lyrics.leastRow)))
    readonly property real rowHeight: Math.max(lyrics.leastRow, Math.min(lyrics.mostRow, Math.floor(lyrics.height / lyrics.rows)))
    // The words grow with the rows: a window made larger is one to read
    // from further away.
    readonly property real grown: (lyrics.rowHeight - lyrics.leastRow) / Math.max(1, lyrics.mostRow - lyrics.leastRow)
    readonly property real lineSize: Theme.baseSize * (1.0 + 0.25 * lyrics.grown)
    // The line rolls between its neighbours only where three rows fit
    // and are wide enough to hold most lines whole. In less room than
    // that, the line alone over two rows says more than two lines cut
    // short.
    readonly property bool rolling: lyrics.scrolling && lyrics.singing && lyrics.rows >= 3 && lyrics.width >= Theme.baseSize * 16

    // Shows the note for a while from now.
    function renew() {
        lyrics.noteRead = false;
        noteTime.restart();
    }

    onNoteChanged: lyrics.renew()
    onSingingChanged: {
        if (!lyrics.singing)
            lyrics.renew();
    }

    Timer {
        id: noteTime

        interval: 6000
        onTriggered: lyrics.noteRead = true
    }

    clip: true
    opacity: lyrics.wanted ? 1 : 0
    Accessible.role: Accessible.StaticText
    Accessible.name: lyrics.singing ? lyrics.line : lyrics.note

    Behavior on opacity {
        NumberAnimation {
            duration: 200
        }
    }

    // One line, over as many rows as it needs and there are, or a note.
    Label {
        id: single

        textFormat: Text.PlainText
        anchors.fill: parent
        visible: !lyrics.rolling
        text: lyrics.singing ? lyrics.line : lyrics.note
        color: lyrics.singing ? Theme.text : Theme.textMuted
        font.pixelSize: lyrics.singing ? lyrics.lineSize : Sizes.small
        font.weight: lyrics.singing ? Font.DemiBold : Font.Normal
        horizontalAlignment: Text.AlignRight
        verticalAlignment: Text.AlignVCenter
        wrapMode: Text.WordWrap
        maximumLineCount: Math.max(1, Math.floor(lyrics.height / (single.font.pixelSize * 1.4)))
        elide: Text.ElideRight
        Accessible.ignored: true
    }

    // The line among its neighbours, moving up as the song goes on.
    ListView {
        id: roll

        anchors.left: parent.left
        anchors.right: parent.right
        anchors.verticalCenter: parent.verticalCenter
        height: lyrics.rows * lyrics.rowHeight
        visible: lyrics.rolling
        clip: true
        interactive: false
        model: lyrics.rolling ? lyrics.words : []
        highlightRangeMode: ListView.StrictlyEnforceRange
        // The line being sung is the middle row.
        preferredHighlightBegin: lyrics.rowHeight
        preferredHighlightEnd: roll.preferredHighlightBegin + lyrics.rowHeight
        highlightMoveDuration: 350
        Accessible.ignored: true

        // Given its words afresh, as when the window has been made large
        // enough for three rows, a list goes to the first of them, and says
        // that this is the current one once it has laid them out.
        function follow() {
            roll.currentIndex = lyrics.highlighted;
        }

        Binding {
            roll.currentIndex: lyrics.highlighted
        }
        onModelChanged: Qt.callLater(roll.follow)

        delegate: Label {
            id: row

            required property int index
            required property string modelData

            readonly property bool current: row.index === lyrics.highlighted

            textFormat: Text.PlainText
            width: roll.width
            height: lyrics.rowHeight
            text: row.modelData
            color: row.current ? Theme.text : Theme.textMuted
            font.pixelSize: lyrics.lineSize * (row.current ? 1.0 : 0.88)
            font.weight: row.current ? Font.DemiBold : Font.Normal
            horizontalAlignment: Text.AlignRight
            verticalAlignment: Text.AlignVCenter
            // A long line is drawn smaller before it is cut short.
            fontSizeMode: Text.HorizontalFit
            minimumPixelSize: Math.round(Theme.baseSize * 0.75)
            elide: Text.ElideRight
            Accessible.ignored: true
        }
    }
}
