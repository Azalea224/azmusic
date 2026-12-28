// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// A page of what plugins show in the `overlay` slot, over the others.
//
// There are two of them. One is the Lyrics page (`lyrics`), which the
// button in the player bar opens: the song's name, its words, and the one
// choice there is about them. The other is for any other plugin that shows
// something there, has the plugin's name over it, and is opened from the
// sidebar. Neither ever comes up by itself; `PluginCaptions.qml` floats the
// line being sung over the other pages.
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

    // Whether this is the page of the song's lyrics.
    property bool lyrics: false

    // What the plugins show here, from the `Plugins` singleton's JSON.
    property string json: "[]"

    // Sent when the user wants the page put away.
    signal closeRequested

    readonly property var entries: {
        try {
            const entries = JSON.parse(overlay.json);
            return Array.isArray(entries) ? entries : [];
        } catch (error) {
            return [];
        }
    }

    // Whether any plugin shows anything here.
    readonly property bool showing: overlay.entries.length > 0

    // The name of the plugin whose page this is: the first, if several
    // show something.
    readonly property string name: overlay.entries[0]?.name ?? ""

    // The first thing any plugin says here in words: that it is looking,
    // that there are no lyrics, where they are from.
    readonly property string note: {
        for (const entry of overlay.entries) {
            for (const widget of entry.widgets ?? []) {
                if (widget.kind === "text")
                    return widget.text ?? "";
            }
        }
        return "";
    }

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
    // Where in the track each line begins, in milliseconds: one for each
    // line, or none at all where the lines come without times.
    readonly property var starts: overlay.lines ? (overlay.lines.starts ?? []) : []

    onLinesChanged: {
        const next = overlay.lines ? (overlay.lines.items ?? []) : [];
        if (JSON.stringify(next) !== JSON.stringify(overlay.words))
            overlay.words = next;
    }

    // Gives the keyboard to the words, to be read on with the arrows.
    function takeFocus() {
        reader.forceActiveFocus(Qt.TabFocusReason);
    }

    color: Theme.background

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: Theme.spacing * 3
        spacing: Theme.spacing * 1.5

        RowLayout {
            Layout.fillWidth: true
            spacing: Theme.spacing * 2

            ColumnLayout {
                Layout.fillWidth: true
                spacing: Theme.spacing / 4

                Label {
                    textFormat: Text.PlainText
                    Layout.fillWidth: true
                    text: !overlay.lyrics ? overlay.name : Player.hasTrack ? Player.title : qsTr("Lyrics")
                    color: Theme.text
                    elide: Text.ElideRight
                    font.pixelSize: Sizes.title
                    font.weight: Font.DemiBold
                    Accessible.role: Accessible.Heading
                    Accessible.name: overlay.lyrics && Player.hasTrack ? qsTr("Lyrics of %1").arg(Player.title) : text
                }

                Label {
                    textFormat: Text.PlainText
                    Layout.fillWidth: true
                    visible: overlay.lyrics && Player.hasTrack && text.length > 0
                    text: Player.artists
                    color: Theme.textMuted
                    elide: Text.ElideRight
                }
            }

            IconButton {
                Layout.alignment: Qt.AlignTop
                glyph: "remove"
                subtle: true
                says: overlay.lyrics ? qsTr("Close the lyrics") : qsTr("Close")
                tip: qsTr("Close (Escape)")
                onClicked: overlay.closeRequested()
            }
        }

        // The words, or what is said in place of them. It is one stop for
        // Tab, whatever is in it, so that the keyboard has somewhere to
        // be on this page while the lyrics are still looked for.
        Item {
            id: reader

            // For the window, which asks this of whatever has the
            // keyboard: a click never gives it to this.
            readonly property bool keyboardLed: true

            Layout.fillWidth: true
            Layout.fillHeight: true
            activeFocusOnTab: true
            Accessible.role: Accessible.List
            Accessible.name: overlay.lyrics ? qsTr("Lyrics") : overlay.name

            // Two lines at a time, and as every page does.
            Keys.onUpPressed: scroller.turn(0.3)
            Keys.onDownPressed: scroller.turn(-0.3)
            Keys.onPressed: event => scroller.key(event)

            Rectangle {
                anchors.fill: parent
                anchors.margins: -Theme.spacing
                visible: reader.activeFocus
                radius: Theme.radius
                color: "transparent"
                border.width: 2
                border.color: Theme.text
            }

            ListView {
                id: list

                anchors.fill: parent
                visible: overlay.words.length > 0
                clip: true
                model: overlay.words
                spacing: Theme.spacing * 1.5
                boundsBehavior: Flickable.StopAtBounds
                // Keeps the line being sung in the middle.
                highlightRangeMode: overlay.highlighted >= 0 ? ListView.ApplyRange : ListView.NoHighlightRange
                preferredHighlightBegin: height * 0.4
                preferredHighlightEnd: height * 0.6
                highlightMoveDuration: 400

                // Not a plain binding, which would end the first time
                // `WheelScroll` puts the list on a row of its own choice,
                // as it does while no line is picked out.
                Binding {
                    list.currentIndex: overlay.highlighted
                }
                // Given other words, a list goes to the first of them.
                onModelChanged: list.currentIndex = overlay.highlighted

                ScrollBar.vertical: ScrollBar {
                    policy: ScrollBar.AsNeeded
                }

                WheelScroll {
                    id: scroller

                    view: list
                }

                delegate: Label {
                    textFormat: Text.PlainText
                    id: line

                    required property int index
                    required property string modelData

                    readonly property bool current: line.index === overlay.highlighted
                    // When the line begins, or -1 where nothing says.
                    readonly property real start: line.index < overlay.starts.length ? overlay.starts[line.index] : -1

                    width: list.width
                    text: line.modelData
                    color: line.current || overlay.highlighted < 0 || reach.hovered ? Theme.text : Theme.textMuted

                    // A press on a line with a time takes the player there.
                    TapHandler {
                        enabled: line.start >= 0
                        onTapped: Player.seek(line.start / 1000)
                    }

                    HoverHandler {
                        id: reach

                        enabled: line.start >= 0
                        cursorShape: Qt.PointingHandCursor
                    }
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

            // With no lines this is all there is: that they are looked
            // for, that there are none, a button to try again.
            PluginWidgets {
                anchors.centerIn: parent
                width: Math.min(parent.width, Theme.baseSize * 40)
                json: overlay.words.length > 0 ? "[]" : overlay.json
                withoutLines: true
                centred: true
            }

            Label {
                textFormat: Text.PlainText
                anchors.centerIn: parent
                visible: overlay.lyrics && !Player.hasTrack
                text: qsTr("Nothing is playing")
                color: Theme.textMuted
            }
        }

        // Where the lines are from, and the choice about them: side by
        // side where there is room.
        GridLayout {
            id: foot

            Layout.fillWidth: true
            // By the page's width and not its own, which the number of
            // columns is a part of.
            columns: overlay.width >= Theme.baseSize * 52 ? 2 : 1
            columnSpacing: Theme.spacing * 3
            rowSpacing: Theme.spacing

            PluginWidgets {
                Layout.fillWidth: true
                json: overlay.words.length > 0 ? overlay.json : "[]"
                withoutLines: true
            }

            // Keeps the choice where it is while there is no such line.
            Item {
                Layout.fillWidth: true
                visible: foot.columns === 2 && overlay.words.length === 0
            }

            // Kept with the plugin, or in the setting: see `Plugins`. With
            // the setting off, the line is shown the plainer way.
            SettingSwitch {
                id: over

                visible: overlay.lyrics
                Layout.alignment: Qt.AlignRight | Qt.AlignVCenter
                Layout.maximumWidth: foot.columns === 2 ? Theme.baseSize * 26 : -1
                text: qsTr("Show the line over other pages")
                hint: qsTr("Every song you play is then looked up.")
                on: Plugins.lyricsOver
                onToggled: {
                    if (over.checked && Theme.floatingLyrics === "off")
                        Theme.chooseFloatingLyrics("line");
                    Plugins.floatLyrics(over.checked);
                }
            }
        }
    }
}
