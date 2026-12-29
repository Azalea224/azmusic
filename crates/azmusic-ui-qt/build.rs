// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Generates the C++ side of the Rust/QML bridge and bundles the QML files.

use cxx_qt_build::{CxxQtBuilder, QmlFile, QmlModule};

fn main() {
    // The ones there is one of, for every other file to read.
    let singletons = ["qml/Icons.qml", "qml/Sizes.qml"];
    let module = QmlModule::new("io.github.azalea224.azmusic")
        .qml_files(singletons.map(|file| QmlFile::from(file).singleton(true)))
        .qml_files([
            "qml/BarPanel.qml",
            "qml/AddToPlaylistDialog.qml",
            "qml/BrowsePage.qml",
            "qml/CardGrid.qml",
            "qml/CardLine.qml",
            "qml/CategoryGrid.qml",
            "qml/CommentsPage.qml",
            "qml/CoverArt.qml",
            "qml/CoverCard.qml",
            "qml/DiagnosticsPage.qml",
            "qml/EmptyPage.qml",
            "qml/Icon.qml",
            "qml/IconButton.qml",
            "qml/ItemRow.qml",
            "qml/LinkButton.qml",
            "qml/LinkClipboard.qml",
            "qml/ListFoot.qml",
            "qml/ListPlace.qml",
            "qml/Main.qml",
            "qml/MiniLyrics.qml",
            "qml/MiniPlayer.qml",
            "qml/PageButton.qml",
            "qml/PageTabs.qml",
            "qml/Notice.qml",
            "qml/PlayerBar.qml",
            "qml/PlayerMenu.qml",
            "qml/PlaylistDialog.qml",
            "qml/PluginAsks.qml",
            "qml/PluginCaptions.qml",
            "qml/PluginOffer.qml",
            "qml/PluginOverlay.qml",
            "qml/PluginWidgets.qml",
            "qml/QueuePage.qml",
            "qml/RequirementsNotice.qml",
            "qml/SaveNoticeDialog.qml",
            "qml/SearchPage.qml",
            "qml/SearchSuggestions.qml",
            "qml/SectionHeading.qml",
            "qml/SegmentedChoice.qml",
            "qml/SettingHeading.qml",
            "qml/SettingHint.qml",
            "qml/SettingRow.qml",
            "qml/SettingSwitch.qml",
            "qml/SettingWords.qml",
            "qml/SettingsAbout.qml",
            "qml/SettingsAppearance.qml",
            "qml/SettingsDesktop.qml",
            "qml/SettingsPage.qml",
            "qml/SettingsPlayback.qml",
            "qml/SettingsPlugins.qml",
            "qml/SettingsSources.qml",
            "qml/SettingsTab.qml",
            "qml/ShortcutList.qml",
            "qml/Shortcuts.qml",
            "qml/Sidebar.qml",
            "qml/SignInDialog.qml",
            "qml/SourceNoticeDialog.qml",
            "qml/SourceSettings.qml",
            "qml/SpeedMenu.qml",
            "qml/ThemedDialog.qml",
            "qml/ThemedField.qml",
            "qml/ThemedMenu.qml",
            "qml/ThemedMenuItem.qml",
            "qml/ThemedMenuSeparator.qml",
            "qml/ThemedSlider.qml",
            "qml/ThemedSwitch.qml",
            "qml/TrackMenu.qml",
            "qml/TrackRow.qml",
            "qml/VolumeControl.qml",
            "qml/WheelScroll.qml",
        ]);
    CxxQtBuilder::new_qml_module(module)
        .files([
            "src/account.rs",
            "src/bridge.rs",
            "src/comments.rs",
            "src/diagnostics.rs",
            "src/extensions.rs",
            "src/graphics.rs",
            "src/offline.rs",
            "src/pages.rs",
            "src/player.rs",
            "src/preferences.rs",
            "src/queue.rs",
            "src/search.rs",
            "src/sources.rs",
            "src/suggestions.rs",
            "src/text.rs",
            "src/theme.rs",
        ])
        // Qt's version and its message handler, which have no Rust binding.
        .cpp_file("cpp/qtmessages.cpp")
        // The choice of how text is drawn, which has none either.
        .cpp_file("cpp/text.cpp")
        // And what the windows are drawn with.
        .cpp_file("cpp/graphics.cpp")
        .build()
        .export();
}
