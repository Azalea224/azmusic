#!/usr/bin/env bash
# Builds an AppImage of azmusic for the machine's architecture.
#
#   packaging/appimage/build.sh [output-directory]
#
# Expects a release build to exist already (`cargo build --release -p
# azmusic`), Qt's qmake on PATH or in $QMAKE, and Rust's wasm32-wasip2
# target for the plugins that ship inside (packaging/build-plugins.sh). Bundles Qt and the QML
# modules the interface imports. The result runs on distributions at least
# as new as the one it was built on, so release builds are made on the
# oldest Ubuntu LTS still supported.
#
# With `zsyncmake` on PATH (the `zsync` package) the AppImage also says
# where its updates are, and a `.zsync` file is written beside it, so that
# AppImageUpdate, Gear Lever and the like can update it. azmusic's own
# updater needs neither. $AZMUSIC_UPDATE_CHANNEL names the release such
# tools follow: `latest` (the default) or a tag such as `nightly`.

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
out=$(cd "$out" && pwd)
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
# The Wayland platform plugins load plugins of their own: how a window is
# made, how OpenGL draws in it, and its frame. linuxdeploy's Qt plugin
# packs those three folders only for this module, going by its name; the
# module itself azmusic does not use, and it need not be there.
export EXTRA_QT_MODULES=waylandcompositor

# Where the Qt plugin looks for `import` statements to decide which QML
# modules to bundle.
export QML_SOURCES_PATHS=$root/crates/azmusic-ui-qt/qml
# Runners and containers have no FUSE, so the tools unpack themselves.
export APPIMAGE_EXTRACT_AND_RUN=1
export LINUXDEPLOY_OUTPUT_VERSION=$version
name=azmusic-$version-$arch.AppImage
export LDAI_OUTPUT=$out/$name

# Update information for other programs: which GitHub release to look at
# and what its zsync file is called. The owner and name here must stay the
# ones the updater in crates/azmusic-integrations/src/updater.rs asks about.
# Without zsyncmake there would be no zsync file for it to point at, so it
# is left out.
channel=${AZMUSIC_UPDATE_CHANNEL:-latest}
if [[ ! $channel =~ ^[A-Za-z0-9._-]+$ ]]; then
  echo "AZMUSIC_UPDATE_CHANNEL is not a release name: $channel" >&2
  exit 1
fi
if command -v zsyncmake >/dev/null; then
  export LDAI_UPDATE_INFORMATION="gh-releases-zsync|Azalea224|azmusic|$channel|azmusic-*-$arch.AppImage.zsync"
else
  echo "zsyncmake not found: building without update information for other programs" >&2
fi
export PATH=$work/tools:$PATH

rm -rf "$work/AppDir"
install -Dm644 "$root/packaging/linux/$id.metainfo.xml" \
  "$work/AppDir/usr/share/metainfo/$id.metainfo.xml"
# The licence, the permission for plugins that goes with it, and the
# licence of the icons, which asks to go where they go.
install -Dm644 -t "$work/AppDir/usr/share/licenses/azmusic" \
  "$root/LICENSE" "$root/LICENSE-PLUGINS.md" "$root/LICENSE-ICONS.md"
# The plugins that ship with azmusic, where it looks for them: beside the
# program, in ../lib/azmusic/plugins.
"$root/packaging/build-plugins.sh" "$work/AppDir/usr/lib/azmusic/plugins" \
  lyrics-overlay sleep-timer
rm -f "$out/$name.zsync"
# Run from the output folder: appimagetool writes the zsync file into the
# folder it is run from.
(
  cd "$out"
  "$work/tools/linuxdeploy-$arch.AppImage" \
    --appdir "$work/AppDir" \
    --executable "$binary" \
    --desktop-file "$root/packaging/linux/$id.desktop" \
    --icon-file "$root/packaging/linux/$id.svg" \
    --plugin qt \
    --output appimage
)

# Without these Qt says so in the log and goes on to X11: azmusic then runs
# through XWayland, and where there is none it does not start.
if [[ -n $(find "$work/AppDir/usr/plugins/platforms" -name 'libqwayland*') ]]; then
  for plugin in wayland-shell-integration/libxdg-shell.so \
    wayland-graphics-integration-client/libqt-plugin-wayland-egl.so; do
    if [[ ! -f $work/AppDir/usr/plugins/$plugin ]]; then
      echo "the AppImage has Qt's Wayland platform but not $plugin" >&2
      exit 1
    fi
  done
fi

echo "built $LDAI_OUTPUT"
if [[ -n ${LDAI_UPDATE_INFORMATION:-} ]]; then
  # appimagetool makes the zsync file only when it finds zsyncmake itself,
  # and says nothing when it does not. An AppImage that points at a zsync
  # file nobody made would fail in every tool that reads it, so make sure.
  if [[ ! -f $out/$name.zsync ]]; then
    (cd "$out" && zsyncmake -u "$name" -o "$name.zsync" "$name")
  fi
  echo "built $out/$name.zsync"
fi
