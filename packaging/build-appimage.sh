#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
VERSION="$(awk -F'"' '/^version = / { print $2; exit }' "$ROOT_DIR/Cargo.toml")"
COMMIT="${PASSGUI_COMMIT:-$(git -C "$ROOT_DIR" rev-parse HEAD 2>/dev/null || true)}"

UPDATE_TEST=0
for arg in "$@"; do
  case "$arg" in
    --update-test)
      UPDATE_TEST=1
      ;;
    *)
      echo "usage: $0 [--update-test]" >&2
      exit 2
      ;;
  esac
done

CACHE_DIR="${APPIMAGE_TOOLS_CACHE:-$ROOT_DIR/target/appimage-tools}"
TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT_DIR/target}"
TOOLS_SHA256="$ROOT_DIR/packaging/appimage-tools.sha256"

if [ "$UPDATE_TEST" = "1" ]; then
  if [ -z "${PASSGUI_UPDATE_TEST_PUBKEY:-}" ] || [ -z "${PASSGUI_UPDATE_TEST_URL:-}" ]; then
    echo "error: --update-test requires PASSGUI_UPDATE_TEST_PUBKEY and PASSGUI_UPDATE_TEST_URL" >&2
    exit 2
  fi
  APPDIR="$ROOT_DIR/target/AppDir-update-test"
  OUT_DIR="$ROOT_DIR/target/update-test"
  CARGO_ARGS=(--locked --release --features update-test)
else
  unset PASSGUI_UPDATE_TEST_PUBKEY PASSGUI_UPDATE_TEST_URL
  APPDIR="$ROOT_DIR/target/AppDir"
  OUT_DIR="$ROOT_DIR/dist"
  CARGO_ARGS=(--locked --release)
fi
OUT_APPIMAGE="$OUT_DIR/passGUI-${VERSION}-x86_64.AppImage"

APPIMAGETOOL_NAME="appimagetool-x86_64.AppImage"
APPIMAGETOOL_URL="https://github.com/AppImage/appimagetool/releases/download/1.9.1/${APPIMAGETOOL_NAME}"
RUNTIME_NAME="runtime-x86_64"
RUNTIME_URL="https://github.com/AppImage/type2-runtime/releases/download/20251108/${RUNTIME_NAME}"

expected_sha256() {
  local name="$1"
  local hash
  hash="$(awk -v f="$name" '$2 == f { print $1; exit }' "$TOOLS_SHA256")"
  if [ -z "$hash" ]; then
    echo "error: no pinned SHA-256 for $name in $TOOLS_SHA256" >&2
    exit 1
  fi
  printf '%s' "$hash"
}

verify_sha256() {
  local file="$1"
  local expected="$2"
  local actual
  actual="$(sha256sum "$file" | awk '{print $1}')"
  if [ "$actual" != "$expected" ]; then
    echo "error: SHA-256 mismatch for $file" >&2
    echo "  expected: $expected" >&2
    echo "  actual:   $actual" >&2
    return 1
  fi
}

ensure_tool() {
  local name="$1"
  local url="$2"
  local mode="$3"
  local expected
  expected="$(expected_sha256 "$name")"
  local dest="$CACHE_DIR/$name"

  mkdir -p "$CACHE_DIR"
  if [ -e "$dest" ]; then
    verify_sha256 "$dest" "$expected"
    chmod "$mode" "$dest"
    return 0
  fi

  echo "==> Downloading $name..."
  local tmp
  tmp="$(mktemp "$CACHE_DIR/.${name}.XXXXXX")"
  if ! curl -fsSL -o "$tmp" "$url"; then
    rm -f "$tmp"
    echo "error: failed to download $url" >&2
    exit 1
  fi
  if ! verify_sha256 "$tmp" "$expected"; then
    rm -f "$tmp"
    exit 1
  fi
  chmod "$mode" "$tmp"
  mv -f "$tmp" "$dest"
}

# Verify (or fetch and verify) the pinned AppImage tools before running anything.
ensure_tool "$APPIMAGETOOL_NAME" "$APPIMAGETOOL_URL" 0755
ensure_tool "$RUNTIME_NAME" "$RUNTIME_URL" 0644
APPIMAGETOOL="$CACHE_DIR/$APPIMAGETOOL_NAME"
RUNTIME="$CACHE_DIR/$RUNTIME_NAME"

echo "==> Building release binary (version $VERSION)..."
cd "$ROOT_DIR"
export PASSGUI_PACKAGE=appimage
export PASSGUI_COMMIT="$COMMIT"
cargo build "${CARGO_ARGS[@]}"

rm -rf "$APPDIR"
mkdir -p \
  "$APPDIR/usr/bin" \
  "$APPDIR/usr/share/applications" \
  "$APPDIR/usr/share/metainfo" \
  "$APPDIR/usr/share/icons/hicolor" \
  "$OUT_DIR"

install -m 0755 "$TARGET_DIR/release/passgui" "$APPDIR/usr/bin/passgui"
# Copied out of the AppImage when browser integration is installed (README, "Browser extension").
install -m 0755 "$TARGET_DIR/release/passgui-native-host" "$APPDIR/usr/bin/passgui-native-host"
"$ROOT_DIR/packaging/build-relay.sh" "$APPDIR/usr/bin/passgui-native-relay"
install -m 0644 "$ROOT_DIR/packaging/passgui.desktop" "$APPDIR/passgui.desktop"
install -m 0644 "$ROOT_DIR/packaging/passgui.desktop" "$APPDIR/usr/share/applications/passgui.desktop"
install -m 0644 "$ROOT_DIR/packaging/passgui.metainfo.xml" "$APPDIR/usr/share/metainfo/io.github.passgui.metainfo.xml"
install -m 0644 "$ROOT_DIR/assets/icons/passgui.svg" "$APPDIR/passgui.svg"
install -m 0644 "$ROOT_DIR/assets/icons/passgui.svg" "$APPDIR/.DirIcon"

"$TARGET_DIR/release/passgui" --export-icons "$APPDIR/usr/share/icons/hicolor"

cat > "$APPDIR/AppRun" <<'EOF'
#!/usr/bin/env sh
HERE="$(dirname "$(readlink -f "$0")")"
exec "$HERE/usr/bin/passgui" "$@"
EOF
chmod +x "$APPDIR/AppRun"

# Re-check the pinned digests right before executing appimagetool.
(cd "$CACHE_DIR" && sha256sum -c "$TOOLS_SHA256" >/dev/null)

ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 "$APPIMAGETOOL" --runtime-file "$RUNTIME" "$APPDIR" "$OUT_APPIMAGE"
chmod +x "$OUT_APPIMAGE"
echo "==> Built $OUT_APPIMAGE"
ls -lh "$OUT_APPIMAGE"
