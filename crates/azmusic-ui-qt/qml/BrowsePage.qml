// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// An album, an artist, a playlist or a podcast: what it is at the top,
// then what it holds. The page itself is the `PageModel` singleton; this
// draws it.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

Item {
    id: page

    // Sent when the user asks to go back.
    signal backRequested
    // Sent when the user asks to sign in, from a page that needs it.
    signal signInRequested

    // Whether there is anywhere to go back to.
    property bool canLeave: true

    // An album's tracks are numbered; everything else leads with a picture.
    readonly property bool numbered: PageModel.kind === "album"

    // Home, explore and the library have a heading; an album, an artist
    // or a playlist has a picture and its details.
    readonly property bool plain: PageModel.kind === "home" || PageModel.kind === "explore" || PageModel.kind === "library"

    // The parts of the library, by the names `PageModel.open` takes.
    readonly property var librarySections: [
        {
            "name": "playlists",
            "text": qsTr("Playlists")
        },
        {
            "name": "songs",
            "text": qsTr("Songs")
        },
        {
            "name": "albums",
            "text": qsTr("Albums")
        },
        {
            "name": "artists",
            "text": qsTr("Artists")
        },
        {
            "name": "liked",
            "text": qsTr("Liked")
        },
        {
            "name": "history",
            "text": qsTr("History")
        },
        {
            "name": "podcasts",
            "text": qsTr("Podcasts")
        },
        {
            "name": "uploads",
            "text": qsTr("Uploads")
        }
    ]

    // Whether a part of the library is offered. One the service does not
    // have is not, and the listener's own uploads are there only for a
    // listener: signed out there is nobody whose they could be.
    function offered(name) {
        if (!PageModel.offers(name))
            return false;
        return name !== "uploads" || Account.state === "in";
    }

    // The "back" button some mice have.
    TapHandler {
        acceptedButtons: Qt.BackButton
        onTapped: page.backRequested()
    }

    ListView {
        id: rows

        anchors.fill: parent
        clip: true
        model: PageModel
        reuseItems: true
        boundsBehavior: Flickable.StopAtBounds
        // How soon a glide after a touchpad swipe comes to rest.
        flickDeceleration: 3500
        Accessible.role: Accessible.List
        Accessible.name: PageModel.title

        header: ColumnLayout {
            width: rows.width
            spacing: 0

            TransportButton {
                Layout.topMargin: Theme.spacing * 2
                Layout.leftMargin: Theme.spacing * 2
                visible: page.canLeave
                glyph: "back"
                subtle: true
                onClicked: page.backRequested()
                Accessible.name: qsTr("Back")
                ToolTip.visible: hovered
                ToolTip.delay: 600
                ToolTip.text: qsTr("Back")
            }

            // Home, explore and the library: a heading, and for the library
            // its parts.
            ColumnLayout {
                Layout.fillWidth: true
                Layout.margins: Theme.spacing * 3
                Layout.bottomMargin: Theme.spacing * 2
                visible: page.plain
                spacing: Theme.spacing * 2

                Label {
                    Layout.fillWidth: true
                    text: PageModel.kind === "home" ? qsTr("Home") : PageModel.kind === "explore" ? qsTr("Explore") : qsTr("Library")
                    color: Theme.text
                    font.pixelSize: Theme.baseSize * 2
                    font.weight: Font.Bold
                    Accessible.role: Accessible.Heading
                }

                Flow {
                    Layout.fillWidth: true
                    visible: PageModel.kind === "library"
                    spacing: Theme.spacing

                    Repeater {
                        model: page.librarySections

                        PageButton {
                            required property var modelData

                            text: modelData.text
                            visible: page.offered(modelData.name)
                            primary: PageModel.section === modelData.name
                            onClicked: PageModel.open("library", modelData.name)
                            Accessible.role: Accessible.PageTab
                        }
                    }
                }

                RowLayout {
                    visible: PageModel.kind === "library" && PageModel.playable
                    spacing: Theme.spacing

                    PageButton {
                        text: qsTr("Play")
                        onClicked: PageModel.playAll(false)
                    }

                    PageButton {
                        text: qsTr("Shuffle")
                        onClicked: PageModel.playAll(true)
                    }
                }
            }

            RowLayout {
                Layout.fillWidth: true
                Layout.margins: Theme.spacing * 3
                Layout.topMargin: Theme.spacing
                visible: !page.plain
                spacing: Theme.spacing * 3

                CoverArt {
                    Layout.preferredWidth: Theme.baseSize * 11
                    Layout.preferredHeight: Theme.baseSize * 11
                    radius: Theme.radius
                    source: PageModel.art
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    Layout.alignment: Qt.AlignBottom
                    spacing: Theme.spacing

                    Label {
                        Layout.fillWidth: true
                        text: PageModel.title
                        color: Theme.text
                        wrapMode: Text.WordWrap
                        maximumLineCount: 3
                        elide: Text.ElideRight
                        font.pixelSize: Theme.baseSize * 2
                        font.weight: Font.Bold
                        Accessible.role: Accessible.Heading
                    }

                    Label {
                        Layout.fillWidth: true
                        visible: text.length > 0
                        text: PageModel.subtitle
                        color: Theme.textMuted
                        wrapMode: Text.WordWrap
                    }

                    // What a podcast says about itself, in its own words:
                    // drawn as plain text, and cut after a few lines.
                    Label {
                        Layout.fillWidth: true
                        visible: text.length > 0
                        text: PageModel.description
                        textFormat: Text.PlainText
                        color: Theme.textMuted
                        wrapMode: Text.WordWrap
                        maximumLineCount: 4
                        elide: Text.ElideRight
                        font.pixelSize: Theme.baseSize * 0.9
                        Accessible.name: PageModel.description
                    }

                    RowLayout {
                        Layout.topMargin: Theme.spacing
                        visible: PageModel.playable
                        spacing: Theme.spacing

                        PageButton {
                            text: qsTr("Play")
                            primary: true
                            onClicked: PageModel.playAll(false)
                        }

                        PageButton {
                            // Episodes are heard in order.
                            visible: PageModel.kind !== "podcast"
                            text: qsTr("Shuffle")
                            onClicked: PageModel.playAll(true)
                        }

                        PageButton {
                            text: qsTr("Add to queue")
                            onClicked: PageModel.enqueueAll()
                        }
                    }
                }
            }

            Label {
                Layout.fillWidth: true
                Layout.leftMargin: Theme.spacing * 3
                Layout.rightMargin: Theme.spacing * 3
                Layout.bottomMargin: Theme.spacing * 2
                visible: text.length > 0
                wrapMode: Text.WordWrap
                color: PageModel.error.length > 0 && !PageModel.needsSignIn ? Theme.danger : Theme.textMuted
                text: {
                    if (PageModel.needsSignIn)
                        return Account.state === "expired" ? qsTr("Your sign-in is no longer accepted. Sign in again to see this.") : qsTr("Sign in to see this.");
                    if (PageModel.error.length > 0)
                        return qsTr("This page could not be opened: %1").arg(PageModel.error);
                    if (PageModel.busy)
                        return qsTr("Loading...");
                    if (rows.count === 0 && PageModel.kind.length > 0)
                        return qsTr("There is nothing here.");
                    return "";
                }
            }

            PageButton {
                Layout.leftMargin: Theme.spacing * 3
                Layout.bottomMargin: Theme.spacing * 2
                visible: PageModel.error.length > 0 && !PageModel.needsSignIn
                text: qsTr("Try again")
                onClicked: PageModel.reload()
            }

            PageButton {
                Layout.leftMargin: Theme.spacing * 3
                Layout.bottomMargin: Theme.spacing * 2
                visible: PageModel.needsSignIn && Account.available
                primary: true
                text: Account.state === "expired" ? qsTr("Sign in again") : qsTr("Sign in")
                onClicked: page.signInRequested()
            }
        }

        section.property: "section"
        section.delegate: SectionHeading {}

        delegate: ItemRow {
            width: ListView.view.width
            showArt: !page.numbered
            current: kind === "track" && Player.hasTrack && Player.trackId === trackId
            onActivated: {
                if (kind === "track")
                    PageModel.play(index);
                else
                    PageModel.open(kind, pageId);
            }
            onMenuRequested: rowMenu.openFor(index, trackId, artistId, albumId, liked)
        }

        ScrollBar.vertical: ScrollBar {
            policy: ScrollBar.AsNeeded
        }

        WheelScroll {
            view: rows
        }
    }

    TrackMenu {
        id: rowMenu

        playlistId: PageModel.kind === "playlist" && PageModel.editable ? PageModel.pageId : ""
        onPlayNextRequested: row => PageModel.playNext(row)
        onEnqueueRequested: row => PageModel.enqueue(row)
        onRadioRequested: row => PageModel.startRadio(row)
        onPageRequested: (kind, id) => PageModel.open(kind, id)
    }
}
