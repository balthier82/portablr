#!/usr/bin/env bash
# Builds dist/Portablr-<version>-<arch>.AppImage for the architecture of the
# machine it runs on (x86_64 or aarch64), bundling GTK 4 and libadwaita.
#
# Requirements: a Rust toolchain, the GTK 4 / libadwaita development packages,
# curl, file and patchelf. CI runs it on Ubuntu 24.04 so the AppImage works on
# any distribution with glibc 2.39 or newer.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ARCH="$(uname -m)"
APP_ID="io.github.balthier82.Portablr"
VERSION="$(grep -m1 '^version' "$ROOT/Cargo.toml" | cut -d'"' -f2)"
WORK="$ROOT/target/appimage-$ARCH"
APPDIR="$WORK/AppDir"
TOOLS="$WORK/tools"
DIST="$ROOT/dist"

case "$ARCH" in
  x86_64|aarch64) ;;
  *) echo "unsupported architecture: $ARCH" >&2; exit 1 ;;
esac

echo "==> Building Portablr $VERSION for $ARCH"
cargo build --release --locked --manifest-path "$ROOT/Cargo.toml"

rm -rf "$APPDIR"
mkdir -p "$TOOLS" "$DIST" \
  "$APPDIR/usr/bin" \
  "$APPDIR/usr/share/applications" \
  "$APPDIR/usr/share/metainfo" \
  "$APPDIR/usr/share/icons/hicolor/scalable/apps"

install -m755 "$ROOT/target/release/portablr" "$APPDIR/usr/bin/portablr"
install -m644 "$ROOT/data/$APP_ID.desktop" "$APPDIR/usr/share/applications/"
install -m644 "$ROOT/data/$APP_ID.metainfo.xml" "$APPDIR/usr/share/metainfo/"
install -m644 "$ROOT/data/icons/hicolor/scalable/apps/$APP_ID.svg" \
  "$APPDIR/usr/share/icons/hicolor/scalable/apps/"

# Symbolic icons used by the interface, for hosts without the Adwaita theme.
if [ -d /usr/share/icons/Adwaita ]; then
  mkdir -p "$APPDIR/usr/share/icons/Adwaita"
  cp -r /usr/share/icons/Adwaita/index.theme "$APPDIR/usr/share/icons/Adwaita/"
  for dir in /usr/share/icons/Adwaita/symbolic /usr/share/icons/Adwaita/scalable; do
    [ -d "$dir" ] && cp -r "$dir" "$APPDIR/usr/share/icons/Adwaita/"
  done
fi

fetch() {
  local url="$1" file="$TOOLS/$2"
  if [ ! -x "$file" ]; then
    echo "==> Downloading $2"
    curl -fsSL --retry 3 -o "$file" "$url"
    chmod +x "$file"
  fi
}
fetch "https://github.com/linuxdeploy/linuxdeploy/releases/download/continuous/linuxdeploy-$ARCH.AppImage" "linuxdeploy-$ARCH.AppImage"
fetch "https://raw.githubusercontent.com/linuxdeploy/linuxdeploy-plugin-gtk/master/linuxdeploy-plugin-gtk.sh" "linuxdeploy-plugin-gtk.sh"
fetch "https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-$ARCH.AppImage" "appimagetool-$ARCH.AppImage"

export APPIMAGE_EXTRACT_AND_RUN=1
export DEPLOY_GTK_VERSION=4
export ARCH
export PATH="$TOOLS:$PATH"
OUTPUT="$DIST/Portablr-$VERSION-$ARCH.AppImage"

# 1. Collect the libraries (GTK 4, libadwaita and their dependencies) as a
#    fallback for systems that do not have them.
cd "$WORK"
"$TOOLS/linuxdeploy-$ARCH.AppImage" \
  --appdir "$APPDIR" \
  --desktop-file "$APPDIR/usr/share/applications/$APP_ID.desktop" \
  --icon-file "$APPDIR/usr/share/icons/hicolor/scalable/apps/$APP_ID.svg" \
  --plugin gtk

# 2. Our launcher must be the entry point. With plugin hooks, linuxdeploy
#    generates an AppRun that always sources them (forcing GTK_THEME, the X11
#    backend and the bundled data folders); ours sources them only when the
#    bundled libraries are actually used.
rm -f "$APPDIR/AppRun" "$APPDIR/AppRun.wrapped"
install -m755 "$ROOT/packaging/AppRun" "$APPDIR/AppRun"
cmp -s "$ROOT/packaging/AppRun" "$APPDIR/AppRun" || { echo "AppRun was not replaced" >&2; exit 1; }

# 3. No RPATH on the program: AppRun decides between host and bundled
#    libraries through LD_LIBRARY_PATH.
patchelf --remove-rpath "$APPDIR/usr/bin/portablr"

# 4. Pack the AppDir.
rm -f "$OUTPUT" "$OUTPUT.zsync"
"$TOOLS/appimagetool-$ARCH.AppImage" \
  -u "gh-releases-zsync|balthier82|portablr|latest|Portablr-*-$ARCH.AppImage.zsync" \
  "$APPDIR" "$OUTPUT"
if [ -f "$WORK/$(basename "$OUTPUT").zsync" ]; then
  mv "$WORK/$(basename "$OUTPUT").zsync" "$DIST/"
fi
echo "==> Ready: $OUTPUT"
