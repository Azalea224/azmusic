// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

#include "azmusic-ui-qt/cpp/qtmessages.h"

#include <QtCore/QtGlobal>
#include <QtCore/qlogging.h>

#include <optional>

namespace {

using Sink = rust::Fn<void(int, const QString &, const QString &)>;

// Set once, before Qt has anything to say, and only read afterwards.
std::optional<Sink> sink;
QtMessageHandler before = nullptr;

void handle(QtMsgType type, const QMessageLogContext &context, const QString &message)
{
    if (sink) {
        const QString category = QString::fromUtf8(context.category ? context.category : "");
        (*sink)(static_cast<int>(type), category, message);
    }
    if (before)
        before(type, context, message);
}

} // namespace

namespace azmusic {

QString qtVersion()
{
    return QString::fromLatin1(qVersion());
}

void catchQtMessages(Sink to)
{
    if (sink)
        return;
    sink = to;
    // Qt gives back its own handler when none was installed.
    before = qInstallMessageHandler(handle);
}

} // namespace azmusic
