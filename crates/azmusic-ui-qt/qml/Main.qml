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

    // The page on show: "search", "queue", or "browse" for an album, an
    // artist or a playlist.
    property string page: "search"

    // Where "back" from the first album, artist or playlist leads.
    property string pageBeforeBrowsing: "search"

    // What the queue was opened over, to return to when it is closed.
    property string pageBeforeQueue: "search"

    // Shows an album, an artist or a playlist.
    function browse(kind, id) {
        // With no page open yet, this is the first: remember where from.
        if (PageModel.kind.length === 0)
            window.pageBeforeBrowsing = window.page === "browse" ? "search" : window.page;
        PageModel.open(kind, id);
        window.page = "browse";
    }

    // Shows the queue over whatever is open, or puts that back.
    function toggleQueue() {
        if (window.page !== "queue") {
            window.pageBeforeQueue = window.page;
            window.page = "queue";
        } else if (window.pageBeforeQueue === "browse" && PageModel.kind.length === 0) {
            window.page = "search";
        } else {
            window.page = window.pageBeforeQueue;
        }
    }

    // Goes back a page, or out of the albums, artists and playlists.
    function goBack() {
        if (window.page !== "browse")
            return;
        if (PageModel.canGoBack) {
            PageModel.back();
        } else {
            window.page = window.pageBeforeBrowsing;
            PageModel.close();
        }
    }

    // What a press in the sidebar does. Search starts afresh; the queue
    // only covers what is open.
    function showMainPage(name) {
        if (name === "queue") {
            if (window.page !== "queue")
                window.toggleQueue();
            return;
        }
        window.page = name;
        PageModel.close();
    }

    // Alt+Left, as in a browser.
    Shortcut {
        sequences: [StandardKey.Back]
        enabled: window.page === "browse"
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
        running: !window.visible && !App.trayPresent
        onTriggered: window.show()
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
        window.show();
        window.raise();
        window.requestActivate();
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
            if (window.visible && window.active && App.trayPresent)
                window.hide();
            else
                window.bringToFront();
        }

        // A link to an album, an artist or a playlist.
        function onPageRequested(kind, id) {
            window.browse(kind, id);
            window.bringToFront();
        }

        function onQuitRequested() {
            window.quitting = true;
            Qt.quit();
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

        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 0

            Sidebar {
                Layout.fillHeight: true
                Layout.preferredWidth: 220
                page: window.page
                onPageRequested: name => window.showMainPage(name)
            }

            Rectangle {
                Layout.fillHeight: true
                Layout.preferredWidth: 1
                color: Theme.border
            }

            StackLayout {
                Layout.fillWidth: true
                Layout.fillHeight: true
                currentIndex: window.page === "queue" ? 1 : window.page === "browse" ? 2 : 0

                SearchPage {
                    onPageRequested: (kind, id) => window.browse(kind, id)
                }

                QueuePage {}

                BrowsePage {
                    onBackRequested: window.goBack()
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
            onPageRequested: (kind, id) => window.browse(kind, id)
        }
    }
}
