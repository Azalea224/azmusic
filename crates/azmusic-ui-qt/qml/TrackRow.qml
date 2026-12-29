// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// One track in a list. The properties marked `required` are filled in from
// the model's roles of the same names.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

ItemDelegate {
    id: row

    required property int index
    required property string title
    required property string artists
    required property string duration
    required property bool explicit

    // Whether this is the track that is playing.
    property bool current: false

    // Whether the row leads with a picture instead of its place in the
    // list, and the picture's address.
    property bool showArt: false
    property string artSource: ""
    // The icon in place of a picture there is none of.
    property string artGlyph: "music"

    // Whether there is a menu of things to do with the row.
    property bool hasMenu: true

    // Whether the row can be moved up and down its list, and taken out
    // of it.
    property bool movable: false

    // A third line, under the artists: what an episode of a podcast is
    // about. Empty for a row that has none, which is then no taller.
    property string detailLine: ""

    // Whether the row has buttons for liking and disliking its track,
    // and whether the track is liked or disliked. It is never both.
    property bool canLike: false
    property bool isLiked: false
    property bool isDisliked: false

    // How the row's track stands with being saved to play offline:
    // "saved", "waiting", "saving" or "failed" put a small mark before
    // its artists, and anything else none.
    property string savedMark: ""
    // Why the track could not be saved, for a mark that says so; empty
    // otherwise.
    property string savedWhy: ""
    // What the mark means, in words; empty when there is no mark.
    readonly property string savedWords: {
        switch (row.savedMark) {
        case "saved":
            return qsTr("Saved to play offline");
        case "saving":
            return qsTr("Being saved to play offline");
        case "waiting":
            return qsTr("Waiting to be saved");
        case "failed":
            return qsTr("Could not be saved");
        default:
            return "";
        }
    }

    // Whether there is too little width for more than the title and what
    // everybody needs beside it.
    readonly property bool narrow: row.width < Theme.baseSize * 36

    // Whether the pointer is on the row, its buttons included.
    readonly property bool pointedAt: row.hovered || heart.hovered || dislike.hovered || more.hovered

    // Sent when the user picks this track, by mouse or keyboard.
    signal activated
    // Sent when the user asks what else can be done with this track: the
    // button at the end of the row, a right click, the Menu key or
    // Shift+F10. `byKey` says it was a key, and the menu then belongs by
    // the row and not by the pointer, wherever that is.
    signal menuRequested(bool byKey)
    // Sent when the user asks to move the row with Alt+Up or Alt+Down:
    // `by` is -1 for up and 1 for down.
    signal moveRequested(int by)
    // Sent when the user asks to take the row out of its list, with
    // Delete.
    signal removeRequested
    // Sent when the user presses the like button.
    signal likeToggled
    // Sent when the user presses the dislike button.
    signal dislikeToggled

    // The row a menu is of becomes the one the keyboard is on in its
    // list, for the menu, and any window it opens, to hand it back to.
    function askForMenu(byKey) {
        const view = row.ListView.view;
        if (view)
            view.currentIndex = row.index;
        row.menuRequested(byKey);
    }

    implicitHeight: Math.round(Theme.baseSize * (row.detailLine.length > 0 ? 5.2 : 4))
    leftPadding: Theme.spacing * 3
    rightPadding: Theme.spacing * 2
    // All of the height is for what the row holds, which stands in the
    // middle of it: a control's own padding would leave less than the
    // picture is high, and push everything down.
    topPadding: 0
    bottomPadding: 0
    Accessible.name: row.current ? qsTr("%1 by %2, playing").arg(row.title).arg(row.artists) : qsTr("%1 by %2").arg(row.title).arg(row.artists)
    Accessible.description: row.savedWords

    // A list is one stop for Tab, on the row the keyboard was last on;
    // the arrow keys go from row to row. A click does not give a row the
    // keyboard, so a row that has it was gone to with the keyboard, and
    // shows it.
    focusPolicy: row.ListView.isCurrentItem || row.activeFocus ? Qt.TabFocus : Qt.NoFocus

    onClicked: row.activated()

    // Up and Down are the list's own. Space is play and pause, as it is
    // everywhere: see Shortcuts.qml.
    Keys.onPressed: event => {
        const view = row.ListView.view;
        // A page is the rows in sight, less one to keep the place by.
        const page = view ? Math.max(1, Math.floor(view.height / row.height) - 1) : 1;
        const alt = (event.modifiers & Qt.AltModifier) !== 0;
        const shift = (event.modifiers & Qt.ShiftModifier) !== 0;
        if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
            row.activated();
        } else if (event.key === Qt.Key_Menu || (event.key === Qt.Key_F10 && shift)) {
            if (row.hasMenu)
                row.askForMenu(true);
        } else if (alt && row.movable && (event.key === Qt.Key_Up || event.key === Qt.Key_Down)) {
            row.moveRequested(event.key === Qt.Key_Up ? -1 : 1);
        } else if (row.movable && event.key === Qt.Key_Delete) {
            row.removeRequested();
        } else if (!view) {
            return;
        } else if (event.key === Qt.Key_Home) {
            view.currentIndex = 0;
        } else if (event.key === Qt.Key_End) {
            view.currentIndex = view.count - 1;
        } else if (event.key === Qt.Key_PageUp) {
            view.currentIndex = Math.max(0, row.index - page);
        } else if (event.key === Qt.Key_PageDown) {
            view.currentIndex = Math.min(view.count - 1, row.index + page);
        } else {
            return;
        }
        event.accepted = true;
        // However far that was, the row is shown at once; and if the
        // keyboard was already on it, out of sight, it is brought back.
        if (view)
            view.positionViewAtIndex(view.currentIndex, ListView.Contain);
    }

    TapHandler {
        acceptedButtons: Qt.RightButton
        enabled: row.hasMenu
        onTapped: row.askForMenu(false)
    }

    background: Rectangle {
        color: row.down || row.pointedAt || row.activeFocus ? Theme.surfaceRaised : row.current ? Theme.surface : "transparent"
        border.width: row.activeFocus ? 2 : 0
        border.color: Theme.text
    }

    // From left to right: the picture or the number, the words, and then
    // the heart, the length and the menu, which are as wide on every row
    // and so stand one under the other down the list. What few rows have
    // is made for those alone (`Loader`): an icon out of sight takes its
    // memory all the same, and there are dozens of rows.
    contentItem: RowLayout {
        spacing: 0

        CoverArt {
            visible: row.showArt
            Layout.preferredWidth: Math.round(Theme.baseSize * 2.9)
            Layout.preferredHeight: Math.round(Theme.baseSize * 2.9)
            source: row.showArt ? row.artSource : ""
            // Under the play mark there would be two icons.
            glyph: row.showArt && !row.current ? row.artGlyph : ""

            // The play mark goes over the picture of the track that is
            // playing.
            Loader {
                anchors.fill: parent
                active: row.current && row.showArt

                sourceComponent: Item {
                    Rectangle {
                        anchors.fill: parent
                        color: Theme.background
                        opacity: 0.6
                    }

                    Icon {
                        anchors.centerIn: parent
                        glyph: "play"
                        ink: Theme.accent
                    }
                }
            }
        }

        // The position in the list, or a play mark on the track that is
        // playing. It takes the picture's room, so that titles start at
        // the same place on every page.
        Loader {
            visible: active
            active: !row.showArt
            Layout.preferredWidth: Math.round(Theme.baseSize * 2.9)
            Layout.fillHeight: true

            sourceComponent: Item {
                Label {
                    textFormat: Text.PlainText
                    anchors.fill: parent
                    visible: !row.current
                    text: row.index + 1
                    color: Theme.textMuted
                    horizontalAlignment: Text.AlignRight
                    verticalAlignment: Text.AlignVCenter
                    font.pixelSize: Sizes.small
                }

                Loader {
                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter
                    active: row.current

                    sourceComponent: Icon {
                        small: true
                        glyph: "play"
                        ink: Theme.accent
                    }
                }
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            Layout.leftMargin: Theme.spacing * 2
            Layout.rightMargin: Theme.spacing
            spacing: Theme.spacing / 4

            Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                text: row.title
                color: Theme.text
                font.weight: row.current ? Font.DemiBold : Font.Normal
                elide: Text.ElideRight
                // A title in a right-to-left script stays in the column.
                horizontalAlignment: Text.AlignLeft
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: Theme.spacing * 0.75

                // Whether the track is saved to play offline, or on its
                // way to be: a small mark, told apart by its shape and
                // said in words to whoever points at it or cannot see it.
                // It stands before the artists, where it moves nothing
                // but them.
                Loader {
                    visible: active
                    active: row.savedWords.length > 0

                    sourceComponent: Icon {
                        small: true
                        glyph: row.savedMark === "saved" ? "saved" : row.savedMark === "failed" ? "save-failed" : "saving"
                        ink: Theme.textMuted
                        Accessible.role: Accessible.StaticText
                        Accessible.name: row.savedWords

                        HoverHandler {
                            id: overSaved
                        }

                        ToolTip.visible: overSaved.hovered
                        ToolTip.delay: 600
                        ToolTip.text: row.savedWhy.length > 0 ? qsTr("Could not be saved: %1").arg(row.savedWhy) : row.savedWords
                    }
                }

                Label {
                    textFormat: Text.PlainText
                    visible: row.explicit
                    leftPadding: Theme.spacing / 2
                    rightPadding: Theme.spacing / 2
                    text: qsTr("E")
                    color: Theme.textMuted
                    font.pixelSize: Theme.baseSize * 0.7
                    font.weight: Font.DemiBold
                    Accessible.name: qsTr("Explicit")

                    background: Rectangle {
                        radius: Theme.radius / 3
                        color: Theme.border
                    }
                }

                Label {
                    textFormat: Text.PlainText
                    Layout.fillWidth: true
                    text: row.artists
                    color: Theme.textMuted
                    elide: Text.ElideRight
                    font.pixelSize: Sizes.small
                    horizontalAlignment: Text.AlignLeft
                }
            }

            // The show's own words about the episode: plain text.
            Label {
                Layout.fillWidth: true
                visible: row.detailLine.length > 0
                text: row.detailLine
                textFormat: Text.PlainText
                color: Theme.textMuted
                elide: Text.ElideRight
                font.pixelSize: Sizes.small
                horizontalAlignment: Text.AlignLeft
            }
        }

        // Kept out of sight until the row is pointed at or the keyboard
        // reaches it, so a list is not a column of thumbs; a dislike that
        // is set always shows, since it is the way to take it back. A
        // narrow row has no room to keep for it: the menu has it too.
        IconButton {
            id: dislike

            visible: row.canLike && (!row.narrow || row.isDisliked)
            glyph: row.isDisliked ? "thumb-down-filled" : "thumb-down"
            subtle: !row.isDisliked
            small: true
            // Not a stop for Tab: a list is one stop, and the row's menu
            // has the dislike for the keyboard.
            focusPolicy: Qt.NoFocus
            opacity: row.isDisliked || row.pointedAt || row.activeFocus ? 1 : 0
            onClicked: row.dislikeToggled()
            says: row.isDisliked ? qsTr("Remove dislike from %1").arg(row.title) : qsTr("Dislike %1").arg(row.title)
            tip: row.isDisliked ? qsTr("Remove dislike") : qsTr("Dislike")
        }

        IconButton {
            id: heart

            visible: row.canLike
            glyph: row.isLiked ? "heart-filled" : "heart"
            subtle: !row.isLiked
            small: true
            // Like the thumb, not a stop for Tab: the menu likes too.
            focusPolicy: Qt.NoFocus
            onClicked: row.likeToggled()
            says: row.isLiked ? qsTr("Remove %1 from liked songs").arg(row.title) : qsTr("Like %1").arg(row.title)
            tip: row.isLiked ? qsTr("Remove from liked songs") : qsTr("Like")
        }

        // The length ends at the same place on every row, in room enough
        // for nearly any song's. An episode's is told in words, hours and
        // all.
        Label {
            id: lasts

            textFormat: Text.PlainText
            Layout.preferredWidth: Math.ceil(Math.max(lasts.implicitWidth, longest.advanceWidth))
            text: row.duration
            color: Theme.textMuted
            horizontalAlignment: Text.AlignRight
            font.pixelSize: Sizes.small

            TextMetrics {
                id: longest

                font: lasts.font
                text: row.detailLine.length > 0 ? "0 hr 00 min" : "00:00"
            }
        }

        IconButton {
            id: more

            Layout.leftMargin: Theme.spacing / 2
            glyph: "more"
            subtle: true
            small: true
            // Kept in the layout when hidden, so lengths stay in a column.
            opacity: row.hasMenu ? 1 : 0
            enabled: row.hasMenu
            // The Menu key does this for the row the keyboard is on.
            focusPolicy: Qt.NoFocus
            onClicked: row.askForMenu(false)
            says: qsTr("More actions for %1").arg(row.title)
            tip: qsTr("More")
        }
    }
}
