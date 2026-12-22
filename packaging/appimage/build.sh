#!/usr/bin/env bash
# Builds an AppImage of azmusic for the machine's architecture.
#
#   packaging/appimage/build.sh [output-directory]
#
# Expects a release build to exist already (`cargo build --release -p
# azmusic`), and Qt's qmake on PATH or in $QMAKE. Bundles Qt and the QML
# modules the interface imports. The result runs on distributions at least
# as new as the one it was built on, so release builds are made on the
# oldest Ubuntu LTS still supported.

set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
out=${1:-$root/dist}
work=$root/target/appimage
id=io.github.azalea224.azmusic
arch=$(uname -m)

# linuxdeploy has no versioned stable releases, so pin its dated builds by
# checksum. To update: change the tags, download, and replace the sums.
linuxdeploy_tag=1-alpha-20251107-1
plugin_qt_tag=1-alpha-20250213-1
case "$arch" in
  x86_64)
    linuxdeploy_sha=c20cd71e3a4e3b80c3483cef793cda3f4e990aca14014d23c544ca3ce1270b4d
    plugin_qt_sha=15106be885c1c48a021198e7e1e9a48ce9d02a86dd0a1848f00bdbf3c1c92724
    ;;
  aarch64)
    linuxdeploy_sha=620095110d693282b8ebeb244a95b5e911cf8f65f76c88b4b47d16ae6346fcff
    plugin_qt_sha=bf1c24aff6d749b5cf423afad6f15abd4440f81dec1aab95706b25f6667cdcf1
    ;;
  *)
    echo "unsupported architecture: $arch" >&2
    exit 1
    ;;
esac

binary=$root/target/release/azmusic
if [[ ! -x $binary ]]; then
  echo "no release build found; run: cargo build --release -p azmusic" >&2
  exit 1
fi

QMAKE=${QMAKE:-$(command -v qmake6 || command -v qmake)}
export QMAKE
version=$("$binary" --version | awk '{print $2}')

mkdir -p "$work/tools" "$out"
fetch() { # url sha256 destination
  if [[ ! -f $3 ]] || ! echo "$2  $3" | sha256sum --check --quiet 2>/dev/null; then
    curl --fail --location --silent --show-error --output "$3" "$1"
    echo "$2  $3" | sha256sum --check --quiet
  fi
  chmod +x "$3"
}
fetch "https://github.com/linuxdeploy/linuxdeploy/releases/download/$linuxdeploy_tag/linuxdeploy-$arch.AppImage" \
  "$linuxdeploy_sha" "$work/tools/linuxdeploy-$arch.AppImage"
fetch "https://github.com/linuxdeploy/linuxdeploy-plugin-qt/releases/download/$plugin_qt_tag/linuxdeploy-plugin-qt-$arch.AppImage" \
  "$plugin_qt_sha" "$work/tools/linuxdeploy-plugin-qt-$arch.AppImage"

# Bundle the Wayland platform plugins when this Qt has them, so the AppImage
# runs natively on Wayland and not only through XWayland.
platforms=$("$QMAKE" -query QT_INSTALL_PLUGINS)/platforms
extra_platforms=()
for plugin in libqwayland-egl.so libqwayland-generic.so libqoffscreen.so; do
  [[ -f $platforms/$plugin ]] && extra_platforms+=("$plugin")
done
EXTRA_PLATFORM_PLUGINS=$(IFS=';'; echo "${extra_platforms[*]}")
export EXTRA_PLATFORM_PLUGINS

# Where the Qt plugin looks for `import` statements to decide which QML
# modules to bundle.
export QML_SOURCES_PATHS=$root/crates/azmusic-ui-qt/qml
# Runners and containers have no FUSE, so the tools unpack themselves.
export APPIMAGE_EXTRACT_AND_RUN=1
export LINUXDEPLOY_OUTPUT_VERSION=$version
export LDAI_OUTPUT=$out/azmusic-$version-$arch.AppImage
export PATH=$work/tools:$PATH

rm -rf "$work/AppDir"
install -Dm644 "$root/packaging/linux/$id.metainfo.xml" \
  "$work/AppDir/usr/share/metainfo/$id.metainfo.xml"
"$work/tools/linuxdeploy-$arch.AppImage" \
  --appdir "$work/AppDir" \
  --executable "$binary" \
  --desktop-file "$root/packaging/linux/$id.desktop" \
  --icon-file "$root/packaging/linux/$id.svg" \
  --plugin qt \
  --output appimage

echo "built $LDAI_OUTPUT"
