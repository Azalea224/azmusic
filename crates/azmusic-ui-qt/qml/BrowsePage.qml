// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// An album, an artist, a playlist or a podcast: what it is at the top,
// then what it holds. The page itself is the `PageModel` singleton; this
// draws it. Home, explore, the library and a mood or genre are drawn the
// same way under a plain heading; the list of moods and genres is a grid
// of buttons (`CategoryGrid`) in place of the rows.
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
    // Sent when the user asks for a new playlist; `trackId` is a track to
    // put in it, or empty.
    signal newPlaylistRequested(string trackId)
    // Sent when the user asks to rename or to delete the playlist that is
    // open, which is one of their own.
    signal renamePlaylistRequested(string id, string title)
    signal deletePlaylistRequested(string id, string title)
    // Sent when the user asks for a new offline playlist. `origin` says
    // what it starts with: "page" for the track with `trackId` on `row`,
    // "copy" for every track of this page, "empty" for nothing. `title`
    // is one to start from, or empty.
    signal offlinePlaylistRequested(string origin, int row, string trackId, string title)

    // Whether there is anywhere to go back to.
    property bool canLeave: true

    // An album's tracks are numbered; everything else leads with a picture.
    readonly property bool numbered: PageModel.kind === "album"

    // Home, explore and the library have a heading; an album, an artist
    // or a playlist has a picture and its details.
    readonly property bool plain: PageModel.kind === "home" || PageModel.kind === "explore" || PageModel.kind === "library" || page.grid || PageModel.kind === "category"

    // The moods and genres are a grid of buttons at the top of the page,
    // not rows of the list.
    readonly property bool grid: PageModel.kind === "moods"

    // Whether the page is a playlist of the user's own, to rename or
    // delete. A playlist nobody said is theirs is left alone.
    // An offline playlist is the user's own with nobody signed in
    // anywhere.
    // Whether the open page is a podcast that can be followed here. A
    // show whose page could not be read is still let go of, where the
    // list that led here said it is followed.
    readonly property bool followable: PageModel.kind === "podcast" && PageModel.canSubscribe && !PageModel.busy && (PageModel.error.length === 0 || PageModel.subscribed)
    readonly property bool ownPlaylist: PageModel.kind === "playlist" && PageModel.editable && (Account.state === "in" || page.offlinePlaylist)

    // Whether the source on show is the one that lists what was saved
    // and the offline playlists, and whether the open page is one of
    // those playlists.
    readonly property bool offlineSource: Offline.available && Sources.current === Offline.sourceId
    readonly property bool offlinePlaylist: PageModel.kind === "playlist" && Offline.available && PageModel.pageId.split(":")[0] === Offline.sourceId

    // Whether the songs of the open page can be saved to play offline:
    // an album's or a playlist's of a source that saves, the songs of
    // such a source's library, or an offline playlist's while any source
    // saves, since it mixes them.
    readonly property bool savable: {
        if (!Offline.available || !PageModel.playable)
            return false;
        if (page.offlinePlaylist)
            return Sources.savable.length > 0;
        if (PageModel.kind === "album" || PageModel.kind === "playlist")
            return Sources.savable.indexOf(PageModel.pageId.split(":")[0]) >= 0;
        return PageModel.kind === "library" && !page.offlineSource && Sources.savable.indexOf(Sources.current) >= 0;
    }

    // Saves every song of the page that can be and is not yet. The line
    // in the sidebar says how that goes; this only says when there was
    // nothing to ask for.
    function saveAll() {
        if (PageModel.saveAll() === 0)
            App.say(qsTr("Every song here that can be saved is saved or waiting already."));
    }

    // Gives the keyboard to the rows, or to the list to hand on to them
    // when they arrive.
    function takeFocus() {
        scroller.takeKeyboard();
    }

    // What the parts of a library are called, by the names
    // `PageModel.open` takes. Which of them a source has, and in which
    // order, is the source's to say: `Sources.librarySections`.
    readonly property var sectionNames: ({
            "playlists": qsTr("Playlists"),
            "songs": qsTr("Songs"),
            "albums": qsTr("Albums"),
            "artists": qsTr("Artists"),
            "liked": qsTr("Liked"),
            "history": qsTr("History"),
            "podcasts": qsTr("Podcasts"),
            "uploads": qsTr("Uploads")
        })

    // Whether a part the source has is offered right now. The listener's
    // own uploads are there only for a listener: signed out there is
    // nobody whose they could be.
    function offered(name) {
        return name !== "uploads" || Account.state === "in";
    }

    // What the source on show calls its categories: a server's folders,
    // say. One that says nothing has the moods and genres of a music
    // service.
    readonly property string categoriesName: Sources.categoriesName.length > 0 ? Sources.categoriesName : qsTr("Moods & genres")

    // The "back" button some mice have.
    TapHandler {
        acceptedButtons: Qt.BackButton
        onTapped: page.backRequested()
    }

    ListView {
        id: rows

        anchors.fill: parent
        clip: true
        model: page.grid ? null : PageModel
        reuseItems: true
        boundsBehavior: Flickable.StopAtBounds
        // How soon a glide after a touchpad swipe comes to rest.
        flickDeceleration: 3500
        Accessible.role: Accessible.List
        Accessible.name: PageModel.title
        // The row the keyboard is on is brought into view at once.
        highlightMoveDuration: 0
        // Another page starts at its first row: `WheelScroll` puts the
        // list on it once there is one.
        Connections {
            target: PageModel

            function onModelReset() {
                rows.currentIndex = -1;
                // Its entries go by the row's number, and the rows are
                // other rows now.
                rowMenu.close();
            }

            function onRowsRemoved() {
                rowMenu.close();
            }

            // The server gives its playlists, so the ones a song can be
            // put in are to be had too, if they were not before.
            function onBusyChanged() {
                if (!PageModel.busy && PageModel.error.length === 0 && PageModel.kind === "library" && PageModel.section === "playlists")
                    Account.retryPlaylists();
            }
        }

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
                    textFormat: Text.PlainText
                    Layout.fillWidth: true
                    // A mood or genre is called what the service calls it,
                    // which is not known until its page has come.
                    text: PageModel.kind === "home" ? qsTr("Home") : PageModel.kind === "explore" ? qsTr("Explore") : page.grid || (PageModel.kind === "category" && PageModel.title.length === 0) ? page.categoriesName : PageModel.kind === "category" ? PageModel.title : qsTr("Library")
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
                        model: Sources.librarySections

                        PageButton {
                            required property string modelData

                            text: page.sectionNames[modelData] ?? ""
                            visible: page.offered(modelData)
                            primary: PageModel.section === modelData
                            onClicked: PageModel.open("library", modelData)
                            Accessible.role: Accessible.PageTab
                        }
                    }
                }

                // The way to the moods and genres, for a service that
                // has them, called what its categories are.
                PageButton {
                    visible: PageModel.kind === "explore" && PageModel.hasMoods
                    text: page.categoriesName
                    onClicked: {
                        // Reached with the keyboard, the page it opens
                        // takes the keyboard's place over.
                        moods.focusPending = visualFocus;
                        PageModel.open("moods", "");
                    }
                }

                // An offline playlist needs no account: it is made on
                // this computer, and asks for a title only.
                PageButton {
                    visible: PageModel.kind === "library" && PageModel.section === "playlists" && ((Account.state === "in" && Account.editsPlaylists) || page.offlineSource)
                    text: qsTr("New playlist")
                    onClicked: {
                        if (page.offlineSource)
                            page.offlinePlaylistRequested("empty", -1, "", "");
                        else
                            page.newPlaylistRequested("");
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

                    PageButton {
                        visible: page.savable
                        text: qsTr("Save for offline")
                        Accessible.name: qsTr("Save these songs to play offline")
                        onClicked: page.saveAll()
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
                        textFormat: Text.PlainText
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
                        textFormat: Text.PlainText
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

                    // A row that goes on to a second line where the
                    // window is too narrow for all of it.
                    Flow {
                        Layout.fillWidth: true
                        Layout.topMargin: Theme.spacing
                        visible: PageModel.playable || page.followable
                        spacing: Theme.spacing

                        PageButton {
                            visible: PageModel.playable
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
                            visible: PageModel.playable
                            text: qsTr("Add to queue")
                            onClicked: PageModel.enqueueAll()
                        }

                        // A show is followed at a source that keeps a
                        // list of them, and let go of from here too.
                        PageButton {
                            visible: page.followable
                            text: PageModel.subscribed ? qsTr("Following") : qsTr("Follow")
                            Accessible.name: PageModel.subscribed ? qsTr("Stop following this podcast") : qsTr("Follow this podcast")
                            onClicked: PageModel.follow(!PageModel.subscribed)
                        }

                        PageButton {
                            visible: page.savable && (PageModel.kind === "album" || PageModel.kind === "playlist")
                            text: qsTr("Save for offline")
                            Accessible.name: qsTr("Save these songs to play offline")
                            onClicked: page.saveAll()
                        }

                        // Songs of any source go into an offline
                        // playlist; an offline playlist is one already.
                        PageButton {
                            visible: Offline.available && !page.offlinePlaylist && (PageModel.kind === "album" || PageModel.kind === "playlist")
                            text: qsTr("Copy to offline playlist")
                            Accessible.name: qsTr("Copy these songs to a new offline playlist")
                            onClicked: page.offlinePlaylistRequested("copy", -1, "", PageModel.title)
                        }
                    }

                    // There for an empty playlist too, which has nothing
                    // to play.
                    RowLayout {
                        visible: page.ownPlaylist && !PageModel.busy && PageModel.error.length === 0
                        spacing: Theme.spacing

                        PageButton {
                            text: qsTr("Rename")
                            onClicked: page.renamePlaylistRequested(PageModel.pageId, PageModel.title)
                            Accessible.name: qsTr("Rename this playlist")
                        }

                        PageButton {
                            text: qsTr("Delete")
                            onClicked: page.deletePlaylistRequested(PageModel.pageId, PageModel.title)
                            Accessible.name: qsTr("Delete this playlist")
                        }
                    }
                }
            }

            Label {
                textFormat: Text.PlainText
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
                    if ((page.grid ? PageModel.groups.length : rows.count) === 0 && PageModel.kind.length > 0)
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

            CategoryGrid {
                id: moods

                Layout.fillWidth: true
                Layout.leftMargin: Theme.spacing * 3
                Layout.rightMargin: Theme.spacing * 3
                visible: page.grid
                view: rows
                onOpened: id => PageModel.open("category", id)
            }
        }

        section.property: "section"
        section.delegate: SectionHeading {}

        delegate: ItemRow {
            id: listed

            width: ListView.view.width
            showArt: !page.numbered
            current: kind === "track" && Player.hasTrack && Player.trackId === trackId
            onActivated: {
                if (kind === "track")
                    PageModel.play(index);
                else
                    PageModel.open(kind, pageId);
            }
            onMenuRequested: byKey => rowMenu.openFor(index, trackId, artistId, albumId, liked, disliked, byKey ? listed : null)
        }

        ScrollBar.vertical: ScrollBar {
            policy: ScrollBar.AsNeeded
        }

        WheelScroll {
            id: scroller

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
        onNewPlaylistRequested: trackId => page.newPlaylistRequested(trackId)
        onSaveRequested: row => PageModel.saveRow(row)
        onOfflineAddRequested: (row, trackId, playlistId) => PageModel.addRowToOffline(row, trackId, playlistId)
        onNewOfflinePlaylistRequested: (row, trackId) => page.offlinePlaylistRequested("page", row, trackId, "")
    }
}
