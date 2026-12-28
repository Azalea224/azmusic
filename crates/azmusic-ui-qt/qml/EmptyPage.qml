// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// What a page of `PageModel` says when it has come and there is nothing on
// it, or when it is there only for who is signed in: what would be here,
// and the button for what to do about it where there is one. It goes by what the source on show can do and how it
// stands, and never by which source that is.
import QtQuick
import QtQuick.Controls.Basic
import io.github.azalea224.azmusic

Column {
    id: hint

    // What the page around it knows of the open page.
    property bool makesPlaylists: false
    property bool ownPlaylist: false
    property bool offlinePlaylist: false
    property bool offlineSource: false

    signal signInRequested
    signal newPlaylistRequested
    signal searchRequested
    signal settingsRequested(string tab)

    // Whether there is a button to press.
    readonly property bool offers: hint.says.button !== undefined

    function takeKeyboard() {
        button.forceActiveFocus(Qt.TabFocusReason);
    }

    // The source on show, as `Sources.rows` has it.
    readonly property var source: JSON.parse(Sources.rows).find(row => row.current) ?? ({})
    readonly property bool radio: hint.source.kind === "radio"
    readonly property bool podcasts: PageModel.hasSubscriptions && (hint.source.kind === "podcasts" || PageModel.section === "podcasts")

    // The words, and what the button says and does if there is one.
    readonly property var says: {
        const kind = PageModel.kind;
        const part = kind === "library" ? PageModel.section : "";
        if (PageModel.needsSignIn) {
            const expired = Account.state === "expired";
            const words = expired ? qsTr("Your sign-in is no longer accepted. Sign in again to see this.") : qsTr("Sign in to see this.");
            return Account.available ? {
                "text": words,
                "button": expired ? qsTr("Sign in again") : qsTr("Sign in"),
                "act": () => hint.signInRequested()
            } : {
                "text": words
            };
        }
        // A source that plays from folders has nothing until it has one.
        const folders = hint.source.folders ?? null;
        if (folders && folders.length === 0)
            return {
                "text": qsTr("Choose a folder with music in it, and it is listed here."),
                "button": qsTr("Choose a music folder"),
                "act": () => hint.settingsRequested("sources")
            };
        if (part === "playlists" && hint.makesPlaylists)
            return {
                "text": hint.offlineSource ? qsTr("An offline playlist can hold songs of any source.") : qsTr("There are no playlists yet."),
                "button": qsTr("New playlist"),
                "act": () => hint.newPlaylistRequested()
            };
        if (hint.offlineSource && (part.length > 0 || kind === "home"))
            return {
                "text": Sources.savable.length > 0 ? qsTr("Nothing is saved yet. Choose \"Save for offline\" in a song's menu, or on an album or a playlist.") : qsTr("Nothing is saved yet, and no source that is on can save songs right now.")
            };
        if (hint.podcasts && (part.length > 0 || kind === "home"))
            return Sources.hasSearch ? {
                "text": qsTr("Podcasts you follow are listed here. Find one, open it and press \"Follow\"."),
                "button": qsTr("Find a podcast"),
                "act": () => hint.searchRequested()
            } : {
                "text": qsTr("Podcasts you follow are listed here.")
            };
        // How its look through the folders stands.
        if (folders && part === "playlists")
            return {
                "text": qsTr("There are no playlist files in the folders.")
            };
        if (folders && (part.length > 0 || kind === "home") && hint.source.note.length > 0)
            return {
                "text": hint.source.note,
                "button": qsTr("Choose folders"),
                "act": () => hint.settingsRequested("sources")
            };
        if (part === "liked" && Sources.ratable.indexOf(Sources.current) >= 0)
            return {
                "text": hint.radio ? qsTr("Press the heart beside a station to keep it here.") : qsTr("Press the heart beside a song to keep it here.")
            };
        if (part === "history")
            return {
                "text": qsTr("What you play is listed here.")
            };
        if (part === "uploads")
            return {
                "text": qsTr("Nothing has been uploaded to this account.")
            };
        if (part === "playlists")
            return {
                "text": qsTr("There are no playlists here.")
            };
        if (part.length > 0)
            return {
                "text": qsTr("There is nothing in this part of the library.")
            };
        if (kind === "playlist" && hint.ownPlaylist)
            return {
                "text": hint.offlinePlaylist ? qsTr("This playlist is empty. Choose \"Add to offline playlist\" in a song's menu.") : qsTr("This playlist is empty. Choose \"Add to playlist\" in a song's menu.")
            };
        if (kind === "playlist")
            return {
                "text": qsTr("This playlist is empty.")
            };
        if (kind === "podcast")
            return {
                "text": qsTr("This podcast has no episodes.")
            };
        if (kind === "album" || kind === "artist")
            return {
                "text": qsTr("There are no songs here.")
            };
        return {
            "text": qsTr("%1 has nothing to show here right now.").arg(Sources.currentName)
        };
    }

    spacing: Theme.spacing * 2

    Label {
        textFormat: Text.PlainText
        width: hint.width
        text: hint.says.text
        color: Theme.textMuted
        wrapMode: Text.WordWrap
        horizontalAlignment: Text.AlignHCenter
    }

    PageButton {
        id: button

        anchors.horizontalCenter: parent.horizontalCenter
        visible: hint.offers
        primary: true
        text: hint.says.button ?? ""
        onClicked: hint.says.act()
    }
}
