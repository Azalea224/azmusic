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

    // The page on show: "search", "queue", "settings", or "browse" for
    // anything `PageModel` holds: home, explore, the library, an album, an
    // artist or a playlist.
    property string page: "search"

    // The sidebar entry the user is under: "home", "explore", "search",
    // "library" or "settings".
    property string root: "search"

    // Where "back" from the first album, artist or playlist leads.
    property string pageBeforeBrowsing: "search"

    // What the queue was opened over, to return to when it is closed.
    property string pageBeforeQueue: "search"

    // Whether the user has gone to a page since a plugin put its layer
    // over them (lyrics, say). The layer then stays out of the way, with
    // an entry in the sidebar to come back to it, until the plugin takes
    // it away and shows it anew.
    property bool overlayAway: false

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
            window.pageBeforeQueue = window.page;
            window.page = "queue";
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
            // The search page is for typing.
            if (name === "search")
                searchPage.takeFocus();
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

    // The keys that work anywhere in the window: Shortcuts.qml has them
    // all, and says here which of them the window is to act on.
    Shortcuts {
        canReload: window.page === "browse"
        canGoBack: window.page === "browse" && window.canGoBack
        canClose: pluginOverlay.visible || window.page === "queue"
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
        onReloadRequested: PageModel.reload()
        onBackRequested: window.goBack()
        onCloseRequested: {
            if (pluginOverlay.visible)
                window.overlayAway = true;
            else
                window.toggleQueue();
        }
        onMiniRequested: window.enterMini()
        onQuitRequested: window.quit()
    }

    // Gives the keyboard to the page on show.
    function focusPage() {
        if (pluginOverlay.visible)
            return;
        if (window.page === "search")
            searchPage.resume();
        else if (window.page === "queue")
            queuePage.takeFocus();
        else if (window.page === "browse")
            browsePage.takeFocus();
        else
            settingsPage.nextItemInFocusChain(true).forceActiveFocus(Qt.TabFocusReason);
    }

    // Where the keyboard rests while nothing in sight has it. It comes
    // before the sidebar, so Tab from here starts at the top.
    Item {
        id: nowhere
    }

    // Whether what last had the keyboard was gone to with the keyboard,
    // not clicked: a row of a list always is.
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
            window.keyboardLed = window.activeFocusItem instanceof TrackRow || window.activeFocusItem.visualFocus === true;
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
        onRestoreRequested: window.leaveMini()
        onQuitRequested: window.quit()
    }

    // What Ctrl+Q does. `quitting` is set first, or a window that hides
    // on close would cancel the quit.
    function quit() {
        window.quitting = true;
        Qt.quit();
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

        // A link to an album, an artist or a playlist.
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

        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 0

            Sidebar {
                Layout.fillHeight: true
                Layout.preferredWidth: 220
                page: pluginOverlay.visible ? "overlay" : window.page === "queue" ? "queue" : window.root
                overlayName: pluginOverlay.showing ? pluginOverlay.name : ""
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
                visible: !pluginOverlay.visible
                currentIndex: window.page === "queue" ? 1 : window.page === "browse" ? 2 : window.page === "settings" ? 3 : 0

                SearchPage {
                    id: searchPage

                    onPageRequested: (kind, id) => window.browse(kind, id)
                }

                QueuePage {
                    id: queuePage
                }

                BrowsePage {
                    id: browsePage

                    canLeave: window.canGoBack
                    onBackRequested: window.goBack()
                    onSignInRequested: signIn.open()
                }

                SettingsPage {
                    id: settingsPage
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
                    // Put away, it gives the page back to the keyboard.
                    onVisibleChanged: Qt.callLater(window.settleKeyboard)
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
            onMiniRequested: window.enterMini()
            onPageRequested: (kind, id) => window.browse(kind, id)
        }
    }
}
