// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// What listeners wrote under a track. The comments are those of the track
// they were opened for, and stay so while other tracks play: the service
// is asked when the user asks, not for every track. The list itself is
// the `CommentsModel` singleton; this draws it.
//
// A comment is a stranger's words. Every label that shows any of them is
// plain text, so nothing in a comment is drawn as markup or made a link.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

Item {
    id: page

    // Sent when the user asks to put the comments away.
    signal closeRequested

    // Whether another track is playing than the one the comments are of.
    readonly property bool movedOn: Player.hasTrack && CommentsModel.trackId.length > 0 && Player.trackId !== CommentsModel.trackId

    // What to call the track that is playing.
    function playingTitle() {
        return Player.artists.length > 0 ? qsTr("%1 by %2").arg(Player.title).arg(Player.artists) : Player.title;
    }

    // Shows the comments of the track that is playing.
    function showPlaying() {
        if (Player.hasTrack)
            CommentsModel.open(Player.trackId, page.playingTitle());
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.topMargin: Theme.spacing * 3
        spacing: Theme.spacing * 2

        RowLayout {
            Layout.fillWidth: true
            Layout.leftMargin: Theme.spacing * 3
            Layout.rightMargin: Theme.spacing * 3
            spacing: Theme.spacing * 2

            ColumnLayout {
                Layout.fillWidth: true
                spacing: Theme.spacing / 4

                Label {
                    Layout.fillWidth: true
                    text: CommentsModel.count.length > 0 ? qsTr("%1 comments").arg(CommentsModel.count) : qsTr("Comments")
                    textFormat: Text.PlainText
                    color: Theme.text
                    elide: Text.ElideRight
                    font.pixelSize: Theme.baseSize * 1.6
                    font.weight: Font.DemiBold
                    Accessible.role: Accessible.Heading
                }

                Label {
                    Layout.fillWidth: true
                    visible: text.length > 0
                    text: CommentsModel.title
                    textFormat: Text.PlainText
                    color: Theme.textMuted
                    elide: Text.ElideRight
                    font.pixelSize: Theme.baseSize * 0.9
                }
            }

            PageButton {
                text: qsTr("Close")
                onClicked: page.closeRequested()
                Accessible.name: qsTr("Close the comments")
            }
        }

        // Another track has started since. Its comments are a press away,
        // and not fetched until then.
        RowLayout {
            Layout.fillWidth: true
            Layout.leftMargin: Theme.spacing * 3
            Layout.rightMargin: Theme.spacing * 3
            visible: page.movedOn
            spacing: Theme.spacing * 2

            Label {
                Layout.fillWidth: true
                text: qsTr("Now playing: %1").arg(page.playingTitle())
                textFormat: Text.PlainText
                color: Theme.textMuted
                elide: Text.ElideRight
            }

            PageButton {
                text: qsTr("Show its comments")
                onClicked: page.showPlaying()
            }
        }

        // Loading, nothing there, or why not.
        Label {
            Layout.fillWidth: true
            Layout.leftMargin: Theme.spacing * 3
            Layout.rightMargin: Theme.spacing * 3
            visible: text.length > 0
            wrapMode: Text.WordWrap
            textFormat: Text.PlainText
            color: CommentsModel.error.length > 0 ? Theme.danger : Theme.textMuted
            text: {
                if (CommentsModel.error.length > 0)
                    return qsTr("The comments could not be read: %1").arg(CommentsModel.error);
                if (CommentsModel.busy)
                    return qsTr("Loading...");
                if (CommentsModel.trackId.length === 0)
                    return qsTr("Play something to read what listeners wrote about it.");
                if (CommentsModel.loaded && list.count === 0)
                    return qsTr("No comments");
                return "";
            }
        }

        PageButton {
            Layout.leftMargin: Theme.spacing * 3
            visible: CommentsModel.error.length > 0
            text: qsTr("Try again")
            onClicked: CommentsModel.reload()
        }

        ListView {
            id: list

            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            model: CommentsModel
            boundsBehavior: Flickable.StopAtBounds
            // How soon a glide after a touchpad swipe comes to rest.
            flickDeceleration: 3500
            // Up and Down go from comment to comment, and Tab goes on to
            // the button under them.
            activeFocusOnTab: count > 0
            keyNavigationEnabled: true
            highlightFollowsCurrentItem: true
            highlightMoveDuration: 0
            Accessible.role: Accessible.List
            Accessible.name: qsTr("Comments")

            // How many comments there were when more were asked for, or
            // -1: the first of the new ones is put at the top of the view
            // when they come, wherever the list would have settled.
            property int moreFrom: -1
            // Whether they were asked for with a key: the keyboard then
            // goes to the first new comment too.
            property bool moreByKey: false

            // The list hears of new rows a moment after the model has
            // them, so the mark is only ever taken back here: by the rows
            // it was made for, or by a list asked for afresh.
            onCountChanged: {
                if (list.count < list.moreFrom)
                    list.moreFrom = -1;
                if (list.moreFrom < 0 || list.count <= list.moreFrom)
                    return;
                const first = list.moreFrom;
                list.moreFrom = -1;
                Qt.callLater(() => {
                    // The button that was pressed is now far below, and
                    // nothing is to bring it back into view.
                    scroller.placed.stop();
                    list.currentIndex = first;
                    list.positionViewAtIndex(first, ListView.Beginning);
                    if (list.moreByKey && list.currentItem)
                        list.currentItem.forceActiveFocus(Qt.TabFocusReason);
                });
            }

            // A list that has just been filled has no current row, and
            // the keyboard's place is drawn on the current row.
            onActiveFocusChanged: {
                if (list.activeFocus && list.currentIndex < 0 && list.count > 0)
                    list.currentIndex = 0;
            }

            delegate: Item {
                id: comment

                required property int index
                required property string author
                required property string text
                required property string published
                required property string likes
                required property string replies
                required property string avatar
                required property bool byArtist

                // When it was written, how many liked it and how many
                // answered, whichever of those there are.
                readonly property string facts: [comment.published, comment.likes, comment.replies].filter(part => part.length > 0).join(" \u2022 ")

                // Only keys bring the keyboard to a comment: a click gives
                // it to nothing in the list. The window asks this of
                // whatever has the keyboard, to know whether to hand it on
                // to the page underneath when the comments are closed.
                readonly property bool keyboardLed: true

                width: ListView.view.width
                implicitHeight: body.implicitHeight + Theme.spacing * 3
                Accessible.role: Accessible.ListItem
                Accessible.name: qsTr("%1 wrote: %2").arg(comment.author).arg(comment.text)
                Accessible.description: comment.facts

                // The keyboard's place in the list.
                Rectangle {
                    anchors.fill: parent
                    anchors.leftMargin: Theme.spacing * 1.5
                    anchors.rightMargin: Theme.spacing * 1.5
                    radius: Theme.radius
                    visible: list.activeFocus && list.currentIndex === comment.index
                    color: Theme.surface
                    border.width: 2
                    border.color: Theme.accent
                }

                RowLayout {
                    id: body

                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.top: parent.top
                    anchors.leftMargin: Theme.spacing * 3
                    anchors.rightMargin: Theme.spacing * 3
                    anchors.topMargin: Theme.spacing * 1.5
                    spacing: Theme.spacing * 2

                    // The writer's picture, or the first letter of their
                    // name while it loads and when there is none.
                    CoverArt {
                        id: face

                        Layout.alignment: Qt.AlignTop
                        Layout.preferredWidth: Theme.baseSize * 2.4
                        Layout.preferredHeight: Theme.baseSize * 2.4
                        source: comment.avatar

                        Label {
                            anchors.centerIn: parent
                            visible: !face.loaded
                            text: comment.author.replace(/^@/, "").charAt(0).toUpperCase()
                            textFormat: Text.PlainText
                            color: Theme.textMuted
                            font.weight: Font.DemiBold
                        }
                    }

                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: Theme.spacing / 2

                        RowLayout {
                            Layout.fillWidth: true
                            spacing: Theme.spacing

                            Label {
                                // Of the row's own width, so a long
                                // name leaves room for the age.
                                Layout.maximumWidth: comment.width * 0.5
                                text: comment.author
                                textFormat: Text.PlainText
                                color: Theme.text
                                elide: Text.ElideRight
                                font.pixelSize: Theme.baseSize * 0.9
                                font.weight: Font.DemiBold
                            }

                            // Whoever made the track wrote this one.
                            Label {
                                textFormat: Text.PlainText
                                visible: comment.byArtist
                                leftPadding: Theme.spacing
                                rightPadding: Theme.spacing
                                text: qsTr("Artist")
                                color: Theme.textMuted
                                font.pixelSize: Theme.baseSize * 0.7
                                font.weight: Font.DemiBold

                                background: Rectangle {
                                    radius: Theme.radius / 3
                                    color: Theme.border
                                }
                            }

                            Label {
                                Layout.fillWidth: true
                                text: comment.published
                                textFormat: Text.PlainText
                                color: Theme.textMuted
                                elide: Text.ElideRight
                                font.pixelSize: Theme.baseSize * 0.85
                            }
                        }

                        Label {
                            Layout.fillWidth: true
                            text: comment.text
                            textFormat: Text.PlainText
                            color: Theme.text
                            wrapMode: Text.Wrap
                            // A comment in a right-to-left script stays
                            // in the column.
                            horizontalAlignment: Text.AlignLeft
                        }

                        Label {
                            Layout.fillWidth: true
                            visible: text.length > 0
                            text: [comment.likes, comment.replies].filter(part => part.length > 0).join(" \u2022 ")
                            textFormat: Text.PlainText
                            color: Theme.textMuted
                            elide: Text.ElideRight
                            font.pixelSize: Theme.baseSize * 0.85
                        }
                    }
                }
            }

            // The way to the comments after these, and why they could not
            // be had when they could not.
            footer: ColumnLayout {
                width: list.width
                spacing: Theme.spacing

                Label {
                    Layout.fillWidth: true
                    Layout.topMargin: Theme.spacing
                    Layout.leftMargin: Theme.spacing * 3
                    Layout.rightMargin: Theme.spacing * 3
                    visible: CommentsModel.moreError.length > 0
                    text: qsTr("More comments could not be read: %1").arg(CommentsModel.moreError)
                    textFormat: Text.PlainText
                    wrapMode: Text.WordWrap
                    color: Theme.danger
                }

                PageButton {
                    Layout.topMargin: Theme.spacing
                    Layout.leftMargin: Theme.spacing * 3
                    Layout.bottomMargin: Theme.spacing * 3
                    visible: CommentsModel.hasMore
                    // Never disabled while it loads: a control that loses
                    // the keyboard hands it to the list, which goes back
                    // to its current row, the first, and the new comments
                    // would arrive out of sight. A second press is
                    // ignored by the model.
                    text: CommentsModel.loadingMore ? qsTr("Loading...") : CommentsModel.moreError.length > 0 ? qsTr("Try again") : qsTr("More")
                    Accessible.name: CommentsModel.moreError.length > 0 ? qsTr("Try again to read more comments") : qsTr("More comments")
                    onClicked: {
                        if (!CommentsModel.loadingMore) {
                            list.moreFrom = list.count;
                            list.moreByKey = visualFocus;
                        }
                        CommentsModel.more();
                    }
                    // Reached with Tab it may be far below what is on
                    // show: the end of the list comes into view with it.
                    onActiveFocusChanged: {
                        if (activeFocus)
                            list.positionViewAtEnd();
                    }
                }
            }

            ScrollBar.vertical: ScrollBar {
                policy: ScrollBar.AsNeeded
            }

            WheelScroll {
                id: scroller

                view: list
            }
        }
    }
}
