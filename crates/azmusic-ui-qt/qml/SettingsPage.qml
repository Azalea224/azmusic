// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The settings: where music comes from, how azmusic looks, how its
// window behaves, what plays when the queue ends, how songs are saved to
// play offline, whether the song is shown on Discord, which plugins run
// and how azmusic is updated.
//
// Nothing here keeps a setting. Each control shows what `Sources`,
// `Theme` or `Preferences` says and asks them for a change, which goes
// to the core and comes back to every part of the interface.

import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Dialogs
import QtQuick.Layouts
import io.github.azalea224.azmusic

Item {
    id: page

    // Asked for by the button under "About".
    signal diagnosticsRequested
    // Asked for by a music source's "Sign in": the source's id.
    signal signInRequested(string sourceId)
    // Sent when a music source is to be switched on that the user has yet
    // to agree to something for: the source's id, its name and its words.
    signal noticeRequested(string sourceId, string name, string words)

    // The music sources there are, from the `Sources` singleton's JSON.
    readonly property var sources: {
        try {
            return JSON.parse(Sources.rows);
        } catch (error) {
            return [];
        }
    }
    // Their ids, as text that only changes when a source comes or
    // goes: the list below is then built once, and a switch keeps the
    // keyboard while what it shows changes.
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

    // The plugins there are, from the `Plugins` singleton's JSON.
    readonly property var plugins: {
        try {
            return JSON.parse(Plugins.list);
        } catch (error) {
            return [];
        }
    }

    // The plugin whose switch the keyboard is on, if it is on one.
    property string pluginKeyboard: ""

    // The name of a group of settings.
    component Heading: Label {
        textFormat: Text.PlainText
        Layout.fillWidth: true
        Layout.topMargin: Theme.spacing * 2
        color: Theme.text
        font.pixelSize: Theme.baseSize * 1.3
        font.weight: Font.DemiBold
        Accessible.role: Accessible.Heading
    }

    // The name of one setting.
    component Name: Label {
        textFormat: Text.PlainText
        Layout.fillWidth: true
        Layout.topMargin: Theme.spacing
        color: Theme.text
        font.weight: Font.DemiBold
    }

    // A sentence about a setting.
    component Hint: Label {
        textFormat: Text.PlainText
        Layout.fillWidth: true
        color: Theme.textMuted
        wrapMode: Text.WordWrap
    }

    Flickable {
        id: scroll

        anchors.fill: parent
        contentWidth: width
        contentHeight: content.implicitHeight + Theme.spacing * 6
        clip: true
        boundsBehavior: Flickable.StopAtBounds

        ScrollBar.vertical: ScrollBar {
            policy: ScrollBar.AsNeeded
        }

        WheelScroll {
            id: paging

            view: scroll
        }

        Keys.onPressed: event => paging.key(event)

        ColumnLayout {
            id: content

            x: Theme.spacing * 3
            y: Theme.spacing * 3
            width: Math.min(scroll.width - Theme.spacing * 6, Theme.baseSize * 64)
            spacing: Theme.spacing

            Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                text: qsTr("Settings")
                color: Theme.text
                font.pixelSize: Theme.baseSize * 1.8
                font.weight: Font.DemiBold
                Accessible.role: Accessible.Heading
            }

            Heading {
                text: qsTr("Music sources")
            }

            Hint {
                text: qsTr("Where the music comes from. A source that is switched off is not shown and is asked nothing. With more than one switched on, the list at the top of the sidebar picks the one whose home, search and library are on show; the queue can hold songs from all of them.")
            }

            Repeater {
                model: page.sourceIds

                ColumnLayout {
                    id: source

                    required property string modelData

                    // How this source stands now.
                    readonly property var row: page.sources.find(candidate => candidate.id === source.modelData) ?? ({})
                    readonly property bool switchedOn: source.row.on === true
                    readonly property bool hasAccount: (source.row.signIn ?? []).length > 0
                    readonly property string account: source.row.state ?? "out"
                    // The folders it plays from, for one that plays from
                    // folders.
                    readonly property bool playsFolders: Array.isArray(source.row.folders)
                    readonly property var folders: source.playsFolders ? source.row.folders : []
                    // The application it is asked in the name of, for one
                    // whose service wants an application registered.
                    readonly property var application: source.row.application ?? null
                    // What there is to agree to before it is switched on.
                    readonly property var notice: source.row.notice ?? null
                    readonly property bool needsAgreeing: source.notice !== null && !source.notice.agreed
                    // The one source that is on cannot be switched off.
                    readonly property bool onlyOne: source.switchedOn && Sources.count <= 1

                    Layout.fillWidth: true
                    Layout.topMargin: Theme.spacing
                    spacing: Theme.spacing / 2

                    ThemedSwitch {
                        id: sourceSwitch

                        Layout.fillWidth: true
                        leftPadding: 0
                        text: source.row.name ?? ""
                        enabled: !source.onlyOne
                        onToggled: {
                            if (!checked || !source.needsAgreeing) {
                                Sources.setEnabled(source.modelData, checked);
                                return;
                            }
                            // It comes on once the user has agreed, and
                            // until then does not look as if it were.
                            // Not by setting `checked`, which would end
                            // the binding below.
                            sourceSwitch.toggle();
                            page.noticeRequested(source.modelData, source.row.name, source.notice.words);
                        }

                        Binding {
                            sourceSwitch.checked: source.switchedOn
                        }
                    }

                    Hint {
                        visible: source.onlyOne && page.sourceIds.length > 1
                        text: qsTr("This is the only source switched on. Switch another on to switch this one off.")
                    }

                    Hint {
                        visible: source.needsAgreeing
                        text: qsTr("There is something to read and agree to before it is switched on.")
                    }

                    Hint {
                        visible: source.switchedOn && source.hasAccount
                        text: source.account === "in" ? qsTr("Signed in as %1").arg(source.row.account ?? "") : source.account === "expired" ? qsTr("Your sign-in is no longer accepted") : qsTr("Not signed in")
                        color: source.account === "expired" ? Theme.danger : Theme.textMuted
                    }

                    // What whoever looks after the source says about it:
                    // how a look through folders stands, for one.
                    Hint {
                        visible: source.switchedOn && text.length > 0
                        text: source.row.note ?? ""
                    }

                    RowLayout {
                        Layout.fillWidth: true
                        visible: source.switchedOn && source.hasAccount
                        spacing: Theme.spacing

                        PageButton {
                            visible: source.account !== "in"
                            text: source.account === "expired" ? qsTr("Sign in again") : qsTr("Sign in")
                            Accessible.name: qsTr("Sign in to %1").arg(source.row.name ?? "")
                            onClicked: page.signInRequested(source.modelData)
                        }

                        PageButton {
                            visible: source.account !== "out"
                            text: qsTr("Sign out")
                            Accessible.name: qsTr("Sign out of %1").arg(source.row.name ?? "")
                            onClicked: Sources.signOut(source.modelData)
                        }

                        Item {
                            Layout.fillWidth: true
                        }
                    }

                    // The application registered at the service, for a
                    // source that needs one: how to come by one, and the
                    // id of the user's own.
                    ColumnLayout {
                        Layout.fillWidth: true
                        visible: source.switchedOn && source.application !== null
                        spacing: Theme.spacing / 2

                        Hint {
                            text: source.application?.advice ?? ""
                        }

                        RowLayout {
                            Layout.fillWidth: true
                            spacing: Theme.spacing

                            TextField {
                                id: applicationId

                                readonly property string named: source.application?.id ?? ""

                                Layout.fillWidth: true
                                Layout.maximumWidth: Theme.baseSize * 28
                                implicitHeight: Theme.baseSize * 2.6
                                leftPadding: Theme.spacing * 1.5
                                rightPadding: Theme.spacing * 1.5
                                color: Theme.text
                                selectionColor: Theme.accent
                                selectedTextColor: Theme.accentText
                                placeholderText: source.application?.builtIn === true ? qsTr("azmusic's own is used") : qsTr("Client ID")
                                placeholderTextColor: Theme.textMuted
                                maximumLength: 128
                                inputMethodHints: Qt.ImhNoPredictiveText | Qt.ImhNoAutoUppercase
                                Accessible.name: qsTr("The client ID of your %1 application").arg(source.row.name ?? "")
                                onAccepted: Sources.setApplication(source.modelData, applicationId.text)

                                // Follows the setting, which the button
                                // changes by way of the core.
                                onNamedChanged: applicationId.text = applicationId.named
                                Component.onCompleted: applicationId.text = applicationId.named

                                background: Rectangle {
                                    radius: Theme.radius
                                    color: Theme.surface
                                    border.width: applicationId.activeFocus ? 2 : 1
                                    border.color: applicationId.activeFocus ? Theme.accent : Theme.border
                                }
                            }

                            PageButton {
                                text: qsTr("Save")
                                // Not by way of `named`: asked for the
                                // first time from here, it would change
                                // the text while this is worked out.
                                enabled: applicationId.text.trim() !== (source.application?.id ?? "")
                                Accessible.name: qsTr("Save the client ID")
                                onClicked: Sources.setApplication(source.modelData, applicationId.text)
                            }

                            PageButton {
                                text: qsTr("Open the page")
                                Accessible.name: qsTr("Open the page where a %1 application is registered").arg(source.row.name ?? "")
                                onClicked: Qt.openUrlExternally(source.application.page)
                            }

                            Item {
                                Layout.fillWidth: true
                            }
                        }
                    }

                    // The folders the music is played from, for a source
                    // that plays from folders.
                    ColumnLayout {
                        Layout.fillWidth: true
                        visible: source.switchedOn && source.playsFolders
                        spacing: Theme.spacing / 2

                        Hint {
                            text: source.folders.length > 0 ? qsTr("Music is played from these folders and the folders inside them:") : qsTr("No folder has been added yet. Add the folders your music is in.")
                        }

                        Repeater {
                            model: source.folders

                            RowLayout {
                                id: folder

                                required property string modelData

                                Layout.fillWidth: true
                                spacing: Theme.spacing

                                Label {
                                    textFormat: Text.PlainText
                                    Layout.fillWidth: true
                                    text: folder.modelData
                                    color: Theme.text
                                    elide: Text.ElideMiddle
                                    verticalAlignment: Text.AlignVCenter
                                }

                                PageButton {
                                    text: qsTr("Remove")
                                    Accessible.name: qsTr("Remove the folder %1").arg(folder.modelData)
                                    Accessible.description: qsTr("Nothing on disk is deleted")
                                    onClicked: Sources.removeFolder(source.modelData, folder.modelData)
                                }
                            }
                        }

                        PageButton {
                            text: qsTr("Add a folder...")
                            enabled: !Sources.choosing
                            onClicked: Sources.chooseFolder(source.modelData, qsTr("Choose a folder of music"))
                        }
                    }

                    // The shows another podcast program follows, for a
                    // source that takes a list of them.
                    ColumnLayout {
                        Layout.fillWidth: true
                        visible: source.switchedOn && Sources.importers.indexOf(source.modelData) >= 0
                        spacing: Theme.spacing / 2

                        Hint {
                            text: qsTr("Follow the podcasts another program follows: have it export them as an OPML file and pick that file here.")
                        }

                        PageButton {
                            text: qsTr("Import podcasts from a file...")
                            enabled: !Sources.choosing
                            Accessible.name: qsTr("Import podcasts into %1 from an OPML file").arg(source.row.name ?? "")
                            onClicked: Sources.chooseList(source.modelData, qsTr("Choose a list of podcasts"), qsTr("Podcast lists"), qsTr("All files"))
                        }
                    }
                }
            }

            // Sources that are programs of their own. azmusic says where
            // they are and fetches nothing.
            Heading {
                visible: page.addOns.length > 0
                text: qsTr("More sources")
            }

            Hint {
                visible: page.addOns.length > 0
                text: qsTr("Programs that add a source to %1. %1 does not download them: you install the ones you want, and they are listed above once %1 is started again.").arg(App.name)
            }

            Repeater {
                model: page.addOns

                ColumnLayout {
                    id: addOn

                    required property var modelData

                    Layout.fillWidth: true
                    Layout.topMargin: Theme.spacing
                    spacing: Theme.spacing / 2

                    Name {
                        Layout.topMargin: 0
                        text: addOn.modelData.name
                    }

                    Hint {
                        text: addOn.modelData.about
                    }

                    Hint {
                        text: addOn.modelData.risk
                    }

                    PageButton {
                        text: qsTr("How to get it")
                        Accessible.name: qsTr("How to get %1").arg(addOn.modelData.name)
                        Accessible.description: qsTr("Opens a page in your web browser")
                        onClicked: Qt.openUrlExternally(addOn.modelData.page)
                    }
                }
            }

            Heading {
                text: qsTr("Appearance")
            }

            Name {
                text: qsTr("Theme")
            }

            Hint {
                text: qsTr("System follows your desktop's Qt colours and Portal follows its light or dark setting, both as they change.")
            }

            Flow {
                Layout.fillWidth: true
                spacing: Theme.spacing

                Repeater {
                    model: Theme.themeIds

                    // One theme, drawn in its own colours.
                    AbstractButton {
                        id: card

                        required property int index
                        required property string modelData

                        readonly property string name: Theme.themeNames[card.index] ?? ""
                        // Background, panel, accent and text; empty for
                        // a file that cannot be used.
                        readonly property var look: (Theme.themeLooks[card.index] ?? "").split(" ")
                        readonly property bool usable: card.look.length === 4
                        readonly property bool chosen: Theme.themeId === card.modelData

                        width: Theme.baseSize * 12
                        height: Theme.baseSize * 4.4
                        text: card.name
                        Accessible.role: Accessible.RadioButton
                        Accessible.checked: card.chosen
                        onClicked: Theme.chooseTheme(card.modelData)
                        Keys.onReturnPressed: card.click()
                        Keys.onEnterPressed: card.click()

                        background: Rectangle {
                            radius: Theme.radius
                            color: card.usable ? card.look[0] : Theme.surface
                            border.width: card.chosen ? 3 : 1
                            border.color: card.chosen ? Theme.accent : Theme.border

                            // A ring outside the card while the keyboard
                            // is on it, so it shows on the chosen one too.
                            Rectangle {
                                anchors.fill: parent
                                anchors.margins: -3
                                visible: card.visualFocus
                                radius: parent.radius + 3
                                color: "transparent"
                                border.width: 2
                                border.color: Theme.text
                            }
                        }

                        contentItem: Item {
                            // The theme's panel colour, as the sidebar
                            // would show it.
                            Rectangle {
                                x: 4
                                y: 4
                                width: parent.width * 0.22
                                height: parent.height - 8
                                radius: Math.max(0, Theme.radius - 3)
                                visible: card.usable
                                color: card.usable ? card.look[1] : "transparent"
                            }

                            Label {
                                textFormat: Text.PlainText
                                anchors.left: parent.left
                                anchors.right: dot.left
                                anchors.verticalCenter: parent.verticalCenter
                                anchors.leftMargin: parent.width * 0.22 + Theme.spacing * 1.5
                                anchors.rightMargin: Theme.spacing / 2
                                text: card.name
                                color: card.usable ? card.look[3] : Theme.danger
                                elide: Text.ElideRight
                                maximumLineCount: 2
                                wrapMode: Text.WordWrap
                                font.pixelSize: Theme.baseSize * 0.95
                            }

                            Rectangle {
                                id: dot

                                anchors.right: parent.right
                                anchors.verticalCenter: parent.verticalCenter
                                anchors.rightMargin: Theme.spacing * 1.25
                                width: Theme.baseSize
                                height: width
                                radius: width / 2
                                visible: card.usable
                                color: card.usable ? card.look[2] : "transparent"
                            }
                        }
                    }
                }
            }

            Hint {
                visible: Theme.problem.length > 0
                text: qsTr("This theme cannot be used, so the dark theme is shown: %1").arg(Theme.problem)
                color: Theme.danger
            }

            Hint {
                visible: Theme.themesFolder.length > 0
                text: qsTr("Your own theme files and .colors schemes go in %1 and are read again as you save them.").arg(Theme.themesFolder)
            }

            Name {
                text: qsTr("Accent colour")
            }

            Flow {
                Layout.fillWidth: true
                spacing: Theme.spacing

                PageButton {
                    text: qsTr("The theme's")
                    primary: Theme.accentSource === "theme"
                    onClicked: Theme.chooseAccent("theme", "")
                }

                PageButton {
                    text: qsTr("Custom")
                    primary: Theme.accentSource === "custom"
                    onClicked: Theme.chooseAccent("custom", Theme.customAccent)
                }

                PageButton {
                    visible: Theme.kdeAccent.length > 0
                    text: qsTr("KDE Plasma's")
                    primary: Theme.accentSource === "kde"
                    onClicked: Theme.chooseAccent("kde", "")
                }

                PageButton {
                    visible: Theme.portalAccent.length > 0
                    text: qsTr("The desktop's")
                    primary: Theme.accentSource === "portal"
                    onClicked: Theme.chooseAccent("portal", "")
                }
            }

            // The accents the theme suggests, and one of the user's own.
            Flow {
                Layout.fillWidth: true
                spacing: Theme.spacing

                Repeater {
                    model: Theme.accentColors

                    AbstractButton {
                        id: swatch

                        required property int index
                        required property string modelData

                        readonly property bool chosen: Theme.accentSource === "custom" && Theme.customAccent === swatch.modelData

                        width: Theme.baseSize * 2.2
                        height: width
                        text: Theme.accentNames[swatch.index] ?? ""
                        Accessible.role: Accessible.RadioButton
                        Accessible.checked: swatch.chosen
                        ToolTip.visible: swatch.hovered
                        ToolTip.delay: 600
                        ToolTip.text: swatch.text
                        onClicked: Theme.chooseAccent("custom", swatch.modelData)
                        Keys.onReturnPressed: swatch.click()
                        Keys.onEnterPressed: swatch.click()

                        contentItem: Item {}

                        background: Rectangle {
                            radius: width / 2
                            color: swatch.modelData
                            border.width: swatch.chosen ? 3 : 0
                            border.color: Theme.text

                            // As on a theme's card.
                            Rectangle {
                                anchors.fill: parent
                                anchors.margins: -3
                                visible: swatch.visualFocus
                                radius: width / 2
                                color: "transparent"
                                border.width: 2
                                border.color: Theme.text
                            }
                        }
                    }
                }

                TextField {
                    id: hex

                    // Set when what was typed is not a colour.
                    property bool refused: false

                    visible: Theme.accentSource === "custom"
                    implicitWidth: Theme.baseSize * 8
                    implicitHeight: Theme.baseSize * 2.2
                    leftPadding: Theme.spacing * 1.5
                    rightPadding: Theme.spacing * 1.5
                    color: Theme.text
                    selectionColor: Theme.accent
                    selectedTextColor: Theme.accentText
                    placeholderText: qsTr("#rrggbb")
                    placeholderTextColor: Theme.textMuted
                    maximumLength: 7
                    Accessible.name: qsTr("Custom accent colour")
                    onEditingFinished: hex.refused = !Theme.chooseAccent("custom", hex.text)
                    onTextEdited: hex.refused = false

                    // Follow the setting, which the edit above changes by
                    // way of the core.
                    Binding {
                        hex.text: Theme.customAccent
                        when: !hex.activeFocus
                    }

                    background: Rectangle {
                        radius: Theme.radius
                        color: Theme.surface
                        border.width: hex.activeFocus ? 2 : 1
                        border.color: hex.refused ? Theme.danger : hex.activeFocus ? Theme.accent : Theme.border
                    }
                }
            }

            Name {
                text: qsTr("Text size")
            }

            Flow {
                Layout.fillWidth: true
                spacing: Theme.spacing

                Repeater {
                    model: [
                        {
                            "name": "small",
                            "text": qsTr("Small")
                        },
                        {
                            "name": "medium",
                            "text": qsTr("Medium")
                        },
                        {
                            "name": "large",
                            "text": qsTr("Large")
                        }
                    ]

                    PageButton {
                        required property var modelData

                        text: modelData.text
                        primary: Theme.fontSize === modelData.name
                        onClicked: Theme.chooseFontSize(modelData.name)
                    }
                }
            }

            Name {
                text: qsTr("Floating lyrics")
            }

            Hint {
                text: qsTr("While lyrics are on, the line being sung floats over the foot of the page you are on, and shows in the mini player. All of them are on the Lyrics page, in the sidebar.")
            }

            Flow {
                Layout.fillWidth: true
                spacing: Theme.spacing

                Repeater {
                    model: [
                        {
                            "name": "line",
                            "text": qsTr("One line")
                        },
                        {
                            "name": "scroll",
                            "text": qsTr("Scrolling")
                        },
                        {
                            "name": "off",
                            "text": qsTr("Off")
                        }
                    ]

                    PageButton {
                        required property var modelData

                        text: modelData.text
                        primary: Theme.floatingLyrics === modelData.name
                        onClicked: Theme.chooseFloatingLyrics(modelData.name)
                    }
                }
            }

            Heading {
                text: qsTr("Window")
            }

            ThemedSwitch {
                id: closeToTray

                Layout.fillWidth: true
                leftPadding: 0
                text: qsTr("Keep playing in the tray when the window is closed")
                onToggled: Preferences.chooseCloseToTray(checked)

                Binding {
                    closeToTray.checked: Preferences.closeToTray
                }
            }

            ThemedSwitch {
                id: startMinimized

                Layout.fillWidth: true
                leftPadding: 0
                text: qsTr("Start hidden in the tray")
                onToggled: Preferences.chooseStartMinimized(checked)

                Binding {
                    startMinimized.checked: Preferences.startMinimized
                }
            }

            Hint {
                visible: !App.trayPresent
                text: qsTr("This desktop is showing no tray at the moment, so the window always opens and closing it quits.")
            }

            ThemedSwitch {
                id: softwareRendering

                Layout.fillWidth: true
                leftPadding: 0
                text: qsTr("Draw the window without the graphics card")
                onToggled: Preferences.chooseSoftwareRendering(checked)

                Binding {
                    softwareRendering.checked: Preferences.softwareRendering
                }
            }

            Hint {
                // What this run draws with, which is what was chosen
                // when it started.
                readonly property bool now: GraphicsInfo.api === GraphicsInfo.Software

                text: Preferences.softwareRendering === now ? qsTr("The processor then draws the window. azmusic takes a good deal less memory that way, and the processor has more to do while a list scrolls or lyrics move.") : qsTr("This takes effect the next time azmusic starts.")
            }

            ThemedSwitch {
                id: launchAtLogin

                Layout.fillWidth: true
                leftPadding: 0
                text: qsTr("Launch at login")
                onToggled: Preferences.chooseLaunchAtLogin(checked)

                // The setting goes back by itself when the desktop's
                // autostart entry could not be written or removed.
                Binding {
                    launchAtLogin.checked: Preferences.launchAtLogin
                }
            }

            Hint {
                visible: Preferences.loginNeedsHelper
                text: qsTr("If azmusic does not start when you log in: this desktop may not start applications by itself, and then needs a helper that runs autostart entries, such as uwsm or dex.")
            }

            Heading {
                text: qsTr("Playback")
            }

            ThemedSwitch {
                id: autoplay

                Layout.fillWidth: true
                leftPadding: 0
                text: qsTr("Carry on with similar music when the queue ends")
                onToggled: Preferences.chooseAutoplay(checked)

                Binding {
                    autoplay.checked: Preferences.autoplay
                }
            }

            ThemedSwitch {
                id: signedInStreams

                Layout.fillWidth: true
                leftPadding: 0
                text: qsTr("Fetch audio with my sign-in")
                onToggled: Preferences.chooseSignedInStreams(checked)

                Binding {
                    signedInStreams.checked: Preferences.signedInStreams
                }
            }

            Hint {
                text: Account.state === "in" ? qsTr("Gives your YouTube Music cookies to yt-dlp for each song. Needed for what only Premium members may hear, and when YouTube asks for proof that you are not a bot.") : qsTr("Gives your YouTube Music cookies to yt-dlp for each song, once you are signed in. Needed for what only Premium members may hear, and when YouTube asks for proof that you are not a bot.")
            }

            Name {
                text: qsTr("Audio quality")
            }

            // One of three, like the text size. Each is a wish the
            // service follows as far as it will, which the hint says.
            Flow {
                Layout.fillWidth: true
                spacing: Theme.spacing

                Repeater {
                    model: [
                        {
                            "name": "low",
                            "text": qsTr("Low (about 50 kbit/s)")
                        },
                        {
                            "name": "normal",
                            "text": qsTr("Normal (about 130 kbit/s)")
                        },
                        {
                            "name": "high",
                            "text": qsTr("High (up to 256 kbit/s)")
                        }
                    ]

                    PageButton {
                        id: quality

                        required property var modelData

                        text: quality.modelData.text
                        primary: Preferences.audioQuality === quality.modelData.name
                        Accessible.role: Accessible.RadioButton
                        Accessible.name: qsTr("Audio quality: %1").arg(quality.text)
                        Accessible.checked: quality.primary
                        onClicked: Preferences.chooseAudioQuality(quality.modelData.name)
                    }
                }
            }

            Hint {
                text: qsTr("These are wishes: %1 decides what a song and a listener are given, and a song with no stream of the size asked for plays at the nearest there is. High is better than Normal only with a paid membership and \"Fetch audio with my sign-in\" switched on; everyone else is given nothing above Normal. A change holds from the next song that is loaded, and the one playing carries on as it is.").arg(Offline.available && Sources.current === Offline.sourceId ? qsTr("the source a song comes from") : Account.service)
            }

            ThemedSwitch {
                id: reportPlays

                Layout.fillWidth: true
                leftPadding: 0
                text: qsTr("Add what I play to my history")
                onToggled: Preferences.chooseReportPlays(checked)

                Binding {
                    reportPlays.checked: Preferences.reportPlays
                }
            }

            Hint {
                // Said of whichever source a song comes from: the core
                // tells only a source that takes this and is signed in
                // to, or that has no sign-in at all.
                text: qsTr("Tells the source a song comes from about each song as it starts playing here, while you are signed in there, as its own player does: the song shows in your history and counts towards what is suggested to you. A source nobody signs in to, as a directory of radio stations is, is told that a station was started, which is how it knows what is popular. Switched off, no source is told what you play.")
            }

            // Songs saved to play offline. Not there at all in an
            // azmusic that has nowhere to keep them.
            Heading {
                visible: Offline.available
                text: qsTr("Offline")
            }

            Hint {
                visible: Offline.available
                text: qsTr("A song saved to play offline is fetched once and plays from its file from then on, with no network. Save a song, an album or a playlist from its menu or its page. Offline playlists are kept on this computer only and can mix songs from every source.")
            }

            Name {
                visible: Offline.available
                text: qsTr("Quality of saved songs")
            }

            Flow {
                Layout.fillWidth: true
                visible: Offline.available
                spacing: Theme.spacing

                Repeater {
                    model: [
                        {
                            "name": "low",
                            "text": qsTr("Low")
                        },
                        {
                            "name": "normal",
                            "text": qsTr("Normal")
                        },
                        {
                            "name": "high",
                            "text": qsTr("High")
                        }
                    ]

                    PageButton {
                        id: savedQuality

                        required property var modelData

                        text: savedQuality.modelData.text
                        primary: Offline.quality === savedQuality.modelData.name
                        Accessible.role: Accessible.RadioButton
                        Accessible.name: qsTr("Quality of saved songs: %1").arg(savedQuality.text)
                        Accessible.checked: savedQuality.primary
                        onClicked: Offline.chooseQuality(savedQuality.modelData.name)
                    }
                }
            }

            Hint {
                visible: Offline.available
                text: qsTr("A wish, as the audio quality above is: the source a song comes from saves the nearest it lets you have. A change holds from the next song that is saved; what is saved stays as it is.")
            }

            Name {
                visible: Offline.available
                text: qsTr("Saved on this computer")
            }

            Hint {
                visible: Offline.available
                color: Theme.text
                text: Offline.songs === 0 ? qsTr("No songs yet.") : Offline.songs === 1 ? qsTr("1 song, %1.").arg(Offline.size) : qsTr("%L1 songs, %2.").arg(Offline.songs).arg(Offline.size)
            }

            Hint {
                visible: Offline.available && Offline.folder.length > 0
                text: qsTr("Kept in %1").arg(Offline.folder)
            }

            // Showing the song on Discord. The switches go to the core by
            // way of `Preferences`, and the last line is how the part of
            // azmusic that talks to Discord says it stands.
            Heading {
                text: qsTr("Discord")
            }

            Hint {
                visible: Preferences.discordState === "unavailable"
                text: Preferences.discordNote.length > 0 ? Preferences.discordNote : qsTr("This azmusic cannot show what plays on Discord.")
            }

            ThemedSwitch {
                id: discordEnabled

                Layout.fillWidth: true
                leftPadding: 0
                visible: Preferences.discordState !== "unavailable"
                text: qsTr("Show what I am listening to on my Discord profile")
                onToggled: Preferences.chooseDiscordEnabled(checked)

                Binding {
                    discordEnabled.checked: Preferences.discordEnabled
                }
            }

            ThemedSwitch {
                id: discordLink

                Layout.fillWidth: true
                leftPadding: 0
                visible: Preferences.discordState !== "unavailable"
                enabled: Preferences.discordEnabled
                text: qsTr("Add a link to the song")
                onToggled: Preferences.chooseDiscordLink(checked)

                Binding {
                    discordLink.checked: Preferences.discordLink
                }
            }

            ThemedSwitch {
                id: discordHidden

                Layout.fillWidth: true
                leftPadding: 0
                visible: Preferences.discordState !== "unavailable"
                enabled: Preferences.discordEnabled
                text: qsTr("Hide what I am listening to for now")
                onToggled: Preferences.chooseDiscordHidden(checked)

                Binding {
                    discordHidden.checked: Preferences.discordHidden
                }
            }

            Hint {
                visible: Preferences.discordState !== "unavailable"
                color: Preferences.discordState === "failed" ? Theme.danger : Theme.text
                text: {
                    switch (Preferences.discordState) {
                    case "waiting":
                        return Preferences.discordHidden ? qsTr("Hidden: nothing is shown on Discord.") : qsTr("Discord is told once something plays.");
                    case "searching":
                        return qsTr("Looking for a running Discord…");
                    case "connected":
                        return Preferences.discordHidden ? qsTr("Connected to Discord, and showing nothing while hidden.") : qsTr("Connected to Discord.");
                    case "failed":
                        return Preferences.discordNote;
                    default:
                        return qsTr("Nothing is shown on Discord.");
                    }
                }
            }

            Hint {
                visible: Preferences.discordState !== "unavailable"
                text: qsTr("What is shown is the song: its title, artists, album and cover, and how far through it is. Nothing of your account is. It works with Discord's own app, Vesktop and arRPC.")
            }

            Heading {
                text: qsTr("Plugins")
            }

            Hint {
                text: page.plugins.length > 0 ? qsTr("A plugin runs shut in: it cannot read your files, and can do only what is listed under it. Switching one on agrees to that list.") : qsTr("No plugins are installed. A plugin is a folder placed in %1.").arg(App.pluginsFolder)
            }

            Repeater {
                model: page.plugins

                ColumnLayout {
                    id: plugin

                    required property var modelData
                    required property int index

                    // The plugins that ship with azmusic are listed
                    // first; each of the two groups gets its name over
                    // its first plugin.
                    readonly property bool shipped: plugin.modelData.firstParty === true
                    readonly property bool startsGroup: {
                        const before = plugin.index > 0 ? page.plugins[plugin.index - 1] : undefined;
                        return before === undefined || (before.firstParty === true) !== plugin.shipped;
                    }

                    Layout.fillWidth: true
                    Layout.topMargin: Theme.spacing
                    spacing: Theme.spacing / 2

                    Name {
                        visible: plugin.startsGroup
                        text: plugin.shipped ? qsTr("Comes with azmusic") : qsTr("Installed by you")
                    }

                    Hint {
                        visible: plugin.startsGroup && plugin.shipped
                        text: qsTr("These are already installed. Each stays off until you switch it on.")
                    }

                    ThemedSwitch {
                        id: pluginSwitch

                        Layout.fillWidth: true
                        leftPadding: 0
                        text: qsTr("%1 %2").arg(plugin.modelData.name).arg(plugin.modelData.version)
                        Accessible.description: plugin.modelData.description
                        onToggled: Plugins.setEnabled(plugin.modelData.id, checked)
                        // The list is built afresh when a plugin is
                        // switched: the new switch takes the keyboard its
                        // forerunner had. The keyboard going to another
                        // control is what ends that, not its being lost.
                        // Only the keyboard Tab gave: after a click the
                        // new switch must not come back with a ring, or
                        // Space would flip it instead of pausing.
                        function noteKeyboard() {
                            const now = pluginSwitch.Window.activeFocusItem;
                            if (pluginSwitch.visualFocus)
                                page.pluginKeyboard = plugin.modelData.id;
                            else if (now && now.parent && page.pluginKeyboard === plugin.modelData.id)
                                page.pluginKeyboard = "";
                        }

                        onActiveFocusChanged: pluginSwitch.noteKeyboard()
                        onVisualFocusChanged: pluginSwitch.noteKeyboard()
                        Component.onCompleted: {
                            if (page.pluginKeyboard === plugin.modelData.id)
                                pluginSwitch.forceActiveFocus(Qt.TabFocusReason);
                        }

                        Binding {
                            pluginSwitch.checked: plugin.modelData.enabled === true && plugin.modelData.needsApproval !== true
                        }
                    }

                    Hint {
                        visible: text.length > 0
                        text: plugin.modelData.description
                    }

                    // The same sentence an offer to switch a plugin on
                    // shows over its button.
                    PluginAsks {
                        Layout.fillWidth: true
                        asks: plugin.modelData.asks
                        agreed: plugin.modelData.enabled === true && plugin.modelData.needsApproval !== true
                    }

                    Hint {
                        visible: plugin.modelData.needsApproval === true
                        text: qsTr("You have not agreed to everything this plugin asks, so it is not running. Switch it on to agree to the list above.")
                        color: Theme.text
                    }

                    Hint {
                        visible: plugin.modelData.error.length > 0
                        text: plugin.modelData.error
                        color: Theme.danger
                    }
                }
            }

            // What plugins show in the settings, each under its name.
            PluginWidgets {
                Layout.fillWidth: true
                Layout.topMargin: Theme.spacing
                json: Plugins.settings
                named: true
            }

            Hint {
                visible: page.plugins.length > 0 && App.pluginsFolder.length > 0
                text: qsTr("More plugins go in %1").arg(App.pluginsFolder)
            }

            Heading {
                visible: Preferences.oldSettingsFound
                text: qsTr("Coming from the Electron app")
            }

            Hint {
                visible: Preferences.oldSettingsFound
                text: qsTr("The settings of YouTube Music Desktop Client are on this computer. Importing them replaces the settings above, apart from the volume, speed and autoplay.")
            }

            PageButton {
                visible: Preferences.oldSettingsFound
                text: Preferences.imported ? qsTr("Import again") : qsTr("Import its settings")
                onClicked: Preferences.importOldSettings()
            }

            Hint {
                visible: Preferences.imported
                text: Preferences.importNotes.length > 0 ? qsTr("Imported. What did not carry over:") : qsTr("Imported. Everything carried over.")
                color: Theme.text
            }

            Repeater {
                model: Preferences.imported ? Preferences.importNotes : []

                Hint {
                    required property string modelData

                    text: modelData
                }
            }

            Hint {
                visible: Preferences.importError.length > 0
                text: Preferences.importError
                color: Theme.danger
            }

            Heading {
                text: qsTr("About")
            }

            Hint {
                text: qsTr("%1 %2").arg(App.name).arg(App.version)
                color: Theme.text
            }

            // The licence is stated where the version is: the GPL for
            // azmusic, and the permission that lets a plugin carry any
            // licence (LICENSE-PLUGINS.md). Not affiliated with the
            // service it plays from.
            Hint {
                text: qsTr("Free software under the GNU General Public License, version 3 or later, with no warranty. Plugins that use only the plugin API may be under any licence. azmusic is not affiliated with YouTube or Google.")
            }

            Hint {
                visible: Preferences.settingsFile.length > 0
                text: qsTr("Settings are kept in %1").arg(Preferences.settingsFile)
            }

            PageButton {
                text: qsTr("Log and diagnostics")
                Accessible.description: qsTr("How azmusic is running and its recent log, to read or to paste into a bug report. Ctrl+Shift+D opens it from anywhere.")
                onClicked: page.diagnosticsRequested()
            }

            Heading {
                text: qsTr("Updates")
            }

            Hint {
                visible: Updates.state === "unsupported"
                text: qsTr("This azmusic was installed as a package, or built from source, and is updated the same way. Only the AppImage updates itself.")
            }

            ThemedSwitch {
                id: automaticUpdates

                Layout.fillWidth: true
                leftPadding: 0
                visible: Updates.state !== "unsupported"
                text: qsTr("Look for a newer version when azmusic starts")
                onToggled: Updates.chooseAutomatic(checked)

                Binding {
                    automaticUpdates.checked: Updates.automatic
                }
            }

            Hint {
                visible: Updates.state !== "unsupported"
                color: Updates.state === "failed" ? Theme.danger : Theme.text
                text: {
                    switch (Updates.state) {
                    case "checking":
                        return qsTr("Looking for a newer version…");
                    case "available":
                        return qsTr("azmusic %1 is out.").arg(Updates.version);
                    case "downloading":
                        return qsTr("Fetching azmusic %1: %2%").arg(Updates.version).arg(Math.round(Updates.progress * 100));
                    case "ready":
                        return qsTr("azmusic %1 is in place and runs from the next start.").arg(Updates.version);
                    case "failed":
                        return Updates.problem;
                    default:
                        return Updates.checked ? qsTr("This is the newest version.") : qsTr("Nothing has looked for a newer version since azmusic started.");
                    }
                }
            }

            Hint {
                visible: Updates.state === "available" && Updates.notes.length > 0
                text: qsTr("What changed: %1").arg(Updates.notes)
            }

            RowLayout {
                Layout.fillWidth: true
                visible: Updates.state !== "unsupported"
                spacing: Theme.spacing

                PageButton {
                    visible: Updates.state === "available"
                    primary: true
                    text: qsTr("Update")
                    onClicked: Updates.install()
                }

                PageButton {
                    visible: Updates.state === "ready"
                    primary: true
                    text: qsTr("Restart now")
                    onClicked: Updates.restart()
                }

                PageButton {
                    visible: Updates.state === "idle" || Updates.state === "failed" || Updates.state === "available"
                    text: qsTr("Check now")
                    onClicked: Updates.check()
                }

                Item {
                    Layout.fillWidth: true
                }
            }

            Heading {
                text: qsTr("Keyboard")
            }

            Hint {
                text: qsTr("These work while the window has the keyboard, and are left alone while you type in a field. Space presses a button you went to with Tab.")
            }

            ShortcutList {
                Layout.fillWidth: true
            }
        }
    }
}
