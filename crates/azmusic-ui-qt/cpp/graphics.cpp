// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

#include "azmusic-ui-qt/cpp/graphics.h"

#include <QtCore/QString>
#include <QtQuick/QQuickWindow>

namespace azmusic {

void drawWithoutGraphicsCard()
{
    // Qt Quick's own renderer for when there is no graphics card to use.
    // It draws everything the interface has: no shader effects are used
    // anywhere in it, which is what that renderer leaves out.
    QQuickWindow::setSceneGraphBackend(QStringLiteral("software"));
}

} // namespace azmusic
