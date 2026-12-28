// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// One music source in the settings: a line with its picture, its name, how
// it stands and its switch. Where there is more to set up, a press on the
// line shows it, under the line.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import io.github.azalea224.azmusic

ColumnLayout {
    id: source

    property string sourceId: ""
    // How it stands now: its row of `Sources.rows`.
    property var row: ({})

    signal signInRequested
    // Sent with the words to agree to before it is switched on.
    signal noticeRequested(string words)

    readonly property string name: source.row.name ?? ""
    readonly property bool switchedOn: source.row.on === true
    readonly property bool hasAccount: (source.row.signIn ?? []).length > 0
    readonly property string account: source.row.state ?? "out"
    // The folders it plays from, for one that plays from folders.
    readonly property bool playsFolders: Array.isArray(source.row.folders)
    readonly property var folders: source.playsFolders ? source.row.folders : []
    // The application it is asked in the name of, for one whose service
    // wants an application registered.
    readonly property var application: source.row.application ?? null
    readonly property bool needsApplication: source.application !== null && source.application.builtIn !== true && (source.application.id ?? "").length === 0
    // What asking for audio as the user's account means, for one that can.
    readonly property string accountStreams: source.row.accountStreams ?? ""
    // Whether it takes a list of the shows another podcast program follows.
    readonly property bool imports: Sources.importers.indexOf(source.sourceId) >= 0
    // What there is to agree to before it is switched on.
    readonly property var notice: source.row.notice ?? null
    readonly property bool needsAgreeing: source.notice !== null && !source.notice.agreed
    // The one source that is on cannot be switched off.
    readonly property bool onlyOne: source.switchedOn && Sources.count <= 1

    // Whether there is anything to show under the line, and whether it is
    // shown. A source that is off still plays what is queued of it, so
    // whether that is asked for with the sign-in can be changed then too.
    readonly property bool hasMore: source.accountStreams.length > 0 && !source.needsAgreeing || source.switchedOn && (source.hasAccount && source.account !== "out" || source.folders.length > 0 || source.application !== null || source.imports)
    property bool open: false

    // How it stands, in a few words.
    readonly property string standing: {
        if (source.needsAgreeing)
            return qsTr("Asks for your agreement first");
        if (!source.switchedOn)
            return "";
        if (source.needsApplication)
            return qsTr("Needs a client ID of your own");
        if (source.playsFolders && source.folders.length === 0)
            return qsTr("No folder added yet");
        if (!source.hasAccount)
            return "";
        return source.account === "in" ? qsTr("Signed in as %1").arg(source.row.account ?? "") : source.account === "expired" ? qsTr("Your sign-in is no longer accepted") : qsTr("Not signed in");
    }

    function chooseFolder() {
        source.open = true;
        Sources.chooseFolder(source.sourceId, qsTr("Choose a folder of music"));
    }

    Layout.fillWidth: true
    spacing: 0

    RowLayout {
        Layout.fillWidth: true
        spacing: Theme.spacing

        AbstractButton {
            id: line

            Layout.fillWidth: true
            // So that its picture and its words stand where those of the
            // rows beside it do, with room for the ring around them.
            Layout.leftMargin: -Theme.spacing
            padding: Theme.spacing
            enabled: source.hasMore
            focusPolicy: source.hasMore ? Qt.StrongFocus : Qt.NoFocus
            text: source.name
            Accessible.name: !source.hasMore ? source.name : source.open ? qsTr("Hide the settings of %1").arg(source.name) : qsTr("Show the settings of %1").arg(source.name)
            Accessible.description: source.standing
            onClicked: source.open = !source.open
            Keys.onReturnPressed: line.click()
            Keys.onEnterPressed: line.click()

            background: Rectangle {
                radius: Theme.radius
                color: line.enabled && (line.down || line.hovered) ? Theme.surfaceRaised : "transparent"
                border.width: line.visualFocus ? 2 : 0
                border.color: Theme.text
            }

            contentItem: RowLayout {
                spacing: Theme.spacing * 1.5

                Icon {
                    id: picture

                    glyph: Icons.ofSource(source.row.kind ?? "")
                    ink: source.switchedOn ? Theme.text : Theme.textMuted
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: Theme.spacing / 4

                    Label {
                        textFormat: Text.PlainText
                        Layout.fillWidth: true
                        text: source.name
                        color: Theme.text
                        wrapMode: Text.WordWrap
                    }

                    SettingHint {
                        visible: text.length > 0
                        text: source.standing
                        trouble: source.switchedOn && (source.needsApplication || source.hasAccount && source.account === "expired")
                    }

                    // What whoever looks after the source says about it:
                    // how a look through folders stands, for one.
                    SettingHint {
                        visible: source.switchedOn && text.length > 0
                        text: source.row.note ?? ""
                    }
                }

                Icon {
                    visible: source.hasMore
                    glyph: "chevron-down"
                    small: true
                    ink: Theme.textMuted
                    rotation: source.open ? 180 : 0
                }
            }
        }

        // The one thing it is waiting for, if it waits for something.
        PageButton {
            implicitHeight: Sizes.compact
            visible: source.switchedOn && source.hasAccount && source.account !== "in"
            text: source.account === "expired" ? qsTr("Sign in again") : qsTr("Sign in")
            Accessible.name: qsTr("Sign in to %1").arg(source.name)
            onClicked: source.signInRequested()
        }

        PageButton {
            implicitHeight: Sizes.compact
            visible: source.switchedOn && source.playsFolders && source.folders.length === 0
            enabled: !Sources.choosing
            text: qsTr("Add a folder...")
            onClicked: source.chooseFolder()
        }

        ThemedSwitch {
            id: power

            atEnd: true
            leftPadding: 0
            rightPadding: 0
            enabled: !source.onlyOne
            Accessible.name: source.name
            Accessible.description: source.onlyOne ? qsTr("The only source that is on, so it stays on") : ""
            onToggled: {
                if (!checked || !source.needsAgreeing) {
                    // What it needs first of all is under its line.
                    if (checked && source.needsApplication)
                        source.open = true;
                    Sources.setEnabled(source.sourceId, checked);
                    return;
                }
                // It comes on once the user has agreed, and until then
                // does not look as if it were. Not by setting `checked`,
                // which would end the binding below.
                power.toggle();
                source.noticeRequested(source.notice.words);
            }

            Binding {
                power.checked: source.switchedOn
            }
        }
    }

    ColumnLayout {
        Layout.fillWidth: true
        Layout.leftMargin: picture.width + Theme.spacing * 1.5
        Layout.topMargin: Theme.spacing / 2
        Layout.bottomMargin: Theme.spacing * 1.5
        visible: source.open && source.hasMore
        spacing: Theme.spacing

        SettingSwitch {
            visible: source.accountStreams.length > 0
            text: qsTr("Fetch audio with my sign-in")
            hint: source.accountStreams
            on: Preferences.signedInStreams
            onToggled: Preferences.chooseSignedInStreams(checked)
        }

        // The application registered at the service, for a source that
        // needs one: how to come by one, and the id of the user's own.
        SettingHint {
            visible: source.switchedOn && source.application !== null
            text: source.application?.advice ?? ""
        }

        RowLayout {
            Layout.fillWidth: true
            visible: source.switchedOn && source.application !== null
            spacing: Theme.spacing

            TextField {
                id: applicationId

                readonly property string named: source.application?.id ?? ""

                Layout.fillWidth: true
                Layout.maximumWidth: Theme.baseSize * 28
                implicitHeight: Sizes.control
                leftPadding: Theme.spacing * 1.5
                rightPadding: Theme.spacing * 1.5
                color: Theme.text
                selectionColor: Theme.accent
                selectedTextColor: Theme.accentText
                placeholderText: source.application?.builtIn === true ? qsTr("azmusic's own is used") : qsTr("Client ID")
                placeholderTextColor: Theme.textMuted
                maximumLength: 128
                inputMethodHints: Qt.ImhNoPredictiveText | Qt.ImhNoAutoUppercase
                Accessible.name: qsTr("The client ID of your %1 application").arg(source.name)
                onAccepted: Sources.setApplication(source.sourceId, applicationId.text)

                // Follows the setting, which the button changes by way of
                // the core.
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
                // Not by way of `named`: asked for the first time from
                // here, it would change the text while this is worked out.
                enabled: applicationId.text.trim() !== (source.application?.id ?? "")
                Accessible.name: qsTr("Save the client ID")
                onClicked: Sources.setApplication(source.sourceId, applicationId.text)
            }

            PageButton {
                text: qsTr("Open the page")
                Accessible.name: qsTr("Open the page where a %1 application is registered").arg(source.name)
                onClicked: Qt.openUrlExternally(source.application.page)
            }
        }

        // The folders the music is played from, with the ones inside them.
        Repeater {
            model: source.switchedOn ? source.folders : []

            RowLayout {
                id: folder

                required property string modelData

                Layout.fillWidth: true
                spacing: Theme.spacing

                Icon {
                    glyph: "folder"
                    small: true
                    ink: Theme.textMuted
                }

                Label {
                    textFormat: Text.PlainText
                    Layout.fillWidth: true
                    text: folder.modelData
                    color: Theme.text
                    elide: Text.ElideMiddle
                }

                IconButton {
                    small: true
                    subtle: true
                    glyph: "remove"
                    says: qsTr("Remove the folder %1").arg(folder.modelData)
                    tip: qsTr("Remove. Nothing on disk is deleted")
                    onClicked: Sources.removeFolder(source.sourceId, folder.modelData)
                }
            }
        }

        PageButton {
            visible: source.switchedOn && source.folders.length > 0
            text: qsTr("Add a folder...")
            enabled: !Sources.choosing
            onClicked: source.chooseFolder()
        }

        // The shows another podcast program follows.
        SettingRow {
            visible: source.switchedOn && source.imports
            text: qsTr("Podcasts from another program")
            hint: qsTr("Have it export them as an OPML file, and pick that file.")

            PageButton {
                text: qsTr("Import...")
                enabled: !Sources.choosing
                Accessible.name: qsTr("Import podcasts into %1 from an OPML file").arg(source.name)
                onClicked: Sources.chooseList(source.sourceId, qsTr("Choose a list of podcasts"), qsTr("Podcast lists"), qsTr("All files"))
            }
        }

        PageButton {
            visible: source.switchedOn && source.hasAccount && source.account !== "out"
            text: qsTr("Sign out")
            Accessible.name: qsTr("Sign out of %1").arg(source.name)
            onClicked: Sources.signOut(source.sourceId)
        }
    }
}
