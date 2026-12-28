// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The main window: sidebar and page on top, player bar along the bottom.
//
// Every colour and size comes from the `Theme` singleton. Data comes from
// the `SearchModel`, `PageModel`, `QueueModel` and `Player` singletons,
// which are thin views of the Rust core.

import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

ApplicationWindow {
    id: window

    width: 1200
    height: 800
    minimumWidth: 640
    minimumHeight: 420
    // With "start minimised" the window stays away until it is asked for,
    // from the tray, a media player control or a second launch.
    visible: !App.startMinimized

    // The page on show: "search", "queue", "comments", "settings",
    // "diagnostics", or "browse" for anything `PageModel` holds: home,
    // explore, the library, an album, an artist, a playlist or a podcast.
    property string page: "search"

    // The sidebar entry the user is under: "home", "explore", "search",
    // "library" or "settings".
    property string root: "search"

    // Where "back" from the first album, artist or playlist leads.
    property string pageBeforeBrowsing: "search"

    // What the queue was opened over, to return to when it is closed.
    // The comments cover a page as the queue does, and the two share
    // this: either gives way to the other, and closes to what is under
    // both.
    property string pageBeforeQueue: "search"

    // Whether the page of what a plugin shows over the others (lyrics,
    // say) is put away, which it is until the user opens it from the
    // sidebar or from the captions. Going to any page puts it away
    // again; meanwhile the captions float the line being sung.
    property bool overlayAway: true

    // Whether the lyrics layer is open with the offer of the lyrics plugin
    // that ships with azmusic, which is off until switched on. Going to
    // any page puts it away, as it does a plugin's own layer.
    property bool offerOpen: false

    onOverlayAwayChanged: {
        if (window.overlayAway)
            window.offerOpen = false;
    }

    // Opens that offer over the page, or puts it away.
    function toggleOffer() {
        if (window.offerOpen) {
            window.overlayAway = true;
        } else {
            window.overlayAway = false;
            window.offerOpen = true;
        }
    }

    // Shows an album, an artist or a playlist.
    function browse(kind, id) {
        window.overlayAway = true;
        // With no page open yet, this is the first: remember where from.
        if (PageModel.kind.length === 0)
            window.pageBeforeBrowsing = window.page === "browse" ? "search" : window.page;
        PageModel.open(kind, id);
        window.page = "browse";
    }

    // Shows the queue over whatever is open, or puts that back.
    function toggleQueue() {
        window.overlayAway = true;
        if (window.page !== "queue") {
            if (window.page !== "comments")
                window.pageBeforeQueue = window.page;
            window.page = "queue";
        } else if (window.pageBeforeQueue === "browse" && PageModel.kind.length === 0) {
            window.page = "search";
        } else {
            window.page = window.pageBeforeQueue;
        }
    }

    // Shows what listeners wrote under the track that is playing, over
    // whatever is open, or puts that back. This press is what asks the
    // service: nothing is fetched for a track nobody opened them for.
    function toggleComments() {
        window.overlayAway = true;
        if (window.page !== "comments") {
            if (window.page !== "queue")
                window.pageBeforeQueue = window.page;
            window.page = "comments";
            window.built(commentsPage).showPlaying();
        } else if (window.pageBeforeQueue === "browse" && PageModel.kind.length === 0) {
            window.page = "search";
        } else {
            window.page = window.pageBeforeQueue;
        }
    }

    // Whether "back" leads anywhere: to an earlier page, or out of the
    // pages opened from a search.
    readonly property bool canGoBack: PageModel.canGoBack || window.root === "search"

    // Goes back a page, or out of the albums, artists and playlists.
    function goBack() {
        if (window.page !== "browse" || !window.canGoBack)
            return;
        window.overlayAway = true;
        if (PageModel.canGoBack) {
            PageModel.back();
        } else {
            window.page = window.pageBeforeBrowsing;
            PageModel.close();
        }
    }

    // Whether the music source on show has this main page. The pages
    // that are azmusic's own are always there.
    function sourceHas(name) {
        if (name === "home")
            return Sources.hasHome;
        if (name === "explore")
            return Sources.hasExplore;
        if (name === "search")
            return Sources.hasSearch;
        if (name === "library")
            return Sources.hasLibrary;
        return true;
    }

    // The source whose pages the window has, and where the user was in
    // each of the others when they left it: the page, the sidebar entry
    // it is under and what "back" leads to. The pages themselves and the
    // searches are kept by `PageModel` and `SearchModel`.
    property string sourceOnShow: ""
    readonly property var places: ({})

    // Notes where the user is in a source they are leaving. A page of
    // azmusic's own is no place in it.
    function leaveSource(id) {
        const over = window.page === "queue" || window.page === "comments";
        const page = over ? window.pageBeforeQueue : window.page;
        if (page === "browse" || page === "search")
            window.places[id] = {
                "page": page,
                "root": window.root,
                "before": window.pageBeforeBrowsing
            };
        else
            delete window.places[id];
    }

    // Goes to where the user was in the source that has come on show,
    // or to its first page if this is their first visit to it.
    function enterSource(id) {
        const place = window.places[id];
        const open = PageModel.resume();
        if (!place || !window.sourceHas(place.root) || (place.page === "browse" && !open)) {
            window.showMainPage(Sources.landing);
            return;
        }
        window.overlayAway = true;
        if (place.page === "search")
            PageModel.close();
        window.root = place.root;
        window.pageBeforeBrowsing = place.before;
        window.page = place.page;
    }

    // Another music source came on show, whose pages take the place of
    // what was open, unless that is a page of azmusic's own.
    Connections {
        target: Sources

        function onCurrentChanged() {
            const before = window.sourceOnShow;
            window.sourceOnShow = Sources.current;
            window.leaveSource(before);
            // What was searched for in the other source is not found in
            // this one, and may be of a kind this one does not have.
            SearchModel.changeSource(before, Sources.current);
            searchPage.showQuery();
            if (window.page !== "settings" && window.page !== "diagnostics")
                window.enterSource(Sources.current);
        }
    }

    // What a press in the sidebar does. Every entry starts afresh, except
    // the queue, which only covers what is open.
    function showMainPage(name) {
        // Back to what a plugin shows over the pages.
        if (name === "overlay") {
            window.overlayAway = false;
            return;
        }
        window.overlayAway = true;
        if (name === "queue") {
            if (window.page !== "queue")
                window.toggleQueue();
            return;
        }
        // A page the source on show does not have, as a shortcut can
        // ask for.
        if (!window.sourceHas(name))
            return;
        window.root = name;
        if (name === "search" || name === "settings") {
            PageModel.close();
            window.page = name;
            // The search page is for typing.
            if (name === "search")
                searchPage.takeFocus();
        } else {
            PageModel.openFirst(name);
            window.page = "browse";
        }
    }

    // Opens the settings at one of their tabs, by its name in
    // `SettingsPage.tabs`. `showMainPage` opens them at the last one.
    function showSettings(tab) {
        // The tab first: the keyboard goes to the tab on show.
        window.built(settingsPage).showTab(tab);
        window.showMainPage("settings");
    }

    // The colours Qt was given by the desktop, which the System theme is
    // made from where the desktop has no colour scheme file to read.
    SystemPalette {
        id: desktopPalette

        colorGroup: SystemPalette.Active
        onPaletteChanged: window.handPaletteOver()
    }

    function handPaletteOver() {
        const p = desktopPalette;
        Theme.usePalette(p.window.toString(), p.base.toString(), p.button.toString(), p.text.toString(), p.placeholderText.toString(), p.highlight.toString(), p.highlightedText.toString());
    }

    // The first thing shown is what the service suggests.
    Component.onCompleted: {
        window.handPaletteOver();
        window.sourceOnShow = Sources.current;
        window.showMainPage(Sources.landing);
    }

    // The keys that work anywhere in the window: Shortcuts.qml has them
    // all, and says here which of them the window is to act on.
    Shortcuts {
        canReload: window.page === "browse" || window.page === "comments"
        canGoBack: window.page === "browse" && window.canGoBack
        canClose: pluginOverlay.visible || pluginOffer.visible || window.page === "queue" || window.page === "comments"
        onPageRequested: name => {
            window.showMainPage(name);
            window.focusPage();
        }
        onSearchRequested: {
            if (window.page !== "search")
                window.showMainPage("search");
            window.overlayAway = true;
            searchPage.takeFocus();
        }
        onReloadRequested: {
            if (window.page === "comments")
                CommentsModel.reload();
            else
                PageModel.reload();
        }
        onBackRequested: window.goBack()
        onCloseRequested: {
            if (pluginOverlay.visible || pluginOffer.visible)
                window.overlayAway = true;
            else if (window.page === "comments")
                window.toggleComments();
            else
                window.toggleQueue();
        }
        onMiniRequested: window.enterMini()
        onQuitRequested: window.quit()
    }

    // The settings, the diagnostics and the comments are built the first
    // time they are asked for and kept from then on: together with the
    // dialogs below they are a third of the interface, and most
    // sessions open none of them. This gives the page such a loader
    // holds, building it if need be.
    function built(loader) {
        loader.active = true;
        return loader.item;
    }

    // Whichever way a page is gone to, it is there before it is shown.
    onPageChanged: {
        if (window.page === "settings")
            settingsPage.active = true;
        else if (window.page === "diagnostics")
            diagnosticsPage.active = true;
        else if (window.page === "comments")
            commentsPage.active = true;
    }

    // Gives the keyboard to the page on show.
    function focusPage() {
        if (pluginOverlay.visible || pluginOffer.visible)
            return;
        if (window.page === "search")
            searchPage.resume();
        else if (window.page === "queue")
            queuePage.takeFocus();
        else if (window.page === "browse")
            browsePage.takeFocus();
        else if (window.page === "diagnostics")
            window.built(diagnosticsPage).nextItemInFocusChain(true).forceActiveFocus(Qt.TabFocusReason);
        else if (window.page === "comments")
            window.built(commentsPage).nextItemInFocusChain(true).forceActiveFocus(Qt.TabFocusReason);
        else
            window.built(settingsPage).nextItemInFocusChain(true).forceActiveFocus(Qt.TabFocusReason);
    }

    // Where the keyboard rests while nothing in sight has it. It comes
    // before the sidebar, so Tab from here starts at the top.
    Item {
        id: nowhere
    }

    // Whether what last had the keyboard was gone to with the keyboard,
    // not clicked: a row of a list always is, and so is anything that
    // says so of itself with a `keyboardLed` of its own, as a comment
    // does.
    property bool keyboardLed: false

    // Whether nothing in sight has the keyboard: nothing at all, the
    // window itself, the resting place, or something not shown.
    function keyboardAdrift() {
        const item = window.activeFocusItem;
        return !item || !item.parent || item === window.contentItem || item === nowhere || !item.visible;
    }

    onActiveFocusItemChanged: {
        // What had it is still the answer while nothing has it. And
        // nothing has it when what did is gone, as the row is whose menu
        // led to another page. A menu or a dialog that closes gives the
        // keyboard back to what had it, which says nothing of how it was
        // led there.
        if (window.keyboardAdrift())
            Qt.callLater(window.settleKeyboard);
        else if (window.activeFocusItem.focusReason !== Qt.PopupFocusReason)
            window.keyboardLed = window.activeFocusItem instanceof TrackRow || window.activeFocusItem.visualFocus === true || window.activeFocusItem.keyboardLed === true;
    }

    // Qt leaves the keyboard with a control that goes out of sight, and
    // the control goes on answering it: Enter on a row of a page that is
    // no longer shown would open it again, and a space meant as "pause"
    // would be typed into a search field nobody can see. So when what has
    // the keyboard goes, as when Enter on a row opens an album or Escape
    // closes the queue, the keyboard goes to the page that follows if
    // keys led it there, and to rest if the mouse did, which leaves a
    // page reached with the mouse without a focus ring.
    readonly property bool keyboardOutOfSight: window.activeFocusItem !== null && !window.activeFocusItem.visible

    function settleKeyboard() {
        if (!window.keyboardAdrift())
            return;
        if (window.keyboardLed)
            window.focusPage();
        if (window.keyboardAdrift())
            nowhere.forceActiveFocus();
    }

    onKeyboardOutOfSightChanged: {
        if (window.keyboardOutOfSight)
            Qt.callLater(window.settleKeyboard);
    }

    // Set once the application has been asked to quit. Qt closes every
    // window on the way out, and that close must not be turned into
    // hiding.
    property bool quitting: false

    // Closing the window keeps the music playing when there is a tray icon
    // to bring the window back from, and the user has not turned that off.
    onClosing: close => {
        if (!window.quitting && App.closeToTray && App.trayPresent && !App.quitAfterStart) {
            close.accepted = false;
            window.hide();
        }
    }

    // A hidden window needs a tray icon to come back from. If there is
    // none (no tray on this desktop, or it went away), show the window
    // rather than leave the application running out of sight.
    Timer {
        interval: 4000
        running: !window.visible && !mini.visible && !App.trayPresent
        onTriggered: window.front.show()
    }

    // Whether the mini player stands in for this window, which is hidden
    // meanwhile.
    property bool miniMode: false

    // The window the user has chosen to see: the mini player or this one.
    readonly property Window front: window.miniMode ? mini : window

    function enterMini() {
        if (window.miniMode)
            return;
        window.miniMode = true;
        // Shown before this window is hidden, so that there is never a
        // moment with no window, which Qt takes for the last one closing.
        mini.show();
        mini.raise();
        mini.requestActivate();
        window.hide();
    }

    function leaveMini() {
        if (!window.miniMode)
            return;
        window.miniMode = false;
        window.bringToFront();
        mini.hide();
    }

    MiniPlayer {
        id: mini

        quitting: window.quitting
        // The lyrics, where the setting lets them float at all.
        words: pluginOverlay.words
        highlighted: pluginOverlay.highlighted
        note: pluginOverlay.note
        lyricsOn: pluginOverlay.showing && Theme.floatingLyrics !== "off"
        onRestoreRequested: window.leaveMini()
        onQuitRequested: window.quit()
    }

    // What Ctrl+Q does. `quitting` is set first, or a window that hides
    // on close would cancel the quit.
    function quit() {
        window.quitting = true;
        Qt.quit();
    }

    // The diagnostics page: how azmusic is running, and its log. It is
    // reached from the settings, which is where the sidebar stays.
    function showDiagnostics() {
        window.leaveMini();
        window.overlayAway = true;
        window.root = "settings";
        PageModel.close();
        window.page = "diagnostics";
    }

    // Not in Shortcuts.qml with the rest: the mini player has no page
    // to show it on, and this opens it from there too.
    Shortcut {
        sequence: "Ctrl+Shift+D"
        autoRepeat: false
        onActivated: {
            window.showDiagnostics();
            window.focusPage();
        }
    }
    title: Player.hasTrack ? qsTr("%1 - %2").arg(Player.title).arg(App.name) : App.name
    color: Theme.background
    // The one thing Qt draws by itself here is the words a button shows
    // when it is pointed at.
    palette.toolTipBase: Theme.surfaceRaised
    palette.toolTipText: Theme.text

    // Start-up check for CI: see QUIT_AFTER_START_ENV in the Rust crate.
    Timer {
        interval: 250
        running: App.quitAfterStart
        onTriggered: Qt.quit()
    }

    function bringToFront() {
        window.front.show();
        window.front.raise();
        window.front.requestActivate();
    }

    // Requests from clients with no window of their own, such as MPRIS and
    // the tray icon.
    Connections {
        target: App

        function onShowRequested() {
            window.bringToFront();
        }

        function onSaid(text) {
            notice.show(text);
        }

        // A list of podcasts was handed to a source: how it went.
        function onListImported(added, already, leftOut) {
            let words = [];
            if (added > 0)
                words.push(added === 1 ? qsTr("1 podcast is followed now.") : qsTr("%1 podcasts are followed now.").arg(added));
            if (already > 0 && added === 0 && leftOut === 0)
                words.push(qsTr("Every podcast in that list is followed already."));
            else if (already > 0)
                words.push(already === 1 ? qsTr("1 was followed already.") : qsTr("%1 were followed already.").arg(already));
            if (leftOut > 0)
                words.push(leftOut === 1 ? qsTr("1 was left out: there is no room for more.") : qsTr("%1 were left out: there is no room for more.").arg(leftOut));
            if (words.length === 0)
                words.push(qsTr("There is no podcast in that list."));
            notice.show(words.join(" "));
        }

        // A click on the tray icon: out of the way if the window is what
        // the user is looking at, to the front if it is not.
        function onToggleRequested() {
            if (window.front.visible && window.front.active && App.trayPresent)
                window.front.hide();
            else
                window.bringToFront();
        }

        // A link to an album, an artist, a playlist or a podcast.
        function onPageRequested(kind, id) {
            // A page needs the full window.
            window.leaveMini();
            window.browse(kind, id);
            window.bringToFront();
        }

        // "Settings" in the tray icon's menu.
        function onSettingsRequested() {
            window.leaveMini();
            window.showMainPage("settings");
            window.bringToFront();
        }

        function onQuitRequested() {
            window.quitting = true;
            Qt.quit();
        }
    }

    // The three dialogs are made the first time one is opened, as children
    // of what a dialog written out here would be a child of.
    Component {
        id: signInComponent

        SignInDialog {}
    }

    Component {
        id: playlistComponent

        PlaylistDialog {}
    }

    Component {
        id: sourceNoticeComponent

        SourceNoticeDialog {}
    }

    property SignInDialog signInMade: null
    property PlaylistDialog playlistMade: null
    property SourceNoticeDialog sourceNoticeMade: null

    function signInDialog() {
        if (!window.signInMade)
            window.signInMade = signInComponent.createObject(window.contentItem);
        return window.signInMade;
    }

    function playlistDialog() {
        if (!window.playlistMade)
            window.playlistMade = playlistComponent.createObject(window.contentItem);
        return window.playlistMade;
    }

    function sourceNoticeDialog() {
        if (!window.sourceNoticeMade)
            window.sourceNoticeMade = sourceNoticeComponent.createObject(window.contentItem);
        return window.sourceNoticeMade;
    }

    // What a source says before it saves a song for the first time. It
    // opens by itself when there is something to answer.
    SaveNoticeDialog {}

    // The last of the songs asked for was saved, or could not be.
    Connections {
        target: Offline

        function onBatchEnded(summary) {
            notice.show(summary);
        }
    }

    // A playlist deleted while it was the only page open: back to what
    // the window showed before it, as "back" would go.
    Connections {
        target: PageModel

        function onPageGone() {
            if (window.page === "browse")
                window.page = window.pageBeforeBrowsing;
        }
    }

    font.pixelSize: Theme.baseSize

    // An empty family in the theme means "keep the system font".
    Binding {
        window.font.family: Theme.fontFamily
        when: Theme.fontFamily.length > 0
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0

        // Says what playback needs and does not have. Not there at all
        // when nothing is missing.
        RequirementsNotice {
            Layout.fillWidth: true
            onDetailsRequested: window.showDiagnostics()
        }

        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 0

            Sidebar {
                Layout.fillHeight: true
                Layout.preferredWidth: 220
                page: pluginOverlay.visible || pluginOffer.visible ? "overlay" : window.page === "queue" ? "queue" : window.root
                overlayName: pluginOffer.visible ? qsTr("Lyrics") : pluginOverlay.showing ? pluginOverlay.title : ""
                overlayHasLyrics: pluginOffer.visible || pluginOverlay.hasLyrics
                onPageRequested: name => window.showMainPage(name)
                onSignInRequested: window.signInDialog().openFor("")
                onSettingsRequested: tab => window.showSettings(tab)
            }

            Rectangle {
                Layout.fillHeight: true
                Layout.preferredWidth: 1
                color: Theme.border
            }

            Item {
                Layout.fillWidth: true
                Layout.fillHeight: true

            StackLayout {
                anchors.fill: parent
                // Under what a plugin shows over the page, the page is
                // out of reach of the keyboard as well as of the eye.
                visible: !pluginOverlay.visible && !pluginOffer.visible
                currentIndex: window.page === "queue" ? 1 : window.page === "browse" ? 2 : window.page === "settings" ? 3 : window.page === "diagnostics" ? 4 : window.page === "comments" ? 5 : 0

                SearchPage {
                    id: searchPage

                    onPageRequested: (kind, id) => window.browse(kind, id)
                    onNewPlaylistRequested: trackId => window.playlistDialog().openNew(trackId)
                    onOfflinePlaylistRequested: (origin, row, trackId, title) => window.playlistDialog().openOffline(origin, row, trackId, title)
                }

                QueuePage {
                    id: queuePage

                    onOfflinePlaylistRequested: (origin, row, trackId, title) => window.playlistDialog().openOffline(origin, row, trackId, title)
                }

                BrowsePage {
                    id: browsePage

                    canLeave: window.canGoBack
                    onBackRequested: window.goBack()
                    onSignInRequested: window.signInDialog().openFor("")
                    onNewPlaylistRequested: trackId => window.playlistDialog().openNew(trackId)
                    onRenamePlaylistRequested: (id, title) => window.playlistDialog().openRename(id, title)
                    onDeletePlaylistRequested: (id, title) => window.playlistDialog().openDelete(id, title)
                    onOfflinePlaylistRequested: (origin, row, trackId, title) => window.playlistDialog().openOffline(origin, row, trackId, title)
                }

                Loader {
                    id: settingsPage

                    active: false

                    sourceComponent: SettingsPage {
                        onDiagnosticsRequested: window.showDiagnostics()
                        onSignInRequested: id => window.signInDialog().openFor(id)
                        onNoticeRequested: (id, name, words) => window.sourceNoticeDialog().openFor(id, name, words)
                    }
                }

                Loader {
                    id: diagnosticsPage

                    active: false

                    sourceComponent: DiagnosticsPage {}
                }

                Loader {
                    id: commentsPage

                    active: false

                    sourceComponent: CommentsPage {
                        onCloseRequested: window.toggleComments()
                    }
                }
            }

                // The page of what a plugin shows over the others, such
                // as lyrics. It is opened by the user and never by the
                // plugin. The settings stay in reach, to switch such a
                // plugin off.
                PluginOverlay {
                    id: pluginOverlay

                    anchors.fill: parent
                    visible: pluginOverlay.showing && !window.overlayAway
                    // Put away, it gives the page back to the keyboard.
                    onVisibleChanged: Qt.callLater(window.settleKeyboard)
                }

                // The same lyrics as captions over the foot of the page,
                // while their own page is put away.
                PluginCaptions {
                    id: pluginCaptions

                    anchors.horizontalCenter: parent.horizontalCenter
                    anchors.bottom: parent.bottom
                    anchors.bottomMargin: Theme.spacing * 2
                    visible: pluginOverlay.showing && !pluginOverlay.visible && !pluginOffer.visible && Theme.floatingLyrics !== "off"
                    words: pluginOverlay.words
                    highlighted: pluginOverlay.highlighted
                    note: pluginOverlay.note
                    scrolling: Theme.floatingLyrics === "scroll"
                    room: Math.min(parent.width - Theme.spacing * 6, Theme.baseSize * 44)
                    onOpened: window.showMainPage("overlay")
                }

                // What is said in passing, above the captions when both
                // are there.
                Notice {
                    id: notice

                    anchors.horizontalCenter: parent.horizontalCenter
                    anchors.bottom: pluginCaptions.visible ? pluginCaptions.top : parent.bottom
                    anchors.bottomMargin: Theme.spacing * 2
                    room: Math.min(parent.width - Theme.spacing * 6, Theme.baseSize * 44)
                }

                // The lyrics layer with no lyrics: the offer to switch on
                // the plugin they come from. Once that runs the offer is
                // gone, and the plugin's own layer and switch take over.
                PluginOffer {
                    id: pluginOffer

                    anchors.fill: parent
                    visible: window.offerOpen && pluginOffer.offered
                    onVisibleChanged: {
                        if (pluginOffer.visible && window.keyboardLed)
                            Qt.callLater(pluginOffer.takeFocus);
                    }
                    onOfferedChanged: {
                        if (pluginOffer.offered)
                            return;
                        // Taken up, the offer gives the page back, and
                        // the lyrics come as captions over it; with the
                        // captions off, their own page is where they are.
                        if (window.offerOpen && Theme.floatingLyrics !== "off")
                            window.overlayAway = true;
                        window.offerOpen = false;
                    }
                    onCloseRequested: window.toggleOffer()
                    onSettingsRequested: window.showSettings("plugins")
                }
            }
        }

        Rectangle {
            Layout.fillWidth: true
            Layout.preferredHeight: 1
            color: Theme.border
        }

        PlayerBar {
            Layout.fillWidth: true
            queueOpen: window.page === "queue"
            onQueueToggled: window.toggleQueue()
            commentsOpen: window.page === "comments"
            onCommentsToggled: window.toggleComments()
            offerOpen: pluginOffer.visible
            onOfferToggled: window.toggleOffer()
            onMiniRequested: window.enterMini()
            onPageRequested: (kind, id) => window.browse(kind, id)
        }
    }
}
