// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

#include "azmusic-ui-qt/cpp/text.h"

#include <QtQuick/QQuickWindow>

namespace azmusic {

void drawTextNatively()
{
    // Qt Quick's own way (a distance field a glyph, kept for good) is
    // cheap for an alphabet and ruinous for Chinese, Japanese or Korean:
    // 980 characters on show took azmusic from 338 MB to 1.4 GB, where
    // this way takes 351 MB (2026-12-25, docs/src/contributing/
    // performance.md). Titles and lyrics bring new characters with every
    // song. What is given up is text that stays sharp while it is scaled
    // or turned, which nothing in the interface does.
    QQuickWindow::setTextRenderType(QQuickWindow::NativeTextRendering);
}

} // namespace azmusic
