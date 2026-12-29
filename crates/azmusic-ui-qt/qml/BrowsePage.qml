// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// An album, an artist, a playlist or a podcast: what it is at the top,
// then what it holds. The page itself is the `PageModel` singleton; this
// draws it. Home, explore, the library and a mood or genre are drawn the
// same way without a picture; the list of moods and genres is a grid of
// buttons (`CategoryGrid`) in place of the rows.
//
// Every page begins alike: its name, what there is to say of it, and one
// row of what can be done with all of it, with a menu for what is wanted
// less often. Songs are rows (`ItemRow`); albums, artists, playlists and
// podcasts are cards, several to a line (`CardLine`).
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import Qt.labs.qmlmodels
import io.github.azalea224.azmusic

Item {
    id: page

    // Sent when the user asks to go back.
    signal backRequested
    // Sent when the user asks to sign in, from a page that needs it.
    signal signInRequested
    // Sent when the user asks to search, or for the settings at the tab
    // with this name, from a page with nothing on it.
    signal searchRequested
    signal settingsRequested(string tab)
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

    // Home, explore and the library have a name only; an album, an artist
    // or a playlist has a picture and its details.
    readonly property bool plain: PageModel.kind === "home" || PageModel.kind === "explore" || PageModel.kind === "library" || page.grid || PageModel.kind === "category"

    // The moods and genres are a grid of buttons at the top of the page,
    // not rows of the list.
    readonly property bool grid: PageModel.kind === "moods"

    // Whether the page has come, whatever is on it.
    readonly property bool there: PageModel.kind.length > 0 && !PageModel.busy && PageModel.error.length === 0

    // Whether the open page is a podcast that can be followed here. A
    // show whose page could not be read is still let go of, where the
    // list that led here said it is followed.
    readonly property bool followable: PageModel.kind === "podcast" && PageModel.canSubscribe && !PageModel.busy && (PageModel.error.length === 0 || PageModel.subscribed)

    // Whether the page is a playlist of the user's own, to rename or
    // delete. A playlist nobody said is theirs is left alone. An offline
    // playlist is the user's own with nobody signed in anywhere.
    readonly property bool ownPlaylist: PageModel.kind === "playlist" && PageModel.editable && (Account.state === "in" || page.offlinePlaylist) && page.there

    // Whether the source on show is the one that lists what was saved
    // and the offline playlists, and whether the open page is one of
    // those playlists.
    readonly property bool offlineSource: Offline.available && Sources.current === Offline.sourceId
    readonly property bool offlinePlaylist: PageModel.kind === "playlist" && Offline.available && PageModel.pageId.split(":")[0] === Offline.sourceId

    // Whether the songs of the open page can be played as one list. Home
    // and Explore are several things to choose from.
    readonly property bool playable: PageModel.playable && (!page.plain || PageModel.kind === "library")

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

    // Songs of any source go into an offline playlist; an offline
    // playlist is one already.
    readonly property bool copyable: page.playable && Offline.available && !page.offlinePlaylist && (PageModel.kind === "album" || PageModel.kind === "playlist")

    // Whether the page lists playlists the user can add one to.
    readonly property bool listsPlaylists: PageModel.kind === "library" && PageModel.section === "playlists"
    readonly property bool makesPlaylists: page.listsPlaylists && ((Account.state === "in" && Account.editsPlaylists) || page.offlineSource)

    // An offline playlist needs no account: it is made on this computer,
    // and asks for a title only.
    function newPlaylist() {
        if (page.offlineSource)
            page.offlinePlaylistRequested("empty", -1, "", "");
        else
            page.newPlaylistRequested("");
    }

    // Saves every song of the page that can be and is not yet. The line
    // in the sidebar says how that goes; this only says when there was
    // nothing to ask for.
    function saveAll() {
        if (PageModel.saveAll() === 0)
            App.say(qsTr("Every song here that can be saved is saved or waiting already."));
    }

    // Gives the keyboard to the rows, or to the list to hand on to them
    // when they arrive. A page with nothing on it has a button instead.
    function takeFocus() {
        page.head = null;
        if (hint.visible && hint.offers) {
            hint.takeKeyboard();
            return;
        }
        scroller.takeKeyboard();
        // With no row to hand it to, a list hands the keyboard to what
        // had it last, which may be a button over the list that nobody
        // is on any more.
        const got = page.Window.activeFocusItem;
        if (page.isIn(got, rows.headerItem)) {
            page.head = null;
            got.focus = false;
        }
    }

    // What in the page's head has the keyboard, and what brought it
    // there. A list hands the keyboard to its current row whenever that
    // changes, as when another part of the library arrives, and the head
    // is in the list: it is handed back unless the user moved it. It is
    // the user who does with Tab, and with Down, which says so by letting
    // go of the head first.
    property Item head: null
    property int headBy: Qt.OtherFocusReason

    function isIn(item, parent) {
        while (item && item !== parent)
            item = item.parent;
        return item !== null;
    }

    // Not a binding to what has the keyboard, which would be changed from
    // inside itself here.
    Connections {
        target: page.Window.window

        function onActiveFocusItemChanged() {
            const now = page.Window.activeFocusItem;
            if (now && page.isIn(now, rows.headerItem)) {
                page.head = now;
                page.headBy = now.focusReason ?? Qt.OtherFocusReason;
                return;
            }
            const before = page.head;
            page.head = null;
            if (!before || !now || !page.isIn(now, rows) || page.isKeys(now.focusReason))
                return;
            // What had it may have gone with the page it was on. A row
            // then shows that it has the keyboard only to who uses it.
            if (before.visible)
                before.forceActiveFocus(page.headBy);
            else if (!page.isKeys(page.headBy))
                rest.forceActiveFocus();
        }
    }

    function isKeys(reason) {
        return reason === Qt.TabFocusReason || reason === Qt.BacktabFocusReason || reason === Qt.ShortcutFocusReason;
    }

    // Where the keyboard rests while nothing on the page has it.
    Item {
        id: rest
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

    // The parts the source on show has that are offered right now. The
    // listener's own uploads are there only for a listener: signed out
    // there is nobody whose they could be.
    readonly property var parts: Sources.librarySections.filter(name => name !== "uploads" || Account.state === "in").map(name => ({
                "name": name,
                "text": page.sectionNames[name] ?? ""
            }))

    // What the source on show calls its categories: a server's folders,
    // say. One that says nothing has the moods and genres of a music
    // service.
    readonly property string categoriesName: Sources.categoriesName.length > 0 ? Sources.categoriesName : qsTr("Moods & genres")

    // The name of the page. A mood or genre is called what the service
    // calls it, which is not known until its page has come.
    readonly property string name: {
        switch (PageModel.kind) {
        case "home":
            return qsTr("Home");
        case "explore":
            return qsTr("Explore");
        case "library":
            return qsTr("Library");
        case "moods":
            return page.categoriesName;
        case "category":
            return PageModel.title.length > 0 ? PageModel.title : page.categoriesName;
        }
        return PageModel.title;
    }

    // The heading a line of the list comes first under, if that has a
    // button to show all of its cards or fewer.
    function headingOver(line) {
        if (line < 0 || line >= rows.count)
            return null;
        if (!rows.itemAtIndex(line))
            rows.positionViewAtIndex(line, ListView.Contain);
        const first = rows.itemAtIndex(line);
        if (!first || first.ListView.section === first.ListView.previousSection)
            return null;
        const shown = rows.contentItem.children;
        for (let i = 0; i < shown.length; i++) {
            const heading = shown[i] as SectionHeading;
            if (heading && heading.visible && heading.foldable && heading.section === first.ListView.section)
                return heading;
        }
        return null;
    }

    // Up or Down from a line to the next, which is the list's own to do,
    // but for what stands between two lines or under the last: gives the
    // keyboard to the button there and says so. From what is over the list Down leads to
    // the row the keyboard was last on.
    function passes(by) {
        if (page.head) {
            if (by > 0)
                page.takeFocus();
            return by > 0;
        }
        const line = by < 0 ? rows.currentIndex : rows.currentIndex + 1;
        const foot = rows.footerItem as ListFoot;
        if (line === rows.count && foot?.offers) {
            foot.takeKeyboard();
            return true;
        }
        const heading = page.headingOver(line);
        if (!heading)
            return false;
        page.under = line;
        heading.takeKeyboard();
        return true;
    }

    // Page Up, Page Down, Home and End from what is over the list, as
    // after a click on a part of the library. A row answers them itself.
    function jumps(event) {
        if (!page.head || rows.count === 0)
            return;
        let line = 0;
        if (event.key === Qt.Key_End)
            line = rows.count - 1;
        else if (event.key === Qt.Key_PageDown)
            line = Math.max(0, rows.indexAt(rows.width / 2, rows.contentY + rows.height - 1));
        else if (event.key !== Qt.Key_Home && event.key !== Qt.Key_PageUp)
            return;
        event.accepted = true;
        rows.currentIndex = line;
        rows.positionViewAtIndex(line, ListView.Contain);
        page.takeFocus();
    }

    // The line under the heading that has the keyboard.
    property int under: 0

    // Goes from a heading's button to the line over it or under it.
    function pass(by) {
        const line = by < 0 ? page.under - 1 : page.under;
        if (line < 0)
            return;
        rows.currentIndex = line;
        rows.positionViewAtIndex(line, ListView.Contain);
        scroller.takeKeyboard();
    }

    // The "back" button some mice have.
    TapHandler {
        acceptedButtons: Qt.BackButton
        onTapped: page.backRequested()
    }

    CardGrid {
        id: cardGrid

        view: rows
        // Before the rows come, and again whenever the window has room
        // for more of them or fewer.
        onColumnsChanged: PageModel.layOut(cardGrid.columns)
        Component.onCompleted: PageModel.layOut(cardGrid.columns)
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
        Accessible.name: page.name
        // The row the keyboard is on is brought into view at once.
        highlightMoveDuration: 0
        Keys.onUpPressed: event => event.accepted = page.passes(-1)
        Keys.onDownPressed: event => event.accepted = page.passes(1)
        Keys.onPressed: event => page.jumps(event)

        // Whether a long part of the library is to be read on: with two
        // screens left, so that who scrolls on finds the rest there.
        readonly property bool ending: rows.visible && PageModel.hasMore && !PageModel.busy && !PageModel.loadingMore && PageModel.moreError.length === 0 && rows.originY + rows.contentHeight - rows.contentY < rows.height * 3
        onEndingChanged: Qt.callLater(rows.readOn)

        // The list hears of new rows a moment after the model has them,
        // and is as short as before until then.
        function readOn() {
            rows.forceLayout();
            if (rows.ending)
                PageModel.more();
        }

        // How many lines there were when the rest was asked for with the
        // button under them, or -1, and whether that was with a key.
        property int askedAt: -1
        property bool askedByKey: false

        // The button is far below or gone once the rest is there. With
        // the keyboard it is the first new row that is gone on from.
        function goOn() {
            const first = rows.askedAt;
            rows.askedAt = -1;
            if (!page.isIn(page.Window.activeFocusItem, rows.footerItem))
                return;
            if (!rows.askedByKey || rows.count === 0) {
                rest.forceActiveFocus();
                return;
            }
            rows.forceLayout();
            rows.currentIndex = Math.min(first, rows.count - 1);
            scroller.takeKeyboard();
        }

        // Another page starts at its first row: `WheelScroll` puts the
        // list on it once there is one. A page that is gone back to
        // starts where it was left, which `ListPlace` sees to.
        Connections {
            target: PageModel

            function onModelReset() {
                rows.currentIndex = -1;
                cardGrid.column = 0;
                // Its entries go by the row's number, and the rows are
                // other rows now.
                page.rowMenuMade?.close();
            }

            function onRowsRemoved() {
                page.rowMenuMade?.close();
            }

            function onLoadingMoreChanged() {
                if (!PageModel.loadingMore && rows.askedAt >= 0 && PageModel.moreError.length === 0)
                    Qt.callLater(rows.goOn);
            }

            // The server gives its playlists, so the ones a song can be
            // put in are to be had too, if they were not before.
            function onBusyChanged() {
                if (page.there && page.listsPlaylists)
                    Account.retryPlaylists();
            }
        }

        header: ColumnLayout {
            width: rows.width
            spacing: 0

            IconButton {
                Layout.topMargin: Theme.spacing * 2
                Layout.leftMargin: Theme.spacing * 2
                visible: page.canLeave
                glyph: "back"
                subtle: true
                onClicked: page.backRequested()
                says: qsTr("Back")
            }

            RowLayout {
                Layout.fillWidth: true
                Layout.topMargin: page.canLeave ? Theme.spacing : Theme.spacing * 3
                Layout.leftMargin: Theme.spacing * 3
                Layout.rightMargin: Theme.spacing * 3
                Layout.bottomMargin: Theme.spacing * 2
                spacing: Theme.spacing * 3

                CoverArt {
                    id: portrait

                    readonly property real side: Math.round(Math.min(Theme.baseSize * 11, rows.width * 0.28))
                    readonly property bool round: PageModel.kind === "artist"

                    Layout.preferredWidth: portrait.side
                    Layout.preferredHeight: portrait.side
                    Layout.alignment: Qt.AlignBottom
                    visible: !page.plain
                    radius: portrait.round ? width / 2 : Theme.radius
                    ground: Theme.background
                    read: cardGrid.read
                    source: PageModel.art
                    // Not while the page is on its way: it may have one.
                    glyph: PageModel.busy ? "" : Icons.ofItem(PageModel.kind)
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    Layout.alignment: Qt.AlignBottom
                    spacing: Theme.spacing

                    Label {
                        textFormat: Text.PlainText
                        Layout.fillWidth: true
                        text: page.name
                        color: Theme.text
                        wrapMode: Text.Wrap
                        maximumLineCount: 3
                        elide: Text.ElideRight
                        font.pixelSize: Sizes.title
                        font.weight: Font.DemiBold
                        Accessible.role: Accessible.Heading
                    }

                    Label {
                        textFormat: Text.PlainText
                        Layout.fillWidth: true
                        visible: text.length > 0
                        text: page.plain ? "" : PageModel.subtitle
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
                        font.pixelSize: Sizes.small
                        Accessible.name: PageModel.description
                    }

                    // Not for a source with one part, which has nothing
                    // to choose from.
                    PageTabs {
                        // Its first word stands under the title.
                        Layout.leftMargin: -Theme.spacing * 1.5
                        visible: PageModel.kind === "library" && page.parts.length > 1
                        label: qsTr("Library")
                        options: page.parts
                        current: PageModel.section
                        onOpened: name => PageModel.open("library", name)
                    }

                    // What can be done with the page. It goes on to a
                    // second line where the window is too narrow.
                    Flow {
                        id: bar

                        // Nothing in the middle of a message has a place
                        // here too.
                        readonly property bool makes: page.makesPlaylists && (rows.count > 0 || PageModel.error.length > 0)
                        // The way to the moods and genres, for a service
                        // that has them.
                        readonly property bool leads: PageModel.kind === "explore" && PageModel.hasMoods

                        Layout.fillWidth: true
                        Layout.topMargin: Theme.spacing
                        visible: page.playable || page.followable || page.ownPlaylist || bar.makes || bar.leads
                        spacing: Theme.spacing

                        PageButton {
                            visible: page.playable
                            text: qsTr("Play")
                            primary: true
                            onClicked: PageModel.playAll(false)
                        }

                        PageButton {
                            // Episodes are heard in order.
                            visible: page.playable && PageModel.kind !== "podcast"
                            text: qsTr("Shuffle")
                            onClicked: PageModel.playAll(true)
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
                            visible: page.savable
                            text: qsTr("Save for offline")
                            Accessible.name: qsTr("Save these songs to play offline")
                            onClicked: page.saveAll()
                        }

                        PageButton {
                            visible: bar.makes
                            text: qsTr("New playlist")
                            onClicked: page.newPlaylist()
                        }

                        // Called what the source's categories are.
                        PageButton {
                            visible: bar.leads
                            words: page.categoriesName
                            onClicked: {
                                // Reached with the keyboard, the page it
                                // opens takes the keyboard's place over.
                                moods.focusPending = visualFocus;
                                PageModel.open("moods", "");
                            }
                        }

                        IconButton {
                            id: more

                            visible: page.playable || page.ownPlaylist
                            glyph: "more"
                            says: qsTr("More")
                            // A menu or a dialog that closes hands the
                            // keyboard back without a word on who had
                            // opened it.
                            onFocusReasonChanged: {
                                if (more.focusReason === Qt.OtherFocusReason && actions.byKey)
                                    more.focusReason = Qt.TabFocusReason;
                            }
                            onClicked: {
                                if (actions.visible) {
                                    actions.close();
                                    return;
                                }
                                actions.byKey = more.visualFocus;
                                actions.open();
                                actions.currentIndex = !actions.byKey ? -1 : page.playable ? 0 : 2;
                            }

                            // The rest of what can be done with the page.
                            ThemedMenu {
                                id: actions

                                // As wide as its longest entry.
                                readonly property real widest: {
                                    let most = 0;
                                    for (let i = 0; i < actions.count; i++)
                                        most = Math.max(most, actions.itemAt(i).implicitWidth);
                                    return most;
                                }

                                y: more.height + Theme.spacing / 2
                                width: Math.max(implicitWidth, Math.ceil(actions.widest) + leftPadding + rightPadding)
                                margins: Theme.spacing
                                // A press on the button is the button's to
                                // answer.
                                closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutsideParent

                                // What it is for is another page's.
                                Connections {
                                    target: PageModel

                                    function onPageIdChanged() {
                                        actions.close();
                                    }

                                    function onKindChanged() {
                                        actions.close();
                                    }
                                }

                                ThemedMenuItem {
                                    visible: page.playable
                                    enabled: page.playable
                                    glyph: "queue"
                                    text: qsTr("Add to queue")
                                    onTriggered: PageModel.enqueueAll()
                                }

                                ThemedMenuItem {
                                    visible: page.copyable
                                    enabled: page.copyable
                                    glyph: "copy"
                                    text: qsTr("Copy to offline playlist\u2026")
                                    Accessible.name: qsTr("Copy these songs to a new offline playlist")
                                    onTriggered: page.offlinePlaylistRequested("copy", -1, "", PageModel.title)
                                }

                                // For an empty playlist too, which has
                                // nothing to play.
                                ThemedMenuItem {
                                    visible: page.ownPlaylist
                                    enabled: page.ownPlaylist
                                    glyph: "edit"
                                    text: qsTr("Rename\u2026")
                                    Accessible.name: qsTr("Rename this playlist")
                                    onTriggered: page.renamePlaylistRequested(PageModel.pageId, PageModel.title)
                                }

                                MenuSeparator {
                                    visible: page.ownPlaylist
                                    height: visible ? implicitHeight : 0
                                    padding: Theme.spacing / 2

                                    contentItem: Rectangle {
                                        implicitHeight: 1
                                        color: Theme.border
                                    }
                                }

                                ThemedMenuItem {
                                    visible: page.ownPlaylist
                                    enabled: page.ownPlaylist
                                    glyph: "delete"
                                    text: qsTr("Delete\u2026")
                                    Accessible.name: qsTr("Delete this playlist")
                                    onTriggered: page.deletePlaylistRequested(PageModel.pageId, PageModel.title)
                                }
                            }
                        }
                    }
                }
            }

            // The page is not there: on its way, or why not.
            Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                Layout.leftMargin: Theme.spacing * 3
                Layout.rightMargin: Theme.spacing * 3
                Layout.bottomMargin: Theme.spacing * 2
                visible: text.length > 0
                wrapMode: Text.WordWrap
                color: PageModel.error.length > 0 ? Theme.danger : Theme.textMuted
                text: {
                    if (PageModel.needsSignIn)
                        return "";
                    if (PageModel.error.length > 0)
                        return qsTr("This page could not be opened: %1").arg(PageModel.error);
                    if (PageModel.busy)
                        return qsTr("Loading...");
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

        // What follows a long part of the library, while it is not there.
        footer: ListFoot {
            width: rows.width
            hasMore: PageModel.hasMore
            error: PageModel.moreError
            onLeftUp: scroller.takeKeyboard()
            onAskedAgain: byKey => {
                if (PageModel.loadingMore)
                    return;
                rows.askedAt = rows.count;
                rows.askedByKey = byKey;
                PageModel.more();
            }
        }

        section.property: "section"
        section.delegate: SectionHeading {
            id: heading

            folded: PageModel.folded.indexOf(heading.section) >= 0
            unfolded: PageModel.unfolded.indexOf(heading.section) >= 0
            onAllAsked: all => PageModel.showAll(heading.section, all)
            onPassed: by => page.pass(by)
        }

        delegate: DelegateChooser {
            role: "kind"

            DelegateChoice {
                roleValue: "cards"

                CardLine {
                    width: rows.width
                    grid: cardGrid
                    onOpened: (kind, pageId) => PageModel.open(kind, pageId)
                }
            }

            DelegateChoice {
                ItemRow {
                    id: listed

                    width: rows.width
                    showArt: !page.numbered
                    current: kind === "track" && Player.hasTrack && Player.trackId === trackId
                    onActivated: {
                        if (kind === "track") {
                            PageModel.play(place);
                            return;
                        }
                        rows.currentIndex = index;
                        PageModel.open(kind, pageId);
                    }
                    onMenuRequested: byKey => {
                        // The menu may lead to another page, and this is
                        // then where the user comes back to.
                        rows.currentIndex = index;
                        page.rowMenu().openFor(place, trackId, artistId, albumId, liked, disliked, byKey ? listed : null, title);
                    }
                }
            }
        }

        ScrollBar.vertical: ScrollBar {
            policy: ScrollBar.AsNeeded
        }

        WheelScroll {
            id: scroller

            view: rows
        }
    }

    ListPlace {
        view: rows
        scroller: scroller
        model: PageModel
        grid: cardGrid
    }

    // What to do next, on a page that has come with nothing on it or
    // that is there only for who is signed in.
    EmptyPage {
        id: hint

        anchors.left: parent.left
        anchors.right: parent.right
        anchors.margins: Theme.spacing * 3
        y: Math.max(rows.headerItem ? rows.headerItem.height : 0, (page.height - height) / 2)
        visible: PageModel.needsSignIn || (page.there && (page.grid ? PageModel.groups.length : rows.count) === 0)
        makesPlaylists: page.makesPlaylists
        ownPlaylist: page.ownPlaylist
        offlinePlaylist: page.offlinePlaylist
        offlineSource: page.offlineSource
        onSignInRequested: page.signInRequested()
        onNewPlaylistRequested: page.newPlaylist()
        onSearchRequested: page.searchRequested()
        onSettingsRequested: tab => page.settingsRequested(tab)
    }

    // The menu of a song's row, made the first time one is asked for: it is
    // over a megabyte, and there is one for each of the pages with songs.
    property TrackMenu rowMenuMade: null

    Component {
        id: rowMenuComponent

        TrackMenu {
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

    function rowMenu() {
        if (!page.rowMenuMade)
            page.rowMenuMade = rowMenuComponent.createObject(page);
        return page.rowMenuMade;
    }
}
