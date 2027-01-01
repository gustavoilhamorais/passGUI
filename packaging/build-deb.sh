#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
VERSION="$(awk -F'"' '/^version = / { print $2; exit }' "$ROOT_DIR/Cargo.toml")"
COMMIT="${PASSGUI_COMMIT:-$(git -C "$ROOT_DIR" rev-parse HEAD 2>/dev/null || true)}"
ARCH="$(dpkg --print-architecture)"
PKG_NAME="passgui"
STAGE_DIR="$ROOT_DIR/target/deb-stage/${PKG_NAME}_${VERSION}_${ARCH}"
DIST_DIR="$ROOT_DIR/dist"

echo "==> Building release binary (version $VERSION, arch $ARCH)..."
cd "$ROOT_DIR"
export PASSGUI_PACKAGE=deb
export PASSGUI_COMMIT="$COMMIT"
cargo build --locked --release

rm -rf "$STAGE_DIR"
mkdir -p \
  "$STAGE_DIR/DEBIAN" \
  "$STAGE_DIR/usr/bin" \
  "$STAGE_DIR/usr/share/applications" \
  "$STAGE_DIR/usr/share/metainfo" \
  "$STAGE_DIR/usr/share/icons/hicolor" \
  "$STAGE_DIR/usr/share/doc/$PKG_NAME" \
  "$DIST_DIR"

install -m 0755 "$ROOT_DIR/target/release/passgui" "$STAGE_DIR/usr/bin/passgui"
# What browsers start for passGUI's extension (README, "Browser extension").
install -m 0755 "$ROOT_DIR/target/release/passgui-native-host" "$STAGE_DIR/usr/bin/passgui-native-host"
"$ROOT_DIR/packaging/build-relay.sh" "$STAGE_DIR/usr/bin/passgui-native-relay"
install -m 0644 "$ROOT_DIR/packaging/passgui.desktop" "$STAGE_DIR/usr/share/applications/passgui.desktop"
install -m 0644 "$ROOT_DIR/packaging/passgui.metainfo.xml" "$STAGE_DIR/usr/share/metainfo/io.github.passgui.metainfo.xml"
install -m 0644 "$ROOT_DIR/LICENSE" "$STAGE_DIR/usr/share/doc/$PKG_NAME/copyright"

"$ROOT_DIR/target/release/passgui" --export-icons "$STAGE_DIR/usr/share/icons/hicolor"

INSTALLED_SIZE="$(du -sk "$STAGE_DIR/usr" | awk '{print $1}')"

cat > "$STAGE_DIR/DEBIAN/control" <<EOF
Package: ${PKG_NAME}
Version: ${VERSION}
Section: utils
Priority: optional
Architecture: ${ARCH}
Installed-Size: ${INSTALLED_SIZE}
Depends: pass, gnupg, libc6, libx11-6, libxkbcommon0, libwayland-client0, libdbus-1-3
Maintainer: passGUI Contributors <noreply@example.invalid>
Description: Ultra-lightweight native GUI for pass CLI password manager
 Native GPU-rendered Linux GUI for the standard unix pass password store,
 built in Rust with Rune. Features structured vault inspection, live TOTP
 codes, password and passphrase generation, secret clipboard auto-clear,
 git sync, and background operation with a topbar tray icon.
EOF

desktop-file-validate "$STAGE_DIR/usr/share/applications/passgui.desktop"

OUT_DEB="$DIST_DIR/${PKG_NAME}_${VERSION}_${ARCH}.deb"
dpkg-deb --build --root-owner-group "$STAGE_DIR" "$OUT_DEB"
echo "==> Built $OUT_DEB"
dpkg-deb --info "$OUT_DEB"
