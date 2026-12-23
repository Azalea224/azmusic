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

    // Whether the user has gone to a page since a plugin put its layer
    // over them (lyrics, say). The layer then stays out of the way, with
    // an entry in the sidebar to come back to it, until the plugin takes
    // it away and shows it anew.
    property bool overlayAway: false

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
            commentsPage.showPlaying();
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
        window.root = name;
        PageModel.close();
        if (name === "search" || name === "settings") {
            window.page = name;
        } else {
            PageModel.open(name, "");
            window.page = "browse";
        }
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
        window.showMainPage("home");
    }

    // Alt+Left, as in a browser.
    // A page fetched a few minutes ago is shown again without asking the
    // service; this asks.
    Shortcut {
        sequences: [StandardKey.Refresh]
        enabled: window.page === "browse"
        onActivated: PageModel.reload()
    }

    Shortcut {
        sequences: [StandardKey.Back]
        enabled: window.page === "browse" && window.canGoBack
        onActivated: window.goBack()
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
        onRestoreRequested: window.leaveMini()
    }

    Shortcut {
        sequence: "Ctrl+M"
        onActivated: window.enterMini()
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

    Shortcut {
        sequence: "Ctrl+Shift+D"
        onActivated: window.showDiagnostics()
    }
    title: Player.hasTrack ? qsTr("%1 - %2").arg(Player.title).arg(App.name) : App.name
    color: Theme.background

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

    SignInDialog {
        id: signIn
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
                overlayName: pluginOffer.visible ? qsTr("Lyrics") : pluginOverlay.showing ? pluginOverlay.name : ""
                onPageRequested: name => window.showMainPage(name)
                onSignInRequested: signIn.open()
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
                    onPageRequested: (kind, id) => window.browse(kind, id)
                }

                QueuePage {}

                BrowsePage {
                    canLeave: window.canGoBack
                    onBackRequested: window.goBack()
                    onSignInRequested: signIn.open()
                }

                SettingsPage {
                    onDiagnosticsRequested: window.showDiagnostics()
                }

                DiagnosticsPage {}

                CommentsPage {
                    id: commentsPage

                    onCloseRequested: window.toggleComments()
                }
            }

                // What plugins show over the page, such as lyrics. The
                // settings stay in reach, to switch such a plugin off.
                PluginOverlay {
                    id: pluginOverlay

                    anchors.fill: parent
                    visible: pluginOverlay.showing && !window.overlayAway
                    // Shown anew by its plugin, it comes back over the page.
                    onShowingChanged: {
                        if (pluginOverlay.showing)
                            window.overlayAway = false;
                    }
                }

                // The lyrics layer with no lyrics: the offer to switch on
                // the plugin they come from. Once that runs the offer is
                // gone, and the plugin's own layer and switch take over.
                PluginOffer {
                    id: pluginOffer

                    anchors.fill: parent
                    visible: window.offerOpen && pluginOffer.offered
                    onOfferedChanged: {
                        if (!pluginOffer.offered)
                            window.offerOpen = false;
                    }
                    onCloseRequested: window.toggleOffer()
                    onSettingsRequested: window.showMainPage("settings")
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
