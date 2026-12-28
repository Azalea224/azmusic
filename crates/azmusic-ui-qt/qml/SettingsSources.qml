// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The settings' Sources tab: where the music comes from. A line for each
// source, and under it the ones that can be installed beside azmusic.
import QtQuick
import QtQuick.Dialogs
import QtQuick.Layouts
import io.github.azalea224.azmusic

SettingsTab {
    id: page

    // Asked for by a source's "Sign in": the source's id.
    signal signInRequested(string sourceId)
    // Sent when a source is to be switched on that the user has yet to
    // agree to something for: the source's id, its name and its words.
    signal noticeRequested(string sourceId, string name, string words)

    // The music sources there are, from the `Sources` singleton's JSON.
    readonly property var sources: {
        try {
            return JSON.parse(Sources.rows);
        } catch (error) {
            return [];
        }
    }
    // Their ids, as text that only changes when a source comes or goes:
    // the list below is then built once, and a switch keeps the keyboard
    // while what it shows changes.
    readonly property string sourceIdText: page.sources.map(source => source.id).join(" ")
    readonly property var sourceIds: page.sourceIdText.length > 0 ? page.sourceIdText.split(" ") : []

    // The music sources that can be installed beside azmusic and are not.
    readonly property var addOns: {
        try {
            return JSON.parse(Sources.addOns);
        } catch (error) {
            return [];
        }
    }

    // Only used where the desktop has no folder chooser of its own to
    // ask: see `Sources.chooseFolder`.
    FolderDialog {
        id: folderChooser

        // The source the folder is for.
        property string sourceId: ""

        title: qsTr("Choose a folder of music")
        // The folder comes as an address, with spaces and the like escaped.
        onAccepted: Sources.addFolder(folderChooser.sourceId, decodeURIComponent(folderChooser.selectedFolder.toString().replace(/^file:\/\//, "")))
    }

    // Only used where the desktop has no file chooser of its own to
    // ask: see `Sources.chooseList`.
    FileDialog {
        id: listChooser

        // The source the list is for.
        property string sourceId: ""

        title: qsTr("Choose a list of podcasts")
        nameFilters: [qsTr("Podcast lists (*.opml *.xml)"), qsTr("All files (*)")]
        // The file comes as an address, with spaces and the like escaped.
        onAccepted: Sources.importList(listChooser.sourceId, decodeURIComponent(listChooser.selectedFile.toString().replace(/^file:\/\//, "")))
    }

    Connections {
        target: Sources

        function onChooserUnavailable(id) {
            folderChooser.sourceId = id;
            folderChooser.open();
        }

        function onListChooserUnavailable(id) {
            listChooser.sourceId = id;
            listChooser.open();
        }
    }

    SettingHint {
        Layout.bottomMargin: Theme.spacing / 2
        text: qsTr("A source that is off is asked nothing. One always stays on.")
    }

    Repeater {
        model: page.sourceIds

        SourceSettings {
            required property string modelData

            sourceId: modelData
            row: page.sources.find(candidate => candidate.id === modelData) ?? ({})
            onSignInRequested: page.signInRequested(modelData)
            onNoticeRequested: words => page.noticeRequested(modelData, row.name, words)
        }
    }

    // Sources that are programs of their own. azmusic says where they are
    // and fetches nothing.
    SettingHeading {
        visible: page.addOns.length > 0
        text: qsTr("More sources")
    }

    SettingHint {
        visible: page.addOns.length > 0
        text: qsTr("Programs you install yourself. %1 downloads none of them, and lists them above once it is started again.").arg(App.name)
    }

    Repeater {
        model: page.addOns

        SettingRow {
            id: addOn

            required property var modelData

            text: addOn.modelData.name
            // What it is, and what the user risks with it.
            hint: addOn.modelData.about + "\n" + addOn.modelData.risk

            PageButton {
                text: qsTr("How to get it")
                Accessible.name: qsTr("How to get %1").arg(addOn.modelData.name)
                Accessible.description: qsTr("Opens a page in your web browser")
                onClicked: Qt.openUrlExternally(addOn.modelData.page)
            }
        }
    }
}
