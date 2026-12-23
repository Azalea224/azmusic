// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// What can be done with a track on a row: queue it, start a radio from it,
// go to its artist or album and, signed in, like or dislike it or put it
// in a playlist, one there already or a new one.
//
// The list that owns the row does the queueing, so this only says what was
// picked. Rating and playlists go straight to `Account`.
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

    readonly property bool signedIn: Account.state === "in"

    signal playNextRequested(int row)
    signal enqueueRequested(int row)
    signal radioRequested(int row)
    // `kind` and `id` are what `PageModel.open` takes.
    signal pageRequested(string kind, string id)
    // Sent when the user asks for a new playlist to put the track in.
    signal newPlaylistRequested(string trackId)

    // Opens the menu for a row of a list with the roles of `ItemRow`.
    function openFor(row, trackId, artistId, albumId, liked, disliked) {
        menu.row = row;
        menu.trackId = trackId;
        menu.artistId = artistId;
        menu.albumId = albumId;
        menu.liked = liked;
        menu.disliked = disliked;
        menu.popup();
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

    ThemedMenuItem {
        visible: menu.signedIn
        text: menu.liked ? qsTr("Remove from liked songs") : qsTr("Like")
        onTriggered: Account.rate(menu.trackId, !menu.liked)
    }

    ThemedMenuItem {
        visible: menu.signedIn
        text: menu.disliked ? qsTr("Remove dislike") : qsTr("Dislike")
        onTriggered: Account.dislike(menu.trackId, !menu.disliked)
    }

    ThemedMenuItem {
        visible: menu.signedIn
        text: qsTr("Add to playlist...")
        // The first menu closes as this is picked; the list of playlists
        // opens where it was.
        onTriggered: playlists.popup()
    }

    ThemedMenuItem {
        visible: menu.signedIn && menu.playlistId.length > 0
        text: qsTr("Remove from playlist")
        onTriggered: Account.removeFromPlaylist(menu.playlistId, menu.trackId)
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
