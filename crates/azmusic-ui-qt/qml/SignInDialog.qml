// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The window for signing in to a music source, in the ways that source
// says it takes (`Account.signInMethods`):
//
// - `browser`: the cookies are read out of a browser on this computer;
// - `cookies`: they are given as a file or pasted;
// - `server`: the user names a server and gives a user name and a
//   password there, where the source says its servers take them
//   (`Account.serverUser`, `Account.serverPassword`);
// - `pick`: the source looks for what there is to sign in to, and the
//   user picks from what it found (`Account.choiceIds`);
// - `link`: the user finishes on a page of the source's, in their own
//   web browser;
// - `pasted-link`: they sign in on such a page and copy back the address
//   it ends at.
//
// Nothing here keeps what is typed. Cookies go to `Account.signIn`, a
// password to `Account.signInToServer` and an address copied back, which
// is as secret, to `Account.signInWithAddress`: they hand them to the
// core. A browser is only named (`Account.signInFromBrowser`): the
// source's provider reads it. So is what was picked
// (`Account.signInWithChoice`).
//
// A look for what to pick from may search the user's network, so it is
// asked for as the window opens for a source that takes `pick` and when
// the user asks to look again, and at no other time.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Dialogs
import QtQuick.Layouts
import io.github.azalea224.azmusic

Popup {
    id: dialog

    anchors.centerIn: Overlay.overlay
    width: Math.min(Theme.baseSize * 36, (Overlay.overlay ? Overlay.overlay.width : 640) - Theme.spacing * 6)
    modal: true
    focus: true
    padding: Theme.spacing * 3
    closePolicy: Account.busy ? Popup.NoAutoClose : Popup.CloseOnEscape | Popup.CloseOnPressOutside

    // The name of the browser a sign-in is being read out of, for the
    // line that says what is going on. Empty for the other ways.
    property string readingFrom: ""

    // Whether the sign-in under way is one finished on a web page: that
    // one waits for the user, and can be given up.
    property bool byLink: false

    // Whether the page to sign in on is being asked for, which can be
    // given up too.
    property bool askingForPage: false

    // The ways this source is signed in to.
    readonly property bool takesBrowser: Account.signInMethods.indexOf("browser") >= 0
    readonly property bool takesCookies: Account.signInMethods.indexOf("cookies") >= 0
    readonly property bool takesServer: Account.signInMethods.indexOf("server") >= 0
    readonly property bool takesLink: Account.signInMethods.indexOf("link") >= 0
    readonly property bool takesPastedLink: Account.signInMethods.indexOf("pasted-link") >= 0
    readonly property bool takesPick: Account.signInMethods.indexOf("pick") >= 0

    // What a server of this source takes beside its address.
    readonly property bool wantsUser: Account.serverUser !== "unused"
    readonly property bool needsUser: Account.serverUser === "required"
    readonly property bool wantsPassword: Account.serverPassword !== "unused"
    readonly property bool needsPassword: Account.serverPassword === "required"

    // Whether what a server is signed in to with is all there.
    readonly property bool serverGiven: address.text.trim().length > 0 && (!dialog.needsUser || username.text.trim().length > 0) && (!dialog.needsPassword || password.text.length > 0)

    // What to give to sign in to a server, in a sentence.
    readonly property string serverAsks: {
        // Which kind of server is in the heading; a source's name may
        // end in the word itself. Beside a list to pick from, the
        // address is the other way in.
        const first = dialog.takesPick ? qsTr("A server that was not found can be given by its address.") : qsTr("Give the address of your server.");
        if (dialog.needsUser && dialog.wantsPassword && !dialog.takesPick)
            return qsTr("Give the address of your server, and your user name and password there.");
        if (dialog.needsUser && dialog.wantsPassword)
            return first + " " + qsTr("Give your user name and password there too.");
        if (dialog.needsUser)
            return first + " " + qsTr("Give your user name there too.");
        if (dialog.wantsUser && dialog.wantsPassword)
            return first + " " + qsTr("If it asks who you are, give your user name and password there too; if it does not, leave them empty.");
        if (dialog.wantsUser)
            return first + " " + qsTr("If it asks who you are, give your user name there too; if it does not, leave that empty.");
        if (dialog.needsPassword)
            return first + " " + qsTr("Give its password too.");
        if (dialog.wantsPassword)
            return first + " " + qsTr("If it has a password, give that too; if it has none, leave that empty.");
        return first + " " + qsTr("It asks for no user name and no password.");
    }

    // What is kept of a sign-in to a server, in a sentence that is true
    // of this source: one keeps a key in the password's place, another
    // has only the password to keep.
    readonly property string serverKeeps: {
        if (!dialog.wantsPassword)
            return qsTr("Which server it is is kept, in your desktop keyring or in a file only you can read where there is no keyring, until you sign out.");
        if (Account.passwordKept)
            return qsTr("A password the server asks for is not swapped for a key: it is kept as it is, in your desktop keyring or in a file only you can read where there is no keyring, until you sign out, and sent to that server with every request.");
        return qsTr("The password is used to sign in to that server and is not kept: what is kept, in your desktop keyring or in a file only you can read where there is no keyring, is a key for that server alone, until you sign out.");
    }

    // Opens the window for the source with this id, or for the one on
    // show when the id is empty.
    function openFor(sourceId) {
        Account.aim(sourceId);
        dialog.open();
    }

    function forget() {
        given.clear();
        password.clear();
        endedAt.clear();
    }

    // Opens the page to sign in on and copy an address back from: the
    // one there is, or a new one.
    function openPage() {
        if (Account.signInPage.length > 0) {
            Qt.openUrlExternally(Account.signInPage);
            return;
        }
        dialog.readingFrom = "";
        dialog.byLink = false;
        dialog.askingForPage = true;
        Account.askForSignInPage();
    }

    // Hands over the address copied back. It is good for one try, so it
    // does not stay in the field either way.
    function signInWithAddress() {
        if (Account.busy || endedAt.text.trim().length === 0)
            return;
        dialog.readingFrom = "";
        dialog.byLink = false;
        dialog.askingForPage = false;
        Account.signInWithAddress(endedAt.text);
        endedAt.clear();
    }

    function signInToServer() {
        if (Account.busy || !dialog.serverGiven)
            return;
        dialog.readingFrom = "";
        dialog.byLink = false;
        // What this source does not take is not handed over, whatever a
        // field held from before.
        Account.signInToServer(address.text, dialog.wantsUser ? username.text : "", dialog.wantsPassword ? password.text : "");
    }

    // Signs in to one of what the source found.
    function pick(choiceId) {
        if (Account.busy || choiceId.length === 0)
            return;
        dialog.readingFrom = "";
        dialog.byLink = false;
        dialog.askingForPage = false;
        Account.signInWithChoice(choiceId);
    }

    // Whether the keyboard is on something in this window that can be
    // seen. The list is hidden while it is empty, and is what Qt leaves
    // the keyboard with when the row that had it goes.
    function holdsKeyboard() {
        const has = lookAgain.Window.activeFocusItem;
        if (!has || !has.visible)
            return false;
        for (let item = has; item; item = item.parent) {
            if (item === dialog.contentItem)
                return true;
        }
        return false;
    }

    // A look that finds nothing takes the rows away, and the keyboard
    // with them if it was on one. Left at that, the main window would
    // give it to the page under this one.
    function keepKeyboard() {
        if (dialog.opened && !dialog.holdsKeyboard())
            lookAgain.forceActiveFocus(Qt.TabFocusReason);
    }

    // Closes the window, giving up a sign-in that waits for the user.
    function giveUp() {
        if (dialog.byLink || dialog.askingForPage)
            Account.cancelLink();
        dialog.byLink = false;
        dialog.askingForPage = false;
        dialog.close();
    }

    onAboutToShow: {
        dialog.readingFrom = "";
        dialog.byLink = false;
        dialog.askingForPage = false;
        // Which browsers there are can have changed since last time.
        if (dialog.takesBrowser)
            Account.lookForBrowsers();
        Account.dismissError();
        dialog.forget();
        // The one look that is not asked for by a press: the window was
        // opened to sign in to this source.
        if (dialog.takesPick)
            Account.lookForChoices();
        if (dialog.takesPick)
            lookAgain.forceActiveFocus();
        else if (dialog.takesServer)
            address.forceActiveFocus();
        else if (dialog.takesCookies)
            given.forceActiveFocus();
        else if (dialog.takesPastedLink)
            pageButton.forceActiveFocus();
        else
            linkButton.forceActiveFocus();
    }
    // What was typed or pasted is not kept once the window is gone, and
    // a look still under way is given up.
    onClosed: {
        dialog.forget();
        Account.forgetChoices();
    }

    Connections {
        target: Account

        function onSignedIn() {
            dialog.byLink = false;
            dialog.close();
        }

        // The page to sign in on. `Account` only passes on an ordinary
        // web page.
        function onLinkReady(url) {
            dialog.askingForPage = false;
            if (dialog.opened)
                Qt.openUrlExternally(url);
        }

        // The answer of the desktop's file chooser, which can come after
        // this window was closed.
        function onFileChosen(path) {
            if (dialog.opened)
                given.text = path;
        }

        // A desktop with no portal to ask: Qt's own chooser will do.
        function onChooserUnavailable() {
            if (dialog.opened)
                chooser.open();
        }
    }

    Overlay.modal: Rectangle {
        color: "#99000000"
    }

    background: Rectangle {
        radius: Theme.radius
        color: Theme.surface
        border.width: 1
        border.color: Theme.border
    }

    // Only used where the desktop has no file chooser of its own to ask:
    // see `Account.chooseFile`.
    FileDialog {
        id: chooser

        title: qsTr("Choose a cookies file")
        nameFilters: [qsTr("Cookies files (*.txt)"), qsTr("All files (*)")]
        // The file comes as an address, with spaces and the like escaped.
        onAccepted: given.text = decodeURIComponent(chooser.selectedFile.toString().replace(/^file:\/\//, ""))
    }

    // A one-line field in the theme's colours.
    component Field: TextField {
        id: field

        Layout.fillWidth: true
        implicitHeight: Theme.baseSize * 2.8
        leftPadding: Theme.spacing * 1.5
        rightPadding: Theme.spacing * 1.5
        enabled: !Account.busy
        color: Theme.text
        placeholderTextColor: Theme.textMuted
        selectionColor: Theme.accent
        selectedTextColor: Theme.accentText
        // Neither an address nor a name is prose.
        inputMethodHints: Qt.ImhNoPredictiveText | Qt.ImhNoAutoUppercase
        onAccepted: dialog.signInToServer()

        background: Rectangle {
            radius: Theme.radius
            color: Theme.background
            border.width: field.activeFocus ? 2 : 1
            border.color: field.activeFocus ? Theme.accent : Theme.border
        }
    }

    contentItem: ColumnLayout {
        spacing: Theme.spacing * 2

        Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            text: qsTr("Sign in to %1").arg(Account.signInService)
            color: Theme.text
            font.pixelSize: Theme.baseSize * 1.4
            font.weight: Font.DemiBold
            wrapMode: Text.WordWrap
            Accessible.role: Accessible.Heading
        }

        Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            visible: dialog.takesCookies
            text: qsTr("%1 takes no password. Sign in to the service in your web browser, export the cookies it holds for the service as a cookies.txt file, and choose that file here. The cookies of a request, pasted, work too.").arg(App.name)
            color: Theme.textMuted
            wrapMode: Text.WordWrap
        }

        Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            // The other ways say this themselves, with what it is that
            // is kept.
            visible: dialog.takesCookies || dialog.takesBrowser
            text: qsTr("The sign-in is kept in your desktop keyring, or in a file only you can read where there is no keyring, until you sign out.")
            color: Theme.textMuted
            wrapMode: Text.WordWrap
        }

        // The browsers the provider can read by itself. Where it found
        // none, or reads none, this part is not there.
        Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            Layout.topMargin: Theme.spacing
            visible: dialog.takesBrowser && browsers.count > 0
            text: qsTr("Read from a browser")
            color: Theme.text
            font.weight: Font.DemiBold
            Accessible.role: Accessible.Heading
        }

        Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            visible: dialog.takesBrowser && browsers.count > 0
            text: qsTr("Pick a browser on this computer that is signed in to %1, and export nothing. yt-dlp reads its cookies and only the ones for %1 are kept. Your desktop may ask for the keyring's password.").arg(Account.signInService)
            color: Theme.textMuted
            wrapMode: Text.WordWrap
        }

        Flow {
            Layout.fillWidth: true
            visible: dialog.takesBrowser && browsers.count > 0
            spacing: Theme.spacing

            Repeater {
                id: browsers

                model: Account.browserIds

                PageButton {
                    id: browser

                    required property int index
                    required property string modelData

                    readonly property string browserName: Account.browserNames[browser.index] ?? ""

                    text: browser.browserName
                    enabled: !Account.busy
                    Accessible.name: qsTr("Read the sign-in from %1").arg(browser.browserName)
                    onClicked: {
                        dialog.readingFrom = browser.browserName;
                        dialog.byLink = false;
                        Account.signInFromBrowser(browser.modelData);
                    }
                }
            }
        }

        Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            Layout.topMargin: Theme.spacing
            visible: dialog.takesCookies && dialog.takesBrowser && browsers.count > 0
            text: qsTr("A cookies file or pasted cookies")
            color: Theme.text
            font.weight: Font.DemiBold
            Accessible.role: Accessible.Heading
        }

        ScrollView {
            Layout.fillWidth: true
            Layout.preferredHeight: Theme.baseSize * 6
            visible: dialog.takesCookies

            TextArea {
                id: given

                enabled: !Account.busy
                color: Theme.text
                placeholderText: qsTr("The path of a cookies file, or the cookies themselves")
                placeholderTextColor: Theme.textMuted
                selectionColor: Theme.accent
                selectedTextColor: Theme.accentText
                wrapMode: TextEdit.WrapAnywhere
                // Cookies are not prose.
                inputMethodHints: Qt.ImhNoPredictiveText | Qt.ImhSensitiveData
                Accessible.name: qsTr("Cookies file or cookies")
                // Tab moves on, as in a one-line field.
                KeyNavigation.priority: KeyNavigation.BeforeItem
                KeyNavigation.tab: choose

                background: Rectangle {
                    radius: Theme.radius
                    color: Theme.background
                    border.width: given.activeFocus ? 2 : 1
                    border.color: given.activeFocus ? Theme.accent : Theme.border
                }
            }
        }

        // What the source found to sign in to, to pick from.
        ColumnLayout {
            Layout.fillWidth: true
            visible: dialog.takesPick
            spacing: Theme.spacing

            Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                text: qsTr("Pick what to sign in to from what %1 finds. It looks when this window opens and when you ask it to look again, and at no other time.").arg(Account.signInService)
                color: Theme.textMuted
                wrapMode: Text.WordWrap
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: Theme.spacing

                Label {
                    textFormat: Text.PlainText
                    Layout.fillWidth: true
                    text: {
                        if (Account.looking)
                            return qsTr("Looking...");
                        if (Account.lookError.length > 0)
                            return Account.lookError;
                        if (!Account.looked)
                            return "";
                        if (choices.count === 0)
                            return qsTr("Nothing was found.");
                        return choices.count === 1 ? qsTr("1 found") : qsTr("%L1 found").arg(choices.count);
                    }
                    color: !Account.looking && Account.lookError.length > 0 ? Theme.danger : Theme.textMuted
                    wrapMode: Text.WordWrap
                }

                // It stays enabled while a look is under way, so that it
                // keeps the keyboard: a second press then does nothing.
                PageButton {
                    id: lookAgain

                    text: qsTr("Look again")
                    enabled: !Account.busy
                    onClicked: Account.lookForChoices()
                }
            }

            ListView {
                id: choices

                Layout.fillWidth: true
                Layout.preferredHeight: Math.min(contentHeight, Theme.baseSize * 14)
                visible: choices.count > 0
                clip: true
                model: Account.choiceIds
                boundsBehavior: Flickable.StopAtBounds
                flickDeceleration: 3500
                highlightMoveDuration: 0
                Accessible.role: Accessible.List
                Accessible.name: qsTr("Found to sign in to")
                onCountChanged: {
                    if (choices.count === 0)
                        Qt.callLater(dialog.keepKeyboard);
                }

                delegate: ItemDelegate {
                    id: choice

                    required property int index
                    required property string modelData

                    readonly property string choiceName: Account.choiceNames[choice.index] ?? ""
                    readonly property string choiceDetail: Account.choiceDetails[choice.index] ?? ""

                    width: ListView.view.width
                    padding: Theme.spacing * 1.5
                    // The list is one Tab stop: the row the keyboard is
                    // on. A row is never disabled, since it may hold the
                    // keyboard; a press while a sign-in is under way
                    // does nothing.
                    focusPolicy: choice.ListView.isCurrentItem || choice.activeFocus ? Qt.TabFocus : Qt.NoFocus
                    onActiveFocusChanged: {
                        if (choice.activeFocus)
                            choice.ListView.view.currentIndex = choice.index;
                    }
                    onClicked: dialog.pick(choice.modelData)
                    Keys.onReturnPressed: dialog.pick(choice.modelData)
                    Keys.onEnterPressed: dialog.pick(choice.modelData)
                    Accessible.name: choice.choiceDetail.length > 0 ? qsTr("%1, %2").arg(choice.choiceName).arg(choice.choiceDetail) : choice.choiceName

                    contentItem: ColumnLayout {
                        spacing: Theme.spacing / 2

                        Label {
                            textFormat: Text.PlainText
                            Layout.fillWidth: true
                            text: choice.choiceName
                            color: Theme.text
                            font.weight: Font.DemiBold
                            elide: Text.ElideRight
                        }

                        Label {
                            textFormat: Text.PlainText
                            Layout.fillWidth: true
                            visible: choice.choiceDetail.length > 0
                            text: choice.choiceDetail
                            color: Theme.textMuted
                            elide: Text.ElideMiddle
                        }
                    }

                    background: Rectangle {
                        radius: Theme.radius
                        color: choice.down || choice.hovered ? Theme.surfaceRaised : Theme.background
                        // A click gives a row no keyboard, so a row
                        // that has it was gone to with the keyboard,
                        // by Tab or from the row beside it.
                        border.width: choice.activeFocus ? 2 : 1
                        border.color: choice.activeFocus ? Theme.text : Theme.border
                    }
                }

                ScrollBar.vertical: ScrollBar {
                    policy: ScrollBar.AsNeeded
                }

                WheelScroll {
                    view: choices
                }
            }
        }

        // A server of the user's own: where it is, and who they are there.
        ColumnLayout {
            Layout.fillWidth: true
            visible: dialog.takesServer
            spacing: Theme.spacing

            Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                text: dialog.serverAsks + " " + dialog.serverKeeps
                color: Theme.textMuted
                wrapMode: Text.WordWrap
            }

            Field {
                id: address

                placeholderText: qsTr("Server address, such as https://music.example.org")
                inputMethodHints: Qt.ImhUrlCharactersOnly | Qt.ImhNoPredictiveText | Qt.ImhNoAutoUppercase
                Accessible.name: qsTr("Server address")
            }

            Field {
                id: username

                visible: dialog.wantsUser
                placeholderText: dialog.needsUser ? qsTr("User name") : qsTr("User name, if the server asks for one")
                Accessible.name: qsTr("User name")
            }

            Field {
                id: password

                visible: dialog.wantsPassword
                placeholderText: dialog.needsPassword || dialog.needsUser ? qsTr("Password") : qsTr("Password, if the server asks for one")
                echoMode: TextInput.Password
                inputMethodHints: Qt.ImhSensitiveData | Qt.ImhNoPredictiveText | Qt.ImhNoAutoUppercase
                Accessible.name: qsTr("Password")
            }
        }

        // A page of the source's own, in the user's web browser, and the
        // address it ends at to copy back.
        ColumnLayout {
            Layout.fillWidth: true
            visible: dialog.takesPastedLink
            spacing: Theme.spacing

            Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                text: qsTr("You sign in to %1 on its own page, in your web browser: %2 never sees your password. What is kept afterwards, in your desktop keyring or in a file only you can read where there is no keyring, is the key %1 gives back, until you sign out.").arg(Account.signInService).arg(App.name)
                color: Theme.textMuted
                wrapMode: Text.WordWrap
            }

            Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                text: qsTr("Open the page and sign in there. Then copy the whole address your browser ends at, even if it shows an error or an empty page, and paste it here. Show that address to nobody: it can sign in as you.")
                color: Theme.text
                wrapMode: Text.WordWrap
            }

            PageButton {
                id: pageButton

                text: Account.signInPage.length > 0 ? qsTr("Open the page again") : qsTr("Open the sign-in page")
                primary: Account.signInPage.length === 0
                enabled: !Account.busy
                onClicked: dialog.openPage()
            }

            // The page's address, to copy where no browser opened.
            Field {
                visible: Account.signInPage.length > 0
                enabled: true
                readOnly: true
                text: Account.signInPage
                Accessible.name: qsTr("Address of the sign-in page")
                onAccepted: {}
            }

            Field {
                id: endedAt

                placeholderText: qsTr("The address your browser ended at")
                inputMethodHints: Qt.ImhSensitiveData | Qt.ImhNoPredictiveText | Qt.ImhNoAutoUppercase
                Accessible.name: qsTr("The address your browser ended at")
                onAccepted: dialog.signInWithAddress()
            }
        }

        // A page of the source's own, in the user's web browser.
        ColumnLayout {
            Layout.fillWidth: true
            visible: dialog.takesLink
            spacing: Theme.spacing

            Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                // The other way by a page has said so already.
                visible: !dialog.takesPastedLink
                text: qsTr("You sign in to %1 on its own page, in your web browser: %2 never sees your password. What is kept afterwards, in your desktop keyring or in a file only you can read where there is no keyring, is the key %1 gives back, until you sign out.").arg(Account.signInService).arg(App.name)
                color: Theme.textMuted
                wrapMode: Text.WordWrap
            }

            Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                visible: Account.linkUrl.length > 0
                text: Account.linkCode.length > 0 ? qsTr("The page has been opened in your browser. Type this code there: %1").arg(Account.linkCode) : qsTr("The page has been opened in your browser. This window closes when you are done there.")
                color: Theme.text
                wrapMode: Text.WordWrap
            }

            // The page's address, to copy where no browser opened.
            Field {
                visible: Account.linkUrl.length > 0
                enabled: true
                readOnly: true
                text: Account.linkUrl
                Accessible.name: qsTr("Address of the sign-in page")
                onAccepted: {}
            }
        }

        Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            visible: text.length > 0
            text: !Account.busy ? Account.error : dialog.byLink ? qsTr("Waiting for you to sign in on that page...") : dialog.askingForPage ? qsTr("Asking for the sign-in page...") : dialog.readingFrom.length > 0 ? qsTr("Reading the sign-in from %1...").arg(dialog.readingFrom) : qsTr("Signing in...")
            color: Account.busy ? Theme.textMuted : Theme.danger
            wrapMode: Text.WordWrap
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: Theme.spacing

            PageButton {
                id: choose

                visible: dialog.takesCookies
                text: qsTr("Choose file...")
                enabled: !Account.busy && !Account.choosing
                onClicked: Account.chooseFile(qsTr("Choose a cookies file"), qsTr("Cookies files"), qsTr("All files"))
            }

            Item {
                Layout.fillWidth: true
            }

            PageButton {
                text: qsTr("Cancel")
                // A sign-in that waits for the user can be given up; one
                // that is being tried is over in a moment.
                enabled: !Account.busy || dialog.byLink || dialog.askingForPage
                onClicked: dialog.giveUp()
            }

            PageButton {
                visible: dialog.takesCookies
                text: qsTr("Sign in")
                primary: true
                enabled: !Account.busy && given.text.trim().length > 0
                onClicked: {
                    dialog.readingFrom = "";
                    dialog.byLink = false;
                    Account.signIn(given.text);
                }
            }

            PageButton {
                visible: dialog.takesServer
                text: qsTr("Sign in")
                primary: true
                enabled: !Account.busy && dialog.serverGiven
                onClicked: dialog.signInToServer()
            }

            PageButton {
                visible: dialog.takesPastedLink
                text: qsTr("Sign in")
                primary: true
                enabled: !Account.busy && endedAt.text.trim().length > 0
                onClicked: dialog.signInWithAddress()
            }

            PageButton {
                id: linkButton

                visible: dialog.takesLink
                text: Account.linkUrl.length > 0 ? qsTr("Open the page again") : dialog.takesPastedLink ? qsTr("Sign in with a code instead") : qsTr("Open the sign-in page")
                primary: !dialog.takesPastedLink
                enabled: !Account.busy || Account.linkUrl.length > 0
                onClicked: {
                    if (Account.linkUrl.length > 0) {
                        Qt.openUrlExternally(Account.linkUrl);
                        return;
                    }
                    dialog.readingFrom = "";
                    dialog.byLink = true;
                    Account.signInWithLink();
                }
            }
        }
    }
}
