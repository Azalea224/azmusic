// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The diagnostics page: how azmusic is running, whether what playback
// needs is there, and the recent lines of its log.
//
// Everything comes from the `Diagnostics` singleton, which is also the
// list model of the log. Nothing on the page is secret, and "Copy
// everything" puts all of it on the clipboard for a bug report.
//
// Every text here is shown as plain text. A line of the log is whatever a
// program printed, and must never be read as markup.

import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

Item {
    id: page

    // The facts of this run and what playback needs, from the
    // singleton's JSON.
    readonly property var facts: page.parsed(Diagnostics.facts)
    readonly property var requirements: page.parsed(Diagnostics.requirements)

    function parsed(json) {
        try {
            return JSON.parse(json);
        } catch (error) {
            return [];
        }
    }

    // How one requirement stands, in a few words.
    function standing(requirement) {
        let words;
        switch (requirement.state) {
        case "ok":
            words = qsTr("found");
            break;
        case "missing":
            words = qsTr("missing");
            break;
        case "too_old":
            words = qsTr("too old");
            break;
        default:
            words = qsTr("does not run");
        }
        if (requirement.version.length > 0)
            words += qsTr(", version %1").arg(requirement.version);
        if (requirement.location.length > 0)
            words += qsTr(", at %1").arg(requirement.location);
        return words;
    }

    function copyEverything() {
        clipboard.text = Diagnostics.report();
        clipboard.selectAll();
        clipboard.copy();
        clipboard.text = "";
        copied.restart();
    }

    // Moves a list by the keyboard: `lines` is how many lines of text,
    // and may be negative.
    function scroll(view, lines) {
        const top = view.originY;
        const bottom = Math.max(top, top + view.contentHeight - view.height);
        view.contentY = Math.max(top, Math.min(bottom, view.contentY + lines * Theme.baseSize * 1.6));
    }

    // The page follows the log only while it is on show.
    onVisibleChanged: Diagnostics.watch(page.visible)
    Component.onCompleted: {
        page.describe();
        Diagnostics.watch(page.visible);
    }

    // What draws the window, which the settings can change and a report
    // of something looking wrong should say. Qt knows it only once the
    // page is in a window, so it is said again when it changes.
    readonly property bool drawnByProcessor: GraphicsInfo.api === GraphicsInfo.Software

    function describe() {
        Diagnostics.describeWindow(Qt.platform.pluginName + (page.drawnByProcessor ? qsTr(", drawn without the graphics card") : ""));
    }

    onDrawnByProcessorChanged: page.describe()

    // Qt Quick has no clipboard of its own to call; a text field has.
    TextEdit {
        id: clipboard

        visible: false
        textFormat: TextEdit.PlainText
    }

    // How long "Copied" is shown on the button.
    Timer {
        id: copied

        interval: 2500
    }

    // A name and what it stands for, side by side.
    component Fact: RowLayout {
        id: fact

        property string name
        property string value
        property bool wrong: false

        Layout.fillWidth: true
        spacing: Theme.spacing * 2

        Label {
            Layout.preferredWidth: Theme.baseSize * 14
            Layout.alignment: Qt.AlignTop
            text: fact.name
            textFormat: Text.PlainText
            color: Theme.textMuted
            elide: Text.ElideRight
        }

        Label {
            Layout.fillWidth: true
            text: fact.value
            textFormat: Text.PlainText
            color: fact.wrong ? Theme.danger : Theme.text
            wrapMode: Text.Wrap
        }
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: Theme.spacing * 3
        spacing: Theme.spacing * 1.5

        RowLayout {
            id: head

            Layout.fillWidth: true
            spacing: Theme.spacing * 2

            ColumnLayout {
                Layout.fillWidth: true
                spacing: Theme.spacing / 4

                Label {
                    textFormat: Text.PlainText
                    text: qsTr("Diagnostics")
                    color: Theme.text
                    font.pixelSize: Sizes.title
                    font.weight: Font.DemiBold
                    Accessible.role: Accessible.Heading
                }

                Label {
                    textFormat: Text.PlainText
                    Layout.fillWidth: true
                    text: qsTr("How azmusic is running, and its recent log. Nothing here is secret: no cookies, and nothing about your account beyond whether you are signed in.")
                    color: Theme.textMuted
                    font.pixelSize: Sizes.small
                    wrapMode: Text.WordWrap
                }
            }

            PageButton {
                Layout.alignment: Qt.AlignTop
                primary: true
                text: copied.running ? qsTr("Copied") : qsTr("Copy everything")
                Accessible.description: qsTr("Puts this page and the whole log on the clipboard, to paste into a bug report")
                onClicked: page.copyEverything()
            }
        }

        // The facts. They fit on most windows; on a small one they scroll,
        // so the log below always has room.
        Rectangle {
            id: facts

            // What the head, the buttons, the log at its least and the
            // room around them leave.
            readonly property real room: page.height - head.height - tools.height - log.Layout.minimumHeight - Theme.spacing * 10.5

            Layout.fillWidth: true
            Layout.preferredHeight: Math.max(Theme.baseSize * 4, Math.min(about.implicitHeight + Theme.spacing * 2, page.height * 0.42, facts.room))
            radius: Theme.radius
            color: Theme.surface
            border.width: aboutScroll.activeFocus ? 2 : 1
            border.color: aboutScroll.activeFocus ? Theme.accent : Theme.border

            Flickable {
                id: aboutScroll

                anchors.fill: parent
                anchors.margins: Theme.spacing
                contentWidth: width
                contentHeight: about.implicitHeight
                clip: true
                boundsBehavior: Flickable.StopAtBounds
                // Reached with Tab only when there is something to scroll.
                activeFocusOnTab: contentHeight > height
                Accessible.role: Accessible.List
                Accessible.name: qsTr("About this run")
                Keys.onUpPressed: page.scroll(aboutScroll, -1)
                Keys.onDownPressed: page.scroll(aboutScroll, 1)

                ScrollBar.vertical: ScrollBar {
                    policy: ScrollBar.AsNeeded
                }

                WheelScroll {
                    view: aboutScroll
                }

                ColumnLayout {
                    id: about

                    width: aboutScroll.width - Theme.spacing
                    spacing: Theme.spacing / 2

                    // What playback needs that azmusic does not bring
                    // along, each with how it stands. First, because it
                    // is what most often explains a song that will not
                    // play.
                    Fact {
                        visible: !Diagnostics.requirementsChecked
                        name: qsTr("Playback needs")
                        value: qsTr("Looking…")
                    }

                    Fact {
                        visible: Diagnostics.requirementsChecked && page.requirements.length === 0
                        name: qsTr("Playback needs")
                        value: qsTr("nothing that azmusic does not bring along")
                    }

                    Repeater {
                        model: page.requirements

                        ColumnLayout {
                            id: need

                            required property var modelData

                            Layout.fillWidth: true
                            spacing: Theme.spacing / 4

                            Fact {
                                name: qsTr("Needs %1").arg(need.modelData.name)
                                value: page.standing(need.modelData)
                                wrong: need.modelData.met !== true
                            }

                            Fact {
                                visible: value.length > 0
                                value: need.modelData.advice
                            }

                            Fact {
                                visible: value.length > 0
                                value: need.modelData.note
                            }
                        }
                    }

                    Repeater {
                        model: page.facts

                        Fact {
                            required property var modelData

                            name: modelData.name
                            value: modelData.value
                        }
                    }
                }
            }
        }

        // On one line where they fit, and on more in a small window.
        Flow {
            id: tools

            Layout.fillWidth: true
            spacing: Theme.spacing

            PageButton {
                id: again

                // Not disabled while it looks: the keyboard would leave it.
                text: Diagnostics.checking ? qsTr("Checking…") : qsTr("Check again")
                Accessible.description: qsTr("Looks again for what playback needs")
                onClicked: {
                    if (!Diagnostics.checking)
                        Diagnostics.checkRequirements();
                }
            }

            // What is left of the line: the log's own are at its end.
            Item {
                width: Math.max(0, tools.width - again.width - count.width - problems.width - everything.width - clear.width - tools.spacing * 5)
                height: again.height
            }

            Label {
                id: count

                textFormat: Text.PlainText
                height: again.height
                verticalAlignment: Text.AlignVCenter
                text: Diagnostics.count === 1 ? qsTr("1 line") : qsTr("%L1 lines").arg(Diagnostics.count)
                color: Theme.textMuted
                font.pixelSize: Sizes.small
            }

            PageButton {
                id: problems

                text: qsTr("Errors and warnings")
                primary: Diagnostics.errorsOnly
                Accessible.role: Accessible.RadioButton
                Accessible.checked: Diagnostics.errorsOnly
                onClicked: Diagnostics.showErrorsOnly(true)
            }

            PageButton {
                id: everything

                text: qsTr("Everything")
                primary: !Diagnostics.errorsOnly
                Accessible.role: Accessible.RadioButton
                Accessible.checked: !Diagnostics.errorsOnly
                onClicked: Diagnostics.showErrorsOnly(false)
            }

            PageButton {
                id: clear

                text: qsTr("Clear")
                Accessible.name: qsTr("Clear the log")
                onClicked: Diagnostics.clearLog()
            }
        }

        // The log, newest at the bottom and kept in view.
        Rectangle {
            id: log

            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.minimumHeight: Theme.baseSize * 8
            radius: Theme.radius
            color: Theme.surface
            border.width: lines.activeFocus ? 2 : 1
            border.color: lines.activeFocus ? Theme.accent : Theme.border

            ListView {
                id: lines

                // Whether the newest line was in view before the list
                // last changed. If it was, it is kept in view; someone
                // who scrolled up to read is left where they are.
                property bool atNewest: true

                anchors.fill: parent
                anchors.margins: Theme.spacing
                clip: true
                model: Diagnostics
                reuseItems: true
                boundsBehavior: Flickable.StopAtBounds
                flickDeceleration: 3500
                activeFocusOnTab: true
                Accessible.role: Accessible.List
                Accessible.name: qsTr("Log")
                Keys.onUpPressed: page.scroll(lines, -1)
                Keys.onDownPressed: page.scroll(lines, 1)
                Keys.onPressed: event => {
                    switch (event.key) {
                    case Qt.Key_PageUp:
                        page.scroll(lines, -12);
                        break;
                    case Qt.Key_PageDown:
                        page.scroll(lines, 12);
                        break;
                    case Qt.Key_Home:
                        lines.positionViewAtBeginning();
                        break;
                    case Qt.Key_End:
                        lines.positionViewAtEnd();
                        break;
                    default:
                        return;
                    }
                    event.accepted = true;
                }
                onVisibleChanged: {
                    if (lines.visible)
                        Qt.callLater(lines.positionViewAtEnd);
                }

                Connections {
                    target: Diagnostics

                    function onRowsAboutToBeInserted() {
                        lines.atNewest = lines.atYEnd;
                    }

                    function onRowsInserted() {
                        if (lines.atNewest)
                            Qt.callLater(lines.positionViewAtEnd);
                    }

                    function onModelReset() {
                        Qt.callLater(lines.positionViewAtEnd);
                    }
                }

                delegate: Item {
                    id: row

                    required property string level
                    required property real stamp
                    required property string source
                    required property string line

                    width: ListView.view.width - Theme.spacing
                    implicitHeight: words.implicitHeight + 2

                    Label {
                        id: words

                        width: parent.width
                        // The time is the user's own; the copied report
                        // has it in UTC.
                        text: Qt.formatTime(new Date(row.stamp), "HH:mm:ss") + " " + row.level.toUpperCase().padEnd(5) + " " + row.source + ": " + row.line
                        textFormat: Text.PlainText
                        wrapMode: Text.WrapAnywhere
                        font.family: "monospace"
                        font.pixelSize: Sizes.small
                        font.weight: row.level === "warn" || row.level === "error" ? Font.DemiBold : Font.Normal
                        color: row.level === "error" ? Theme.danger : row.level === "debug" || row.level === "trace" ? Theme.textMuted : Theme.text
                    }
                }

                ScrollBar.vertical: ScrollBar {
                    policy: ScrollBar.AsNeeded
                }

                WheelScroll {
                    view: lines
                }
            }

            Label {
                textFormat: Text.PlainText
                anchors.centerIn: parent
                visible: Diagnostics.count === 0
                text: Diagnostics.errorsOnly ? qsTr("No errors or warnings.") : qsTr("The log is empty.")
                color: Theme.textMuted
            }
        }
    }
}
