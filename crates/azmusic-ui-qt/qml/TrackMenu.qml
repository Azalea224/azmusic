// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// What can be done with a track on a row: queue it, start a radio from it,
// go to its artist or album, copy a link to it, save it to play offline
// or put it in an offline playlist and, signed in, like or dislike it or
// put it in a playlist of its service, one there already or a new one.
//
// The list that owns the row does the queueing and the saving, since it
// has the whole track, so this only says what was picked. Rating and the
// service's playlists go straight to `Account`.
import QtQuick
import QtQuick.Controls.Basic
import io.github.azalea224.azmusic

ThemedMenu {
    id: menu

    // The row the menu was opened for, and what is on it.
    property int row: -1
    property string trackId: ""
    property string artistId: ""
    property string albumId: ""
    property bool liked: false
    property bool disliked: false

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

    // Opens the menu for a row of a list with the roles of `ItemRow`: at
    // the pointer, or by `anchor`, the row, when it was asked for from
    // the keyboard.
    function openFor(row, trackId, artistId, albumId, liked, disliked, anchor) {
        menu.row = row;
        menu.trackId = trackId;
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

    ThemedMenuItem {
        text: qsTr("Play next")
        onTriggered: menu.playNextRequested(menu.row)
    }

    ThemedMenuItem {
        text: qsTr("Add to queue")
        onTriggered: menu.enqueueRequested(menu.row)
    }

    ThemedMenuItem {
        text: qsTr("Start radio")
        onTriggered: menu.radioRequested(menu.row)
    }

    ThemedMenuItem {
        text: qsTr("Go to artist")
        enabled: menu.artistId.length > 0
        onTriggered: menu.pageRequested("artist", menu.artistId)
    }

    ThemedMenuItem {
        text: qsTr("Go to album")
        enabled: menu.albumId.length > 0
        onTriggered: menu.pageRequested("album", menu.albumId)
    }

    // An entry that is not shown is switched off as well: the arrow keys
    // pass over an entry that is off, and would stop on one that is only
    // out of sight.
    ThemedMenuItem {
        visible: menu.shareLink.length > 0
        enabled: menu.shareLink.length > 0
        text: qsTr("Share: copy link")
        onTriggered: clipboard.share(menu.shareLink)
    }

    // Saving. A song that is not saved is offered to be, where its
    // source can; one that is saved, or on its way, is offered to be let
    // go of, whether or not its source could save it again.
    ThemedMenuItem {
        readonly property bool offered: menu.canSave && (menu.saveWord === "no" || menu.saveWord === "failed")

        visible: offered
        enabled: offered
        text: menu.saveWord === "failed" ? qsTr("Try saving for offline again") : qsTr("Save for offline")
        onTriggered: menu.saveRequested(menu.row)
    }

    ThemedMenuItem {
        readonly property bool offered: menu.saveWord === "saved" || menu.saveWord === "waiting" || menu.saveWord === "saving" || (menu.saveWord === "failed" && !menu.canSave)

        visible: offered
        enabled: offered
        text: menu.saveWord === "saved" ? qsTr("Remove saved copy") : menu.saveWord === "failed" ? qsTr("Forget the failed save") : qsTr("Do not save for offline")
        onTriggered: Offline.removeSaved(menu.trackId)
    }

    // For a song of any source: an offline playlist mixes them.
    ThemedMenuItem {
        visible: Offline.available
        enabled: Offline.available
        text: qsTr("Add to offline playlist...")
        // The first menu closes as this is picked; the list of playlists
        // opens where it was.
        onTriggered: offlinePlaylists.follow(menu)
    }

    ThemedMenuItem {
        visible: menu.inOfflinePlaylist
        enabled: menu.inOfflinePlaylist
        text: qsTr("Remove from playlist")
        onTriggered: Account.removeFromPlaylist(menu.playlistId, menu.trackId)
    }

    ThemedMenuItem {
        visible: menu.canRate
        enabled: menu.canRate
        text: menu.liked ? qsTr("Remove from liked songs") : qsTr("Like")
        onTriggered: Account.rate(menu.trackId, !menu.liked)
    }

    ThemedMenuItem {
        visible: menu.canRate
        enabled: menu.canRate
        text: menu.disliked ? qsTr("Remove dislike") : qsTr("Dislike")
        onTriggered: Account.dislike(menu.trackId, !menu.disliked)
    }

    ThemedMenuItem {
        visible: menu.signedIn
        // Also with no playlist yet: a new one can be made there.
        enabled: menu.signedIn
        text: qsTr("Add to playlist...")
        // The first menu closes as this is picked; the list of playlists
        // opens where it was.
        onTriggered: {
            if (menu.byKey) {
                playlists.popup(menu.parent, menu.x, menu.y);
                playlists.currentIndex = 0;
            } else {
                playlists.popup();
            }
        }
    }

    ThemedMenuItem {
        visible: menu.signedIn && menu.playlistId.length > 0 && !menu.inOfflinePlaylist
        enabled: menu.signedIn && menu.playlistId.length > 0 && !menu.inOfflinePlaylist
        text: qsTr("Remove from playlist")
        onTriggered: Account.removeFromPlaylist(menu.playlistId, menu.trackId)
    }

    // What puts the link on the clipboard. It is a property and not a
    // child, or the menu would list it as an entry.
    property LinkClipboard linkClipboard: LinkClipboard {
        id: clipboard
    }

    // The offline playlists a track can be added to.
    property OfflinePlaylistMenu offlinePlaylistMenu: OfflinePlaylistMenu {
        id: offlinePlaylists

        onNewRequested: menu.newOfflinePlaylistRequested(menu.row, menu.trackId)
        onPicked: playlistId => menu.offlineAddRequested(menu.row, menu.trackId, playlistId)
    }

    // The playlists a track can be added to.
    property ThemedMenu playlistMenu: ThemedMenu {
        id: playlists

        // Always there, so a track can be put in a playlist by somebody
        // who has none yet. The playlists follow it.
        ThemedMenuItem {
            text: qsTr("New playlist...")
            onTriggered: menu.newPlaylistRequested(menu.trackId)
        }

        Instantiator {
            model: Account.playlistNames

            delegate: Action {
                required property int index
                required property string modelData

                text: modelData
                onTriggered: Account.addToPlaylist(Account.playlistIds[index], menu.trackId)
            }

            onObjectAdded: (index, object) => playlists.insertAction(index + 1, object)
            onObjectRemoved: (index, object) => playlists.removeAction(object)
        }
    }
}
