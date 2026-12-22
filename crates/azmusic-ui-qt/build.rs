// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Generates the C++ side of the Rust/QML bridge and bundles the QML files.

use cxx_qt_build::{CxxQtBuilder, QmlModule};

fn main() {
    CxxQtBuilder::new_qml_module(QmlModule::new("io.github.azalea224.azmusic").qml_files([
        "qml/Main.qml",
        "qml/PlayerBar.qml",
        "qml/QueuePage.qml",
        "qml/SearchPage.qml",
        "qml/Sidebar.qml",
        "qml/ThemedMenu.qml",
        "qml/ThemedSlider.qml",
        "qml/TrackRow.qml",
        "qml/TransportButton.qml",
        "qml/TransportIcon.qml",
    ]))
    .files([
        "src/bridge.rs",
        "src/player.rs",
        "src/queue.rs",
        "src/search.rs",
    ])
    .build()
    .export();
}
