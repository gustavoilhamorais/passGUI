#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
VERSION="$(awk -F'"' '/^version = / { print $2; exit }' "$ROOT_DIR/Cargo.toml")"
APPDIR="$ROOT_DIR/target/AppDir"
DIST_DIR="$ROOT_DIR/dist"
CACHE_DIR="$ROOT_DIR/target/appimage-tools"
OUT_APPIMAGE="$DIST_DIR/passGUI-${VERSION}-x86_64.AppImage"

echo "==> Building release binary (version $VERSION)..."
cd "$ROOT_DIR"
cargo build --release

MUSL_TARGET="$(uname -m)-unknown-linux-musl"
echo "==> Building static musl passgui-native-relay ($MUSL_TARGET)..."
RUSTFLAGS="-C target-feature=+crt-static" \
  cargo build --release -p passgui-native-relay --target "$MUSL_TARGET"

rm -rf "$APPDIR"
mkdir -p \
  "$APPDIR/usr/bin" \
  "$APPDIR/usr/share/applications" \
  "$APPDIR/usr/share/metainfo" \
  "$APPDIR/usr/share/icons/hicolor" \
  "$DIST_DIR" \
  "$CACHE_DIR"

install -m 0755 "$ROOT_DIR/target/release/passgui" "$APPDIR/usr/bin/passgui"
# Copied out of the AppImage when browser integration is installed (README, "Browser extension").
install -m 0755 "$ROOT_DIR/target/release/passgui-native-host" "$APPDIR/usr/bin/passgui-native-host"
install -m 0755 "$ROOT_DIR/target/$MUSL_TARGET/release/passgui-native-relay" "$APPDIR/usr/bin/passgui-native-relay"
install -m 0644 "$ROOT_DIR/packaging/passgui.desktop" "$APPDIR/passgui.desktop"
install -m 0644 "$ROOT_DIR/packaging/passgui.desktop" "$APPDIR/usr/share/applications/passgui.desktop"
install -m 0644 "$ROOT_DIR/packaging/passgui.metainfo.xml" "$APPDIR/usr/share/metainfo/io.github.passgui.metainfo.xml"
install -m 0644 "$ROOT_DIR/assets/icons/passgui.svg" "$APPDIR/passgui.svg"
install -m 0644 "$ROOT_DIR/assets/icons/passgui.svg" "$APPDIR/.DirIcon"

"$ROOT_DIR/target/release/passgui" --export-icons "$APPDIR/usr/share/icons/hicolor"

cat > "$APPDIR/AppRun" <<'EOF'
#!/usr/bin/env sh
HERE="$(dirname "$(readlink -f "$0")")"
exec "$HERE/usr/bin/passgui" "$@"
EOF
chmod +x "$APPDIR/AppRun"

if command -v appimagetool >/dev/null 2>&1; then
  APPIMAGETOOL="appimagetool"
else
  APPIMAGETOOL="$CACHE_DIR/appimagetool-x86_64.AppImage"
  if [ ! -x "$APPIMAGETOOL" ]; then
    echo "==> Downloading appimagetool..."
    curl -fsSL -o "$APPIMAGETOOL" \
      "https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage"
    chmod +x "$APPIMAGETOOL"
  fi
fi

ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 "$APPIMAGETOOL" "$APPDIR" "$OUT_APPIMAGE"
chmod +x "$OUT_APPIMAGE"
echo "==> Built $OUT_APPIMAGE"
ls -lh "$OUT_APPIMAGE"
