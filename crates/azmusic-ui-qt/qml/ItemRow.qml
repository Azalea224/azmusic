// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// A row of a list that mixes kinds: a track, an album, an artist, a
// playlist or a podcast, as the search results and the catalogue pages
// hold them. It is a track row that also takes the roles those lists have.
// An episode of a podcast is a track here, with a line more.
import QtQuick
import io.github.azalea224.azmusic

TrackRow {
    id: row

    // "track", "album", "artist", "playlist" or "podcast".
    required property string kind
    // The address of the row's picture.
    required property string art
    // The heading the row is listed under.
    required property string section
    // What to open for a row that is not a track.
    required property string pageId
    // The pages a track or an album leads to; empty when there is none.
    required property string artistId
    required property string albumId
    // A track's own id; empty for anything else.
    required property string trackId
    // Whether the signed-in user has liked the track.
    required property bool liked
    // What an episode of a podcast is about; empty for anything else.
    required property string detail

    detailLine: row.detail

    artSource: row.art
    // Only a track has things to do besides opening it.
    hasMenu: row.kind === "track"
    canLike: row.kind === "track" && Account.state === "in"
    isLiked: row.liked
    onLikeToggled: Account.rate(row.trackId, !row.liked)
    Accessible.name: row.kind === "track" ? qsTr("%1 by %2").arg(row.title).arg(row.artists) : qsTr("%1, %2").arg(row.title).arg(row.artists)
}
