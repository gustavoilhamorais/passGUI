#!/usr/bin/env bash
# Builds passGUI's browser extension for Chromium-based browsers and Firefox:
#   dist/passgui-extension-chromium/        load unpacked (chrome://extensions, Developer mode)
#   dist/passgui-extension-firefox/         about:debugging → Load Temporary Add-on → manifest.json
#   dist/passgui-extension-<browser>-<version>.zip
# The icons are rendered by passGUI itself (PASSGUI=/path/to/passgui, or target/release/passgui,
# built if missing).
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
VERSION="$(awk -F'"' '/^version = / { print $2; exit }' "$ROOT_DIR/Cargo.toml")"
DIST_DIR="$ROOT_DIR/dist"
SRC="$ROOT_DIR/extension"
PASSGUI="${PASSGUI:-$ROOT_DIR/target/release/passgui}"

if [ ! -x "$PASSGUI" ]; then
  echo "==> Building passgui to render the icons..."
  (cd "$ROOT_DIR" && cargo build --locked --release --bin passgui)
fi

ICONS="$(mktemp -d)"
trap 'rm -rf "$ICONS"' EXIT
"$PASSGUI" --export-icons "$ICONS"

zip_dir() { # <dir> <zip>
  rm -f "$2"
  if command -v zip >/dev/null 2>&1; then
    (cd "$1" && zip -qr -X "$2" .)
  else
    (cd "$1" && python3 -m zipfile -c "$2" ./*)
  fi
}

mkdir -p "$DIST_DIR"
for browser in chromium firefox; do
  out="$DIST_DIR/passgui-extension-$browser"
  rm -rf "$out"
  mkdir -p "$out/icons"
  cp "$SRC/background.js" "$out/"
  cp -R "$SRC/content" "$SRC/popup" "$out/"
  sed "s/\"version\": \"[^\"]*\"/\"version\": \"$VERSION\"/" "$SRC/manifest.$browser.json" >"$out/manifest.json"
  for size in 32 64 128; do
    cp "$ICONS/${size}x${size}/apps/passgui.png" "$out/icons/passgui-$size.png"
  done
  cp "$ROOT_DIR/assets/icons/passgui.svg" "$out/icons/passgui.svg"
  zip_dir "$out" "$DIST_DIR/passgui-extension-$browser-$VERSION.zip"
  echo "==> Built $out"
done
