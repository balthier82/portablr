#!/usr/bin/env bash
# Builds dist/Portablr-<version>-<arch>.AppImage for the architecture of the
# machine it runs on (x86_64 or aarch64), bundling GTK 4 and libadwaita.
#
# Requirements: a Rust toolchain, the GTK 4 / libadwaita development packages,
# curl, file, patchelf and rsvg-convert. CI runs it on Ubuntu 24.04 so the AppImage works on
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
# Embed a copy of the catalog for the first start without a network.
mkdir -p "$WORK"
if curl -fsSL --retry 3 https://appimage.github.io/feed.json | gzip -9 > "$WORK/catalog-snapshot.json.gz.tmp" \
    && [ -s "$WORK/catalog-snapshot.json.gz.tmp" ]; then
  mv "$WORK/catalog-snapshot.json.gz.tmp" "$WORK/catalog-snapshot.json.gz"
  export PORTABLR_CATALOG_SNAPSHOT="$WORK/catalog-snapshot.json.gz"
else
  echo "warning: could not download the catalog snapshot; building without it" >&2
  rm -f "$WORK/catalog-snapshot.json.gz.tmp"
fi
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
# A 256x256 PNG for .DirIcon and the top of the AppDir (the AppImage tools
# and catalogs expect a bitmap there).
mkdir -p "$APPDIR/usr/share/icons/hicolor/256x256/apps"
rsvg-convert -w 256 -h 256 "$ROOT/data/icons/hicolor/scalable/apps/$APP_ID.svg" \
  -o "$APPDIR/usr/share/icons/hicolor/256x256/apps/$APP_ID.png"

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

# 3. Self-contained fallback: add the C library and every other library that
#    linuxdeploy leaves to the host, so the AppImage also runs on systems
#    older than the build machine. The graphics driver stack must always come
#    from the host and is never bundled.
DRIVER_LIBS='^(libGL|libEGL|libGLX|libGLdispatch|libOpenGL|libGLES|libvulkan|libdrm|libgbm|libnvidia|libcuda)'
added=1
while [ "$added" -gt 0 ]; do
  added=0
  while IFS= read -r lib; do
    name="$(basename "$lib")"
    if [ ! -e "$APPDIR/usr/lib/$name" ] && ! [[ "$name" =~ $DRIVER_LIBS ]]; then
      cp -L "$lib" "$APPDIR/usr/lib/$name"
      added=$((added + 1))
    fi
  done < <(
    find "$APPDIR/usr/bin/portablr" "$APPDIR/usr/lib" -type f \( -name portablr -o -name '*.so*' \) -print0 |
      xargs -0 -n1 sh -c 'LD_LIBRARY_PATH="$0" ldd "$1" 2>/dev/null' "$APPDIR/usr/lib" |
      awk '$2 == "=>" && $3 ~ /^\// {print $3} $1 ~ /^\/.*ld-linux/ {print $1}' | sort -u
  )
  echo "==> Bundled $added more libraries"
done
ls "$APPDIR"/usr/lib/ld-linux*.so.* >/dev/null || { echo "the dynamic loader was not bundled" >&2; exit 1; }
chmod +x "$APPDIR"/usr/lib/ld-linux*.so.*

# Top-level icon and .DirIcon as PNG.
rm -f "$APPDIR/.DirIcon" "$APPDIR/$APP_ID.svg" "$APPDIR/$APP_ID.png"
cp "$APPDIR/usr/share/icons/hicolor/256x256/apps/$APP_ID.png" "$APPDIR/$APP_ID.png"
ln -s "$APP_ID.png" "$APPDIR/.DirIcon"

# 4. No RPATH on the program: AppRun decides between host and bundled
#    libraries through LD_LIBRARY_PATH.
patchelf --remove-rpath "$APPDIR/usr/bin/portablr"

# 5. Pack the AppDir.
rm -f "$OUTPUT" "$OUTPUT.zsync"
"$TOOLS/appimagetool-$ARCH.AppImage" \
  -u "gh-releases-zsync|balthier82|portablr|latest|Portablr-*-$ARCH.AppImage.zsync" \
  "$APPDIR" "$OUTPUT"
if [ -f "$WORK/$(basename "$OUTPUT").zsync" ]; then
  mv "$WORK/$(basename "$OUTPUT").zsync" "$DIST/"
fi
echo "==> Ready: $OUTPUT"
