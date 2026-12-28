// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// One of a few, side by side in one frame: a text size, a quality. What
// is chosen is raised and underlined, and nothing here is filled with the
// accent colour, which is for a button that does something.
//
// For the keyboard it is one stop: Tab comes to what is chosen, and Left
// and Right choose the one beside it.
//
// With `tabs` it is the row over a page that says which part of the page
// is on show.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

Rectangle {
    id: choice

    // What there is to choose from: a list of `{ name, text }`, each with
    // an icon if it names one (`glyph`).
    property var options: []
    // Whether these are the parts of a page: taller, and with no frame.
    property bool tabs: false
    // The name of the one that is chosen, as the setting has it. A press
    // only asks for another, with `picked`.
    property string chosen: ""
    // What is being chosen, for a screen reader.
    property string label: ""

    signal picked(string name)

    readonly property int inset: 2

    // How wide it is with everything on one line, which it goes on to a
    // second for where there is no room.
    readonly property real natural: {
        let width = choice.inset;
        for (let i = 0; i < segments.count; i++)
            width += (segments.itemAt(i)?.implicitWidth ?? 0) + choice.inset;
        return width;
    }

    // Which one Tab comes to: the chosen, or the first when none is.
    readonly property int stop: Math.max(0, choice.options.findIndex(option => option.name === choice.chosen))

    function step(from, by) {
        const to = from + by;
        if (to < 0 || to >= choice.options.length)
            return;
        segments.itemAt(to).forceActiveFocus(Qt.TabFocusReason);
        choice.picked(choice.options[to].name);
    }

    // As wide as that and no wider, and narrower where it has to be.
    Layout.fillWidth: true
    Layout.minimumWidth: 0
    Layout.maximumWidth: Math.ceil(choice.natural)
    implicitWidth: Math.ceil(choice.natural)
    implicitHeight: flow.implicitHeight + choice.inset * 2
    radius: Theme.radius
    color: "transparent"
    border.width: choice.tabs ? 0 : 1
    border.color: Theme.border
    Accessible.role: choice.tabs ? Accessible.PageTabList : Accessible.Grouping
    Accessible.name: choice.label

    Flow {
        id: flow

        x: choice.inset
        y: choice.inset
        width: choice.width - choice.inset
        spacing: choice.inset

        Repeater {
            id: segments

            model: choice.options

            AbstractButton {
                id: segment

                required property var modelData
                required property int index

                readonly property bool current: segment.modelData.name === choice.chosen
                readonly property string glyph: segment.modelData.glyph ?? ""
                readonly property color ink: segment.current || segment.hovered || segment.visualFocus ? Theme.text : Theme.textMuted

                text: segment.modelData.text
                // As wide as it is while it is chosen, or choosing it
                // would push the others aside.
                implicitWidth: Math.ceil(heavy.advanceWidth) + Theme.spacing * 3 + (segment.glyph.length > 0 ? Sizes.iconSmall + Theme.spacing : 0)
                implicitHeight: (choice.tabs ? Sizes.control : Sizes.compact) - choice.inset * 2
                focusPolicy: segment.index === choice.stop || segment.activeFocus ? Qt.StrongFocus : Qt.ClickFocus
                Accessible.role: choice.tabs ? Accessible.PageTab : Accessible.RadioButton
                Accessible.name: choice.label.length > 0 && !choice.tabs ? qsTr("%1: %2").arg(choice.label).arg(segment.text) : segment.text
                Accessible.checked: segment.current
                Accessible.selected: segment.current
                onClicked: choice.picked(segment.modelData.name)
                Keys.onReturnPressed: segment.click()
                Keys.onEnterPressed: segment.click()
                Keys.onLeftPressed: choice.step(segment.index, -1)
                Keys.onRightPressed: choice.step(segment.index, 1)

                TextMetrics {
                    id: heavy

                    font.family: name.font.family
                    font.pixelSize: name.font.pixelSize
                    font.weight: Font.DemiBold
                    text: segment.text
                }

                contentItem: Item {
                    Icon {
                        x: Theme.spacing * 1.5
                        anchors.verticalCenter: parent.verticalCenter
                        visible: segment.glyph.length > 0
                        glyph: segment.glyph
                        ink: segment.ink
                        small: true
                    }

                    Label {
                        id: name

                        textFormat: Text.PlainText
                        anchors.fill: parent
                        anchors.leftMargin: segment.glyph.length > 0 ? Theme.spacing + Sizes.iconSmall : 0
                        text: segment.text
                        color: segment.ink
                        font.weight: segment.current ? Font.DemiBold : Font.Normal
                        horizontalAlignment: Text.AlignHCenter
                        verticalAlignment: Text.AlignVCenter
                    }
                }

                background: Rectangle {
                    radius: Theme.radius - choice.inset
                    color: segment.current || segment.down || segment.hovered ? Theme.surfaceRaised : "transparent"
                    border.width: segment.visualFocus ? 2 : 0
                    border.color: Theme.text

                    Rectangle {
                        anchors.horizontalCenter: parent.horizontalCenter
                        anchors.bottom: parent.bottom
                        anchors.bottomMargin: 2
                        visible: segment.current
                        width: parent.width - Theme.spacing * 3
                        height: 2
                        radius: 1
                        color: Theme.accent
                    }
                }
            }
        }
    }
}
