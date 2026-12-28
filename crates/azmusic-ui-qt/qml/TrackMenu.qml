// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// What can be done with a song on a row, on any page and in the queue, in
// four groups: play it, keep it, go to what it is of, and take it away.
//
// The list that owns the row does the queueing and the saving, since it
// has the whole track, so this only says what was picked. Rating and the
// service's playlists go straight to `Account`.
//
// An entry that is not shown is switched off as well: the arrow keys pass
// over an entry that is off, and would stop on one that is only out of
// sight. A line between two groups is there while both have an entry.
import QtQuick
import QtQuick.Controls.Basic
import io.github.azalea224.azmusic

ThemedMenu {
    id: menu

    // The row the menu was opened for, and what is on it.
    property int row: -1
    property string trackId: ""
    property string songTitle: ""
    property string artistId: ""
    property string albumId: ""
    property bool liked: false
    property bool disliked: false

    // Whether the row is one of the queue: it can then be jumped to,
    // moved and taken out, and is not added to the queue once more.
    property bool queued: false
    // For such a row: the row that is playing, and how many there are.
    property int currentRow: -1
    property int rows: 0

    // The playlist the row is in, when it is one the user may take tracks
    // out of; empty otherwise.
    property string playlistId: ""

    // The address of the track's own page at its service, for sharing;
    // empty for a track that has none. It is made from the track's id
    // alone, so it carries none of what a service adds to the links it
    // hands out to tell who shared them.
    property string shareLink: ""

    // How the track stands with being saved to play offline, and whether
    // its source can save it: both as they were when the menu opened.
    property string saveWord: "no"
    property bool canSave: false

    // Whether the playlist the row is in is one kept on this computer.
    // Taking a song out of it needs nobody signed in anywhere.
    readonly property bool inOfflinePlaylist: menu.playlistId.length > 0 && Offline.sourceId.length > 0 && menu.playlistId.split(":")[0] === Offline.sourceId

    // The source the track is from: the part of its id before the colon.
    readonly property string sourceId: menu.trackId.split(":")[0]
    // Whether the track can be liked: that is its own source's to
    // offer, whichever source is on show.
    readonly property bool canRate: Sources.ratable.indexOf(menu.sourceId) >= 0
    // Whether the playlists at hand can take the track. They are those
    // of the source on show, and a track goes into a playlist of its
    // own source, where that takes changes to them.
    readonly property bool signedIn: Account.state === "in" && Account.editsPlaylists && menu.sourceId === Sources.current

    // Saving. A song that is not saved is offered to be, where its
    // source can; one that is saved, or on its way, is offered to be let
    // go of, whether or not its source could save it again.
    readonly property bool canKeep: menu.canSave && (menu.saveWord === "no" || menu.saveWord === "failed")
    readonly property bool canLetGo: menu.saveWord === "saved" || menu.saveWord === "waiting" || menu.saveWord === "saving" || (menu.saveWord === "failed" && !menu.canSave)

    // Whether there is a playlist the song could go into, one still to
    // be made included: any song into one on this computer.
    readonly property bool canAdd: menu.signedIn || Offline.available
    readonly property bool canTakeOut: menu.playlistId.length > 0 && (menu.inOfflinePlaylist || menu.signedIn)

    signal playNextRequested(int row)
    signal enqueueRequested(int row)
    signal radioRequested(int row)
    // `kind` and `id` are what `PageModel.open` takes.
    signal pageRequested(string kind, string id)
    // Sent when the user asks for a new playlist to put the track in.
    signal newPlaylistRequested(string trackId)
    // Sent when the user asks for the track to be saved to play offline.
    signal saveRequested(int row)
    // Sent when the user picks an offline playlist to add the track to,
    // or asks for a new one to put it in.
    signal offlineAddRequested(int row, string trackId, string playlistId)
    signal newOfflinePlaylistRequested(int row, string trackId)
    // Sent for a row of the queue: to jump to it, to move it to another
    // row, and to take it out.
    signal playRequested(int row)
    signal moveRequested(int row, int to)
    signal removeRequested(int row)

    // Opens the menu for a row of a list with the roles of `ItemRow`: at
    // the pointer, or by `anchor`, the row, when it was asked for from
    // the keyboard. `title` is what the song is called, for the window
    // that puts it in a playlist to say; it can be left out.
    function openFor(row, trackId, artistId, albumId, liked, disliked, anchor, title) {
        menu.row = row;
        menu.trackId = trackId;
        menu.songTitle = title ?? "";
        menu.artistId = artistId;
        menu.albumId = albumId;
        menu.liked = liked;
        menu.disliked = disliked;
        menu.shareLink = Sources.trackLink(trackId);
        menu.saveWord = Offline.available ? Offline.stateOf(trackId) : "no";
        menu.canSave = Offline.available && Sources.canSave(trackId);
        // Where the server was away when they were last asked for.
        if (menu.signedIn)
            Account.retryPlaylists();
        menu.popupFor(anchor);
    }

    width: Theme.baseSize * (menu.queued ? 20 : 17)

    // Play it.
    ThemedMenuItem {
        visible: menu.queued
        enabled: menu.queued
        glyph: "play"
        text: qsTr("Play now")
        onTriggered: menu.playRequested(menu.row)
    }

    ThemedMenuItem {
        // In the queue that is behind the song that is playing, wherever
        // this one is now.
        enabled: !menu.queued || (menu.row !== menu.currentRow && menu.row !== menu.currentRow + 1)
        glyph: "play-next"
        text: qsTr("Play next")
        onTriggered: {
            if (menu.queued)
                menu.moveRequested(menu.row, menu.row > menu.currentRow ? menu.currentRow + 1 : menu.currentRow);
            else
                menu.playNextRequested(menu.row);
        }
    }

    ThemedMenuItem {
        visible: !menu.queued
        enabled: !menu.queued
        glyph: "queue"
        text: qsTr("Add to queue")
        onTriggered: menu.enqueueRequested(menu.row)
    }

    ThemedMenuItem {
        visible: menu.queued
        enabled: menu.queued && menu.row > 0
        glyph: "move-up"
        text: qsTr("Move up")
        note: qsTr("Alt+Up")
        onTriggered: menu.moveRequested(menu.row, menu.row - 1)
    }

    ThemedMenuItem {
        visible: menu.queued
        enabled: menu.queued && menu.row >= 0 && menu.row < menu.rows - 1
        glyph: "move-down"
        text: qsTr("Move down")
        note: qsTr("Alt+Down")
        onTriggered: menu.moveRequested(menu.row, menu.row + 1)
    }

    ThemedMenuItem {
        glyph: "radio"
        text: qsTr("Start radio")
        onTriggered: menu.radioRequested(menu.row)
    }

    // Keep it.
    ThemedMenuSeparator {
        visible: menu.canRate || menu.canKeep || menu.canAdd
    }

    ThemedMenuItem {
        visible: menu.canRate
        enabled: menu.canRate
        glyph: menu.liked ? "heart-filled" : "heart"
        text: menu.liked ? qsTr("Remove from liked songs") : qsTr("Like")
        onTriggered: Account.rate(menu.trackId, !menu.liked)
    }

    ThemedMenuItem {
        visible: menu.canRate
        enabled: menu.canRate
        glyph: menu.disliked ? "thumb-down-filled" : "thumb-down"
        text: menu.disliked ? qsTr("Remove dislike") : qsTr("Dislike")
        onTriggered: Account.dislike(menu.trackId, !menu.disliked)
    }

    ThemedMenuItem {
        visible: menu.canKeep
        enabled: menu.canKeep
        glyph: "download"
        text: menu.saveWord === "failed" ? qsTr("Try saving for offline again") : qsTr("Save for offline")
        onTriggered: menu.saveRequested(menu.row)
    }

    // Also with no playlist yet: a new one can be made there.
    ThemedMenuItem {
        visible: menu.canAdd
        enabled: menu.canAdd
        glyph: "add-to-playlist"
        text: qsTr("Add to playlist\u2026")
        onTriggered: menu.playlistWindow().openFor(menu.row, menu.trackId, menu.songTitle)
    }

    // Go to what it is of. These are always there, if switched off for a
    // song that names no artist or album.
    ThemedMenuSeparator {}

    ThemedMenuItem {
        enabled: menu.artistId.length > 0
        glyph: "artist"
        text: qsTr("Go to artist")
        onTriggered: menu.pageRequested("artist", menu.artistId)
    }

    ThemedMenuItem {
        enabled: menu.albumId.length > 0
        glyph: "album"
        text: qsTr("Go to album")
        onTriggered: menu.pageRequested("album", menu.albumId)
    }

    ThemedMenuItem {
        visible: menu.shareLink.length > 0
        enabled: menu.shareLink.length > 0
        glyph: "link"
        text: qsTr("Share: copy link")
        onTriggered: clipboard.share(menu.shareLink)
    }

    // Take it away.
    ThemedMenuSeparator {
        visible: menu.canTakeOut || menu.queued || menu.canLetGo
    }

    ThemedMenuItem {
        visible: menu.canTakeOut
        enabled: menu.canTakeOut
        glyph: "remove"
        text: qsTr("Remove from this playlist")
        onTriggered: Account.removeFromPlaylist(menu.playlistId, menu.trackId)
    }

    ThemedMenuItem {
        visible: menu.queued
        enabled: menu.queued
        glyph: "remove"
        text: qsTr("Remove from queue")
        note: qsTr("Delete")
        onTriggered: menu.removeRequested(menu.row)
    }

    ThemedMenuItem {
        visible: menu.canLetGo
        enabled: menu.canLetGo
        glyph: menu.saveWord === "saved" ? "delete" : "remove"
        text: menu.saveWord === "saved" ? qsTr("Remove saved copy") : menu.saveWord === "failed" ? qsTr("Forget the failed save") : qsTr("Do not save for offline")
        onTriggered: Offline.removeSaved(menu.trackId)
    }

    // What puts the link on the clipboard. It is a property and not a
    // child, or the menu would list it as an entry.
    property LinkClipboard linkClipboard: LinkClipboard {
        id: clipboard
    }

    // The window for putting the song in a playlist, made the first time
    // it is asked for. It is the menu's own, so that a page has nothing
    // to do with it but to answer what it asks for.
    property AddToPlaylistDialog playlistsMade: null

    property Component playlistsComponent: Component {
        AddToPlaylistDialog {
            onNewRequested: trackId => menu.newPlaylistRequested(trackId)
            onNewOfflineRequested: (row, trackId) => menu.newOfflinePlaylistRequested(row, trackId)
            onOfflinePicked: (row, trackId, playlistId) => menu.offlineAddRequested(row, trackId, playlistId)
        }
    }

    function playlistWindow() {
        if (!menu.playlistsMade)
            menu.playlistsMade = menu.playlistsComponent.createObject(menu.parent);
        return menu.playlistsMade;
    }
}
