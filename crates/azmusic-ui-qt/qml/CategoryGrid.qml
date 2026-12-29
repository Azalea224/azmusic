// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The moods and genres: a button for each, in a grid under the heading of
// its group. The buttons are the rows of `PageModel` while its page is
// `moods`, and the headings are `PageModel.groups`.
//
// The grid has as many columns as fit, so it reflows with the window. It
// does not scroll by itself: it sits at the top of the page's list and
// scrolls with it.
import QtQuick
import QtQuick.Controls.Basic
import Qt.labs.qmlmodels
import io.github.azalea224.azmusic

Column {
    id: grid

    // The list the grid scrolls with. A button the keyboard moves to is
    // brought into view in it.
    property Flickable view: null

    // Whether the page was reached with the keyboard. The keyboard's place
    // is then put on a button as soon as the buttons are there, instead of
    // being left on the button that led here, which is gone.
    property bool focusPending: false

    // The mood or genre last opened with the keyboard, which is where the
    // keyboard's place goes when the user comes back from its page.
    property string returnTo: ""

    // Sent when the user picks a mood or genre: the id to open.
    signal opened(string id)

    // The space between buttons, the narrowest a button gets, and from
    // those how many fit side by side and how wide each then is.
    readonly property real gap: Theme.spacing * 1.5
    readonly property real narrowest: Theme.baseSize * 12
    readonly property int columns: Math.max(1, Math.floor((grid.width + grid.gap) / (grid.narrowest + grid.gap)))
    readonly property real cell: Math.floor((grid.width - (grid.columns - 1) * grid.gap) / grid.columns)

    // Every button on show, in reading order.
    function buttons() {
        const found = [];
        for (let g = 0; g < groups.count; g++) {
            const group = groups.itemAt(g);
            if (!group)
                continue;
            for (let i = 0; i < group.buttons.count; i++) {
                const button = group.buttons.itemAt(i);
                if (button && button.visible)
                    found.push(button);
            }
        }
        return found;
    }

    // Moves the keyboard's place from one button to the one beside it
    // (`across` is -1 or 1) or to the nearest in the line above or below
    // (`down` is -1 or 1), across the headings too.
    function step(from, across, down) {
        const all = grid.buttons();
        const at = all.indexOf(from);
        if (at < 0)
            return;
        let to = null;
        if (across !== 0) {
            to = all[at + across];
        } else {
            const here = from.mapToItem(grid, 0, 0);
            let nearest = Infinity;
            for (const button of all) {
                const there = button.mapToItem(grid, 0, 0);
                const lines = (there.y - here.y) * down;
                if (lines < 1)
                    continue;
                // The closest line that way first, then the closest
                // button on it.
                const distance = lines * 100000 + Math.abs(there.x - here.x);
                if (distance < nearest) {
                    nearest = distance;
                    to = button;
                }
            }
        }
        if (to)
            to.forceActiveFocus(Qt.TabFocusReason);
    }

    // Scrolls the list just far enough to show a button. One in the first
    // line of its group is shown with the group's heading, and one in the
    // first line of all with the top of the page.
    function reveal(button) {
        const view = grid.view;
        if (!view)
            return;
        const margin = Theme.spacing * 2;
        const group = button.parent.parent;
        let top = button.mapToItem(view.contentItem, 0, 0).y - margin;
        if (button.y < 1)
            top = group.y < 1 ? view.originY : group.mapToItem(view.contentItem, 0, 0).y - margin;
        const bottom = button.mapToItem(view.contentItem, 0, button.height).y + margin;
        if (top < view.contentY)
            view.contentY = Math.max(view.originY, top);
        else if (bottom > view.contentY + view.height)
            view.contentY = bottom - view.height;
    }

    // Puts the keyboard's place on the button the user came back from, or
    // on the first, if they are getting about with the keyboard.
    function settle() {
        if (!grid.visible || !(grid.focusPending || grid.returnTo.length > 0))
            return;
        const all = grid.buttons();
        if (all.length === 0)
            return;
        const back = all.find(button => button.pageId === grid.returnTo);
        grid.focusPending = false;
        grid.returnTo = "";
        (back ? back : all[0]).forceActiveFocus(Qt.TabFocusReason);
    }

    Connections {
        target: PageModel

        // The buttons are made when the headings arrive.
        function onGroupsChanged() {
            if (PageModel.groups.length > 0)
                Qt.callLater(grid.settle);
        }

        // Back at one of the sidebar's pages, there is no mood to come
        // back to any more.
        function onKindChanged() {
            if (["", "home", "explore", "library"].includes(PageModel.kind))
                grid.returnTo = "";
        }
    }

    // One mood or genre. `title`, `section`, `pageId` and `stripe` are the
    // row's roles of those names.
    component CategoryButton: Button {
        id: button

        required property string title
        required property string section
        required property string pageId
        required property string stripe

        // How wide the mark in the mood's or genre's colour is.
        readonly property real mark: Theme.spacing

        implicitHeight: Theme.baseSize * 3.4
        leftPadding: button.mark + Theme.spacing * 2
        rightPadding: Theme.spacing * 2
        Accessible.role: Accessible.Button
        Accessible.name: button.title
        Accessible.description: button.section
        // A name cut short can be read in full by resting on it.
        ToolTip.visible: button.hovered && label.truncated
        ToolTip.delay: 600
        ToolTip.text: button.title

        onClicked: {
            // Only a press made with the keyboard is come back to.
            grid.returnTo = button.visualFocus ? button.pageId : "";
            grid.opened(button.pageId);
        }
        onActiveFocusChanged: {
            if (button.activeFocus)
                grid.reveal(button);
        }
        // Qt presses a button with Space; Enter is what one reaches for.
        Keys.onReturnPressed: button.clicked()
        Keys.onEnterPressed: button.clicked()
        Keys.onLeftPressed: grid.step(button, -1, 0)
        Keys.onRightPressed: grid.step(button, 1, 0)
        Keys.onUpPressed: grid.step(button, 0, -1)
        Keys.onDownPressed: grid.step(button, 0, 1)

        contentItem: Label {
            textFormat: Text.PlainText
            id: label

            // Not by way of the button's `text`: see `PageButton`.
            text: button.title
            color: Theme.text
            elide: Text.ElideRight
            verticalAlignment: Text.AlignVCenter
            // A name in a right-to-left script stays clear of the mark.
            horizontalAlignment: Text.AlignLeft
            font.weight: Font.DemiBold
        }

        // The name is always drawn on the theme's own surface, in the
        // theme's own text colour. The colour the service gives only
        // fills the mark at the left edge, so whatever it is the button
        // reads the same in a light theme and a dark one.
        background: Rectangle {
            radius: Theme.radius
            color: button.stripe.length > 0 ? button.stripe : Theme.accent

            // The surface, over all but the mark, square where it meets
            // the mark and rounded at the far end.
            Rectangle {
                anchors.fill: parent
                anchors.leftMargin: button.mark
                radius: Theme.radius
                color: button.down || button.hovered ? Theme.surfaceRaised : Theme.surface

                Rectangle {
                    width: Math.min(parent.radius, parent.width)
                    height: parent.height
                    color: parent.color
                }

                // A line between the mark and the surface, so a mark in
                // a colour close to the surface's is still a mark.
                Rectangle {
                    width: 1
                    height: parent.height
                    color: Theme.border
                }
            }

            // The outline, and the keyboard's place: a heavier line in
            // the colour of the text, which every theme keeps readable
            // against its surfaces.
            Rectangle {
                anchors.fill: parent
                radius: Theme.radius
                color: "transparent"
                border.width: button.visualFocus ? 2 : 1
                border.color: button.visualFocus ? Theme.text : Theme.border
            }
        }
    }

    Repeater {
        id: groups

        model: PageModel.groups

        Column {
            id: group

            required property string modelData
            property alias buttons: cells

            width: grid.width
            bottomPadding: Theme.spacing * 3

            Label {
                textFormat: Text.PlainText
                width: parent.width
                visible: group.modelData.length > 0
                bottomPadding: Theme.spacing * 1.5
                text: group.modelData
                color: Theme.text
                elide: Text.ElideRight
                font.pixelSize: Sizes.heading
                font.weight: Font.DemiBold
                Accessible.role: Accessible.Heading
            }

            Flow {
                width: parent.width
                spacing: grid.gap

                // Every row is offered to every group, and each group
                // makes buttons of its own: of the countries under the
                // genres it would be a few hundred nobody sees. A flow
                // passes over what is not visible.
                Repeater {
                    id: cells

                    model: PageModel

                    delegate: DelegateChooser {
                        role: "section"

                        DelegateChoice {
                            roleValue: group.modelData

                            CategoryButton {
                                width: grid.cell
                            }
                        }

                        DelegateChoice {
                            Item {
                                visible: false
                            }
                        }
                    }
                }
            }
        }
    }
}
