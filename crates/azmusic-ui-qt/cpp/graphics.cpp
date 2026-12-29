// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

#include "azmusic-ui-qt/cpp/graphics.h"

#include <QtGui/QSurfaceFormat>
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

void askForFullColour()
{
    // Asked for no depth, Qt takes a driver's smallest: under Wayland the
    // windows had 16 bits a pixel, and pictures had bands in them.
    QSurfaceFormat format = QSurfaceFormat::defaultFormat();
    format.setRedBufferSize(8);
    format.setGreenBufferSize(8);
    format.setBlueBufferSize(8);
    QSurfaceFormat::setDefaultFormat(format);
}

} // namespace azmusic
