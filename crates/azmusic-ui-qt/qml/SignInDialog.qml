// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The window for signing in to a music source, in the ways that source
// says it takes (`Account.signInMethods`):
//
// - `browser`: the cookies are read out of a browser on this computer;
// - `cookies`: they are given as a file or pasted. For a source that takes
//   both, the browsers are what the window opens on, and this is behind
//   a line that leads to it, unless no browser was found;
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

ThemedDialog {
    id: dialog

    heading: qsTr("Sign in to %1").arg(Account.signInService)
    status: {
        if (!Account.busy)
            return Account.error;
        if (dialog.byLink)
            return qsTr("Waiting for you to sign in on that page\u2026");
        if (dialog.askingForPage)
            return qsTr("Asking for the sign-in page\u2026");
        if (dialog.readingFrom.length > 0)
            return qsTr("Reading the sign-in from %1\u2026 Your desktop may ask for the keyring's password.").arg(dialog.readingFrom);
        return qsTr("Signing in\u2026");
    }
    failed: !Account.busy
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

    // Whether the user asked for the way by a file, of a source that
    // reads browsers too.
    property bool byFile: false

    // Whether that way is the one on show, and whether the browsers are.
    // Until they have been looked for, nobody knows that there are none.
    readonly property bool showsFile: dialog.takesCookies && (dialog.byFile || !dialog.takesBrowser || (Account.browsersLooked && Account.browserIds.length === 0))
    readonly property bool showsBrowsers: dialog.takesBrowser && !dialog.showsFile

    // What a server of this source takes beside its address.
    readonly property bool wantsUser: Account.serverUser !== "unused"
    readonly property bool needsUser: Account.serverUser === "required"
    readonly property bool wantsPassword: Account.serverPassword !== "unused"
    readonly property bool needsPassword: Account.serverPassword === "required"

    // Whether what a server is signed in to with is all there.
    readonly property bool serverGiven: address.text.trim().length > 0 && (!dialog.needsUser || username.text.trim().length > 0) && (!dialog.needsPassword || password.text.length > 0)

    // What there is to say of the server that its fields do not. Which
    // kind of server is in the heading.
    readonly property string serverAsks: {
        const words = [];
        if (dialog.takesPick)
            words.push(qsTr("Or give the address of a server that was not found."));
        if (!dialog.wantsUser && !dialog.wantsPassword)
            words.push(qsTr("No user name or password is needed."));
        return words.join(" ");
    }

    // What is kept of a sign-in to a server, in a sentence that is true
    // of this source: one keeps a key in the password's place, another
    // has only the password to keep.
    readonly property string serverKeeps: {
        if (!dialog.wantsPassword)
            return qsTr("Your choice of server is kept in your desktop keyring, or in a file only you can read where there is no keyring, until you sign out.");
        if (Account.passwordKept)
            return qsTr("A password the server asks for is kept as it is, since there is no key to keep in its place: in your desktop keyring, or in a file only you can read where there is no keyring, until you sign out. It is sent to that server with every request.");
        return qsTr("Your password is not kept. A key for that server alone is, in your desktop keyring or in a file only you can read where there is no keyring, until you sign out.");
    }

    // Opens the window for the source with this id, or for the one on
    // show when the id is empty.
    function openFor(sourceId) {
        Account.aim(sourceId);
        dialog.open();
    }

    // Goes over to the way by a file, or back to the browsers. What was
    // pasted does not wait behind them.
    function goByFile(file) {
        dialog.byFile = file;
        given.clear();
        Account.dismissError();
    }

    // Signs in with the cookies file, or the cookies, that were given.
    function signInWithCookies() {
        dialog.readingFrom = "";
        dialog.byLink = false;
        Account.signIn(given.text);
    }

    // Opens a page of the source's to finish the sign-in on, or that
    // same page once more.
    function signInByLink() {
        if (Account.linkUrl.length > 0) {
            Qt.openUrlExternally(Account.linkUrl);
            return;
        }
        dialog.readingFrom = "";
        dialog.byLink = true;
        Account.signInWithLink();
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
        dialog.byFile = false;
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
        else if (dialog.showsFile)
            given.forceActiveFocus();
        else if (dialog.showsBrowsers)
            // On none of the browsers: whose cookies are read is not to
            // be settled by an Enter still held down.
            dialog.restKeyboard();
        else if (dialog.takesPastedLink)
            pageButton.forceActiveFocus();
        else
            linkButton.forceActiveFocus();
    }
    // The browsers have been looked for: there is none, and the other way
    // is on show after all, or there is one now where there was none.
    onShowsFileChanged: {
        if (!dialog.visible)
            return;
        if (dialog.showsFile)
            given.forceActiveFocus();
        else
            dialog.restKeyboard();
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
            if (!dialog.opened)
                return;
            Qt.openUrlExternally(url);
            // What the user comes back with goes here.
            if (Account.signInPage.length > 0)
                endedAt.forceActiveFocus(Qt.TabFocusReason);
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

    // Only used where the desktop has no file chooser of its own to ask:
    // see `Account.chooseFile`.
    FileDialog {
        id: chooser

        title: qsTr("Choose a cookies file")
        nameFilters: [qsTr("Cookies files (*.txt)"), qsTr("All files (*)")]
        // The file comes as an address, with spaces and the like escaped.
        onAccepted: given.text = decodeURIComponent(chooser.selectedFile.toString().replace(/^file:\/\//, ""))
    }

    // A field of a sign-in, which is neither prose nor to be changed while
    // one is under way.
    component Field: ThemedField {
        enabled: !Account.busy
        inputMethodHints: Qt.ImhNoPredictiveText | Qt.ImhNoAutoUppercase
        onAccepted: dialog.signInToServer()
    }

    // The browsers the provider can read by itself.
    ColumnLayout {
        Layout.fillWidth: true
        visible: dialog.showsBrowsers
        spacing: Theme.spacing * 1.5

        Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            text: qsTr("Pick a browser on this computer that is signed in to %1. yt-dlp reads its cookies, and only the ones for %1 are kept: in your desktop keyring, or in a file only you can read where there is no keyring, until you sign out.").arg(Account.signInService)
            color: Theme.textMuted
            wrapMode: Text.WordWrap
        }

        Flow {
            Layout.fillWidth: true
            visible: browsers.count > 0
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

        // For a source that takes nothing else.
        Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            visible: Account.browsersLooked && browsers.count === 0
            text: qsTr("No browser was found that can be read.")
            color: Theme.textMuted
            wrapMode: Text.WordWrap
        }

        LinkButton {
            visible: dialog.takesCookies
            enabled: !Account.busy
            text: qsTr("Use a cookies file instead")
            onClicked: dialog.goByFile(true)
        }
    }

    // The cookies in a file, or pasted.
    ColumnLayout {
        Layout.fillWidth: true
        visible: dialog.showsFile
        spacing: Theme.spacing * 1.5

        Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            text: qsTr("Sign in to %1 in your web browser, export the cookies it holds for the service as a cookies.txt file, and choose that file. The cookies of a request, pasted, work too. They are kept in your desktop keyring, or in a file only you can read where there is no keyring, until you sign out.").arg(Account.signInService)
            color: Theme.textMuted
            wrapMode: Text.WordWrap
        }

        PageButton {
            id: choose

            text: qsTr("Choose file\u2026")
            enabled: !Account.busy && !Account.choosing
            onClicked: Account.chooseFile(qsTr("Choose a cookies file"), qsTr("Cookies files"), qsTr("All files"))
        }

        ScrollView {
            Layout.fillWidth: true
            Layout.preferredHeight: Theme.baseSize * 5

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
                KeyNavigation.tab: browsers.count > 0 ? backToBrowsers : cancel
                KeyNavigation.backtab: choose

                background: Rectangle {
                    radius: Theme.radius
                    color: Theme.background
                    border.width: given.activeFocus ? 2 : 1
                    border.color: given.activeFocus ? Theme.accent : Theme.border
                }
            }
        }

        LinkButton {
            id: backToBrowsers

            visible: browsers.count > 0
            enabled: !Account.busy
            text: qsTr("Read from a browser instead")
            onClicked: dialog.goByFile(false)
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
            text: qsTr("Pick one of what %1 finds. It looks as this window opens and when you press \u201cLook again\u201d, and at no other time.").arg(Account.signInService)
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
                        return qsTr("Looking\u2026");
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
            spacing: Theme.spacing / 2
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
            visible: text.length > 0
            text: dialog.serverAsks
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
            Accessible.description: dialog.needsUser ? "" : qsTr("Leave it empty if the server asks for none")
        }

        Field {
            id: password

            visible: dialog.wantsPassword
            placeholderText: dialog.needsPassword || dialog.needsUser ? qsTr("Password") : qsTr("Password, if the server asks for one")
            echoMode: TextInput.Password
            inputMethodHints: Qt.ImhSensitiveData | Qt.ImhNoPredictiveText | Qt.ImhNoAutoUppercase
            Accessible.name: qsTr("Password")
            Accessible.description: dialog.needsPassword || dialog.needsUser ? "" : qsTr("Leave it empty if the server asks for none")
        }

        // Of the password this says what the source says of it.
        Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            text: dialog.serverKeeps
            color: dialog.wantsPassword && Account.passwordKept ? Theme.text : Theme.textMuted
            wrapMode: Text.WordWrap
        }
    }

    // A page of the source's own, in the user's web browser, finished
    // there or with the address it ends at to copy back.
    Label {
        textFormat: Text.PlainText
        Layout.fillWidth: true
        visible: dialog.takesPastedLink || dialog.takesLink
        text: qsTr("You sign in on %1's own page, in your web browser: %2 never sees your password. The key %1 gives back is kept in your desktop keyring, or in a file only you can read where there is no keyring, until you sign out.").arg(Account.signInService).arg(App.name)
        color: Theme.textMuted
        wrapMode: Text.WordWrap
    }

    ColumnLayout {
        Layout.fillWidth: true
        visible: dialog.takesPastedLink
        spacing: Theme.spacing

        Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            text: qsTr("Sign in on the page, then copy the whole address your browser ends at, even if it shows an error or an empty page, and paste it here. Show that address to nobody: it can sign in as you.")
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

        LinkButton {
            visible: dialog.takesLink
            enabled: !Account.busy || Account.linkUrl.length > 0
            text: Account.linkUrl.length > 0 ? qsTr("Open the page again") : qsTr("Sign in with a code instead")
            onClicked: dialog.signInByLink()
        }
    }

    ColumnLayout {
        Layout.fillWidth: true
        visible: dialog.takesLink && Account.linkUrl.length > 0
        spacing: Theme.spacing

        Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            text: Account.linkCode.length > 0 ? qsTr("The page has been opened in your browser. Type this code there: %1").arg(Account.linkCode) : qsTr("The page has been opened in your browser. This window closes when you are done there.")
            color: Theme.text
            wrapMode: Text.WordWrap
        }

        // The page's address, to copy where no browser opened.
        Field {
            enabled: true
            readOnly: true
            text: Account.linkUrl
            Accessible.name: qsTr("Address of the sign-in page")
            onAccepted: {}
        }
    }

    buttons: [
        PageButton {
            id: cancel

            text: qsTr("Cancel")
            // A sign-in that waits for the user can be given up; one that
            // is being tried is over in a moment.
            enabled: !Account.busy || dialog.byLink || dialog.askingForPage
            onClicked: dialog.giveUp()
        },
        PageButton {
            visible: dialog.showsFile
            text: qsTr("Sign in")
            primary: true
            enabled: !Account.busy && given.text.trim().length > 0
            onClicked: dialog.signInWithCookies()
        },
        PageButton {
            visible: dialog.takesServer
            text: qsTr("Sign in")
            primary: true
            enabled: !Account.busy && dialog.serverGiven
            onClicked: dialog.signInToServer()
        },
        PageButton {
            visible: dialog.takesPastedLink
            text: qsTr("Sign in")
            primary: true
            enabled: !Account.busy && endedAt.text.trim().length > 0
            onClicked: dialog.signInWithAddress()
        },
        PageButton {
            id: linkButton

            visible: dialog.takesLink && !dialog.takesPastedLink
            text: Account.linkUrl.length > 0 ? qsTr("Open the page again") : qsTr("Open the sign-in page")
            primary: true
            enabled: !Account.busy || Account.linkUrl.length > 0
            onClicked: dialog.signInByLink()
        }
    ]
}
