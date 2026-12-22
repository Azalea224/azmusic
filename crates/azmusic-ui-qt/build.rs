// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Generates the C++ side of the Rust/QML bridge and bundles the QML files.

use cxx_qt_build::{CxxQtBuilder, QmlModule};

fn main() {
    CxxQtBuilder::new_qml_module(
        QmlModule::new("io.github.azalea224.azmusic").qml_files(["qml/Main.qml"]),
    )
    .files(["src/bridge.rs"])
    .build()
    .export();
}
