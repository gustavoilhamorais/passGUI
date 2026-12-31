#!/usr/bin/env bash
# Builds dist/passGUI.app (a self-contained macOS app bundle) and dist/passGUI-<version>-<arch>.dmg.
#
#   ./packaging/build-macos-app.sh              # native architecture
#   UNIVERSAL=1 ./packaging/build-macos-app.sh  # arm64 + x86_64 universal binary
#   SIGN_IDENTITY="Developer ID Application: ..." ./packaging/build-macos-app.sh
#
# Without SIGN_IDENTITY the bundle is ad-hoc signed: it runs on the machine that built it,
# and on other Macs after right-click > Open (Gatekeeper) since it is not notarized.
set -euo pipefail

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "build-macos-app.sh must run on macOS" >&2
  exit 1
fi

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
VERSION="$(awk -F'"' '/^version = / { print $2; exit }' "$ROOT_DIR/Cargo.toml")"
COMMIT="${PASSGUI_COMMIT:-$(git -C "$ROOT_DIR" rev-parse HEAD 2>/dev/null || true)}"
APP_NAME="passGUI"
BUNDLE_ID="io.github.passgui"
DIST_DIR="$ROOT_DIR/dist"
STAGE_DIR="$ROOT_DIR/target/macos-stage"
APP_DIR="$DIST_DIR/$APP_NAME.app"
SIGN_IDENTITY="${SIGN_IDENTITY:--}"
MIN_MACOS="11.0"

cd "$ROOT_DIR"
export MACOSX_DEPLOYMENT_TARGET="$MIN_MACOS"
export PASSGUI_PACKAGE=dmg
export PASSGUI_COMMIT="$COMMIT"

if [[ "${UNIVERSAL:-0}" == "1" ]]; then
  ARCH="universal"
  TARGETS=(aarch64-apple-darwin x86_64-apple-darwin)
  for t in "${TARGETS[@]}"; do
    rustup target add "$t" >/dev/null
    echo "==> Building release binary for $t (version $VERSION)..."
    cargo build --locked --release --target "$t"
  done
  BIN_DIR="$ROOT_DIR/target/universal"
  mkdir -p "$BIN_DIR"
  for b in passgui passgui-pinentry passgui-native-host; do
    lipo -create -output "$BIN_DIR/$b" \
      "$ROOT_DIR/target/aarch64-apple-darwin/release/$b" \
      "$ROOT_DIR/target/x86_64-apple-darwin/release/$b"
  done
else
  ARCH="$(uname -m)"
  echo "==> Building release binary ($ARCH, version $VERSION)..."
  cargo build --locked --release
  BIN_DIR="$ROOT_DIR/target/release"
fi
BIN="$BIN_DIR/passgui"

rm -rf "$STAGE_DIR" "$APP_DIR"
mkdir -p "$STAGE_DIR" "$DIST_DIR" "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources"

echo "==> Rendering app icon..."
"$BIN" --export-iconset "$STAGE_DIR/passgui.iconset"
iconutil -c icns -o "$APP_DIR/Contents/Resources/passgui.icns" "$STAGE_DIR/passgui.iconset"

install -m 0755 "$BIN" "$APP_DIR/Contents/MacOS/passgui"
# gpg-agent's Touch ID pinentry (README, "Touch ID").
install -m 0755 "$BIN_DIR/passgui-pinentry" "$APP_DIR/Contents/MacOS/passgui-pinentry"
# What browsers start for passGUI's extension (README, "Browser extension").
install -m 0755 "$BIN_DIR/passgui-native-host" "$APP_DIR/Contents/MacOS/passgui-native-host"
install -m 0644 "$ROOT_DIR/LICENSE" "$APP_DIR/Contents/Resources/LICENSE"

cat > "$APP_DIR/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleDisplayName</key><string>${APP_NAME}</string>
  <key>CFBundleExecutable</key><string>passgui</string>
  <key>CFBundleIconFile</key><string>passgui</string>
  <key>CFBundleIdentifier</key><string>${BUNDLE_ID}</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>${APP_NAME}</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundleVersion</key><string>${VERSION}</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.utilities</string>
  <key>LSMinimumSystemVersion</key><string>${MIN_MACOS}</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
  <key>NSHumanReadableCopyright</key><string>Released into the public domain (The Unlicense).</string>
</dict>
</plist>
EOF
plutil -lint "$APP_DIR/Contents/Info.plist" >/dev/null

echo "==> Signing ($([[ "$SIGN_IDENTITY" == "-" ]] && echo ad-hoc || echo "$SIGN_IDENTITY"))..."
SIGN_ARGS=(--force --sign "$SIGN_IDENTITY")
if [[ "$SIGN_IDENTITY" != "-" ]]; then
  SIGN_ARGS+=(--options runtime --timestamp)
fi
codesign "${SIGN_ARGS[@]}" "$APP_DIR/Contents/MacOS/passgui-pinentry"
codesign "${SIGN_ARGS[@]}" "$APP_DIR/Contents/MacOS/passgui-native-host"
codesign "${SIGN_ARGS[@]}" "$APP_DIR"
codesign --verify --strict "$APP_DIR"

echo "==> Building disk image..."
DMG_SRC="$STAGE_DIR/dmg"
mkdir -p "$DMG_SRC"
cp -R "$APP_DIR" "$DMG_SRC/"
ln -s /Applications "$DMG_SRC/Applications"
OUT_DMG="$DIST_DIR/${APP_NAME}-${VERSION}-${ARCH}.dmg"
rm -f "$OUT_DMG"
hdiutil create -quiet -volname "$APP_NAME" -srcfolder "$DMG_SRC" -ov -format UDZO "$OUT_DMG"

echo "==> Built $APP_DIR"
echo "==> Built $OUT_DMG"
