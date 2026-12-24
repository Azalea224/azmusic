// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// What plugins show over the page: lyrics, as a rule.
//
// Lines of text are drawn here and not by `PluginWidgets`, in a list that
// stays as it is while only the line that stands out moves, so the lyrics
// glide from line to line instead of being drawn afresh every second.

import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

Rectangle {
    id: overlay

    // Whether any plugin shows anything here.
    readonly property bool showing: !others.empty
    readonly property var entries: others.entries

    // The name of the plugin whose layer this is: the first, if several
    // show something.
    readonly property string name: overlay.entries.length > 0 ? (overlay.entries[0].name ?? "") : ""

    // The first set of lines any plugin shows here.
    readonly property var lines: {
        for (const entry of overlay.entries) {
            for (const widget of entry.widgets ?? []) {
                if (widget.kind === "lines")
                    return widget;
            }
        }
        return null;
    }

    // The lines' words, replaced only when the words change.
    property var words: []
    readonly property int highlighted: overlay.lines ? (overlay.lines.highlighted ?? -1) : -1

    onLinesChanged: {
        const next = overlay.lines ? (overlay.lines.items ?? []) : [];
        if (JSON.stringify(next) !== JSON.stringify(overlay.words))
            overlay.words = next;
    }

    color: Theme.background

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: Theme.spacing * 3
        spacing: Theme.spacing * 2

        ListView {
            id: list

            Layout.fillWidth: true
            Layout.fillHeight: true
            visible: overlay.words.length > 0
            clip: true
            model: overlay.words
            spacing: Theme.spacing * 1.5
            boundsBehavior: Flickable.StopAtBounds
            currentIndex: overlay.highlighted
            // Keeps the line being sung in the middle.
            highlightRangeMode: overlay.highlighted >= 0 ? ListView.ApplyRange : ListView.NoHighlightRange
            preferredHighlightBegin: height * 0.4
            preferredHighlightEnd: height * 0.6
            highlightMoveDuration: 400
            Accessible.role: Accessible.List
            Accessible.name: qsTr("Lyrics")

            WheelScroll {
                view: list
            }

            delegate: Label {
                textFormat: Text.PlainText
                id: line

                required property int index
                required property string modelData

                readonly property bool current: line.index === overlay.highlighted

                width: list.width
                text: line.modelData
                color: line.current || overlay.highlighted < 0 ? Theme.text : Theme.textMuted
                font.pixelSize: Theme.baseSize * (line.current ? 1.7 : 1.4)
                font.weight: line.current ? Font.DemiBold : Font.Normal
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.WordWrap

                Behavior on font.pixelSize {
                    NumberAnimation {
                        duration: 200
                    }
                }
            }
        }

        Item {
            Layout.fillHeight: true
            visible: !list.visible
        }

        // Anything else a plugin put here: a note that there are no
        // lyrics, where they came from, a button.
        PluginWidgets {
            id: others

            Layout.fillWidth: true
            Layout.alignment: Qt.AlignHCenter
            Layout.maximumWidth: Theme.baseSize * 40
            json: Plugins.overlay
            withoutLines: true
            centred: true
        }

        Item {
            Layout.fillHeight: true
            visible: !list.visible
        }
    }
}
