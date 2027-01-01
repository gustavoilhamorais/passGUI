#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
MUSL_TARGET="${MUSL_TARGET:-$(uname -m)-unknown-linux-musl}"

if command -v rustup >/dev/null 2>&1; then
  rustup target add "$MUSL_TARGET" >/dev/null
fi

echo "==> Building static musl passgui-native-relay ($MUSL_TARGET)..." >&2
cd "$ROOT_DIR"
cargo build --locked --release -p passgui-native-relay --target "$MUSL_TARGET" >&2

TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT_DIR/target}"
BIN="$TARGET_DIR/$MUSL_TARGET/release/passgui-native-relay"
if [ "${1:-}" != "" ]; then
  install -m 0755 "$BIN" "$1"
else
  echo "$BIN"
fi
