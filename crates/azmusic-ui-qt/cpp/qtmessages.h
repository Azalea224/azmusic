// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The two things the diagnostics page needs from Qt that have no Rust
// binding: which Qt this is, and Qt's own messages (QML warnings among
// them), which otherwise only go to standard error or the journal.

#pragma once

#include <QtCore/QString>

#include "rust/cxx.h"

namespace azmusic {

// The version of Qt azmusic is running on, such as "6.9.1".
QString qtVersion();

// Has Qt hand each of its messages to `sink` and then to whatever handled
// them before, so they still reach standard error or the journal. `kind`
// is the QtMsgType as a number and `category` the logging category.
// Messages come from any thread.
void catchQtMessages(rust::Fn<void(int kind, const QString &category, const QString &message)> sink);

} // namespace azmusic
