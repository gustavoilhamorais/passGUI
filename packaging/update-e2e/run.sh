#!/usr/bin/env bash
# End-to-end old-to-new AppImage update test (runs directly on a disposable Linux machine,
# without Docker):
#   ./packaging/update-e2e/run.sh          # build 0.4.1 + 0.4.2 + normal AppImage, then test
#   ./packaging/update-e2e/run.sh --clean  # remove temporary workdir and artifacts
#
# Isolation:
# - Never modifies the repository worktree.
# - Generates throwaway Ed25519 keys at runtime in a private directory, signs manifests, and
#   deletes all private keys before entering the test phase.
# - Uses isolated temporary HOME, XDG_*, GNUPGHOME, and PASSWORD_STORE_DIR.
# - Attempts network namespace isolation (`sudo unshare -n`, dropping back to the normal user)
#   and a small `exec` tmpfs for the disk-full test; prints a clear note when the container/host
#   kernel does not permit those operations.
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
WORK_DIR="${PASSGUI_UPDATE_E2E_DIR:-/tmp/passgui-update-e2e}"
PORT="${PASSGUI_UPDATE_E2E_PORT:-8765}"
APPIMAGE_CACHE="${APPIMAGE_TOOLS_CACHE:-$ROOT_DIR/target/appimage-tools}"

if [ "${1:-}" = "--clean" ]; then
  if mountpoint -q "$WORK_DIR/small-tmpfs" 2>/dev/null; then
    sudo umount "$WORK_DIR/small-tmpfs" || true
  fi
  rm -rf "$WORK_DIR"
  echo "==> Cleaned $WORK_DIR"
  exit 0
fi

for tool in cargo openssl python3 Xvfb dbus-run-session pass gpg sha256sum; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    echo "error: required tool not found: $tool" >&2
    exit 1
  fi
done

COMMIT="$(git -C "$ROOT_DIR" rev-parse HEAD 2>/dev/null || echo 0000000000000000000000000000000000000000)"

KEY_DIR=""
XVFB_PID=""
TMPFS_MOUNTED=0

cleanup() {
  if [ -n "$KEY_DIR" ] && [ -d "$KEY_DIR" ]; then
    rm -rf "$KEY_DIR"
  fi
  if [ -n "$XVFB_PID" ]; then
    kill "$XVFB_PID" 2>/dev/null || true
  fi
  if [ "$TMPFS_MOUNTED" = "1" ]; then
    sudo umount "$WORK_DIR/small-tmpfs" 2>/dev/null || true
  fi
}
trap cleanup EXIT

rm -rf "$WORK_DIR/assets" "$WORK_DIR/src-0.4.1" "$WORK_DIR/src-0.4.2" "$WORK_DIR/src-release" "$WORK_DIR/bin"
mkdir -p "$WORK_DIR/assets" "$WORK_DIR/bin" "$WORK_DIR/cargo-target" "$APPIMAGE_CACHE"

# ==============================================================================
# BUILD PHASE
# ==============================================================================
echo "==> [Build] Generating throwaway Ed25519 keys..."
if [ -d /dev/shm ] && [ -w /dev/shm ]; then
  KEY_DIR="$(mktemp -d /dev/shm/passgui-e2e-keys.XXXXXX)"
else
  KEY_DIR="$(mktemp -d "$WORK_DIR/keys.XXXXXX")"
fi
chmod 0700 "$KEY_DIR"

openssl genpkey -algorithm ED25519 -out "$KEY_DIR/main.pem" 2>/dev/null
openssl genpkey -algorithm ED25519 -out "$KEY_DIR/other.pem" 2>/dev/null
PUBKEY_HEX="$(openssl pkey -in "$KEY_DIR/main.pem" -pubout -outform DER 2>/dev/null | tail -c 32 | od -An -tx1 | tr -d ' \n')"
if [ "${#PUBKEY_HEX}" -ne 64 ]; then
  echo "error: failed to extract 32-byte Ed25519 public key hex" >&2
  exit 1
fi
echo "    Test public key (throwaway): ${PUBKEY_HEX:0:16}..."

copy_source() {
  local dest="$1"
  mkdir -p "$dest"
  rsync -a \
    --exclude='/.git' \
    --exclude='/target' \
    --exclude='/dist' \
    --exclude='/docs/plans' \
    "$ROOT_DIR/" "$dest/"
}

set_version() {
  local dir="$1"
  local ver="$2"
  python3 - "$dir" "$ver" <<'PY'
import pathlib, re, sys
root = pathlib.Path(sys.argv[1])
ver = sys.argv[2]
toml = root / "Cargo.toml"
text = toml.read_text()
text2, n = re.subn(r'^version = "[^"]+"', f'version = "{ver}"', text, count=1, flags=re.M)
assert n == 1, "failed to update Cargo.toml version"
toml.write_text(text2)
lock = root / "Cargo.lock"
if lock.exists():
    ltext = lock.read_text()
    ltext2, ln = re.subn(
        r'(\[\[package\]\]\nname = "passgui"\nversion = ")[^"]+(")',
        rf'\g<1>{ver}\g<2>',
        ltext,
        count=1,
    )
    assert ln == 1, "failed to update Cargo.lock passgui version"
    lock.write_text(ltext2)
PY
}

echo "==> [Build] Compiling update_e2e test binary (reusing workspace debug cache)..."
(
  cd "$ROOT_DIR"
  unset CARGO_TARGET_DIR
  TEST_BIN="$(
    PASSGUI_UPDATE_TEST_PUBKEY="$PUBKEY_HEX" \
    PASSGUI_UPDATE_TEST_URL="http://127.0.0.1:${PORT}/" \
    cargo test --locked --features update-test --test update_e2e --no-run --message-format=json \
      | python3 -c '
import json, sys
exe = ""
for line in sys.stdin:
    try:
        m = json.loads(line)
    except Exception:
        continue
    if m.get("reason") == "compiler-artifact" and m.get("target", {}).get("name") == "update_e2e" and m.get("executable"):
        exe = m["executable"]
if exe:
    print(exe)
'
  )"
  if [ -z "$TEST_BIN" ] || [ ! -x "$TEST_BIN" ]; then
    echo "error: failed to locate compiled update_e2e test binary" >&2
    exit 1
  fi
  cp "$TEST_BIN" "$WORK_DIR/bin/update_e2e"
)

export CARGO_TARGET_DIR="$WORK_DIR/cargo-target"
export APPIMAGE_TOOLS_CACHE="$APPIMAGE_CACHE"
export PASSGUI_COMMIT="$COMMIT"

echo "==> [Build] Building 0.4.1 update-test AppImage..."
copy_source "$WORK_DIR/src-0.4.1"
set_version "$WORK_DIR/src-0.4.1" "0.4.1"
PASSGUI_UPDATE_TEST_PUBKEY="$PUBKEY_HEX" \
PASSGUI_UPDATE_TEST_URL="http://127.0.0.1:${PORT}/" \
  "$WORK_DIR/src-0.4.1/packaging/build-appimage.sh" --update-test
cp "$WORK_DIR/src-0.4.1/target/update-test/passGUI-0.4.1-x86_64.AppImage" "$WORK_DIR/bin/passGUI-0.4.1-x86_64.AppImage"
rm -rf "$WORK_DIR/src-0.4.1"

echo "==> [Build] Building 0.4.2 update-test AppImage..."
copy_source "$WORK_DIR/src-0.4.2"
set_version "$WORK_DIR/src-0.4.2" "0.4.2"
PASSGUI_UPDATE_TEST_PUBKEY="$PUBKEY_HEX" \
PASSGUI_UPDATE_TEST_URL="http://127.0.0.1:${PORT}/" \
  "$WORK_DIR/src-0.4.2/packaging/build-appimage.sh" --update-test
cp "$WORK_DIR/src-0.4.2/target/update-test/passGUI-0.4.2-x86_64.AppImage" "$WORK_DIR/bin/passGUI-0.4.2-x86_64.AppImage"
rm -rf "$WORK_DIR/src-0.4.2"

echo "==> [Build] Building normal release AppImage for release-gate verification..."
copy_source "$WORK_DIR/src-release"
"$WORK_DIR/src-release/packaging/build-appimage.sh"
RELEASE_VER="$(awk -F'"' '/^version = / { print $2; exit }' "$WORK_DIR/src-release/Cargo.toml")"
cp "$WORK_DIR/src-release/dist/passGUI-${RELEASE_VER}-x86_64.AppImage" "$WORK_DIR/bin/passGUI-release.AppImage"
# Save uncompressed release passgui binary for byte scan before removing staging dir.
cp "$WORK_DIR/src-release/target/AppDir/usr/bin/passgui" "$WORK_DIR/bin/passgui-release.bin"
rm -rf "$WORK_DIR/src-release"

echo "==> [Build] Release-gate check on normal AppImage and control check on test AppImage..."
REL_INFO="$(APPIMAGE_EXTRACT_AND_RUN=1 PASSGUI_UPDATE_TEST_PUBKEY="$PUBKEY_HEX" PASSGUI_UPDATE_TEST_URL="http://127.0.0.1:${PORT}/" "$WORK_DIR/bin/passGUI-release.AppImage" --build-info)"
echo "    Normal AppImage --build-info: $REL_INFO"
python3 - "$REL_INFO" "$WORK_DIR/bin/passgui-release.bin" "$WORK_DIR/bin/passGUI-0.4.1-x86_64.AppImage" <<'PY'
import json, pathlib, subprocess, sys, tempfile

info = json.loads(sys.argv[1])
assert info["package"] == "appimage", f"expected appimage, got {info}"
assert info["test_updater"] is False, f"normal AppImage must have test_updater=false: {info}"

rel_bytes = pathlib.Path(sys.argv[2]).read_bytes()
for needle in [b"passgui-update-test-build", b"PASSGUI_UPDATE_TEST_PUBKEY", b"PASSGUI_UPDATE_TEST_URL"]:
    assert needle not in rel_bytes, f"normal release binary must not contain {needle!r}"

# Control check: extract the 0.4.1 test AppImage and confirm the marker IS present there.
with tempfile.TemporaryDirectory() as td:
    subprocess.run(
        [sys.argv[3], "--appimage-extract"],
        cwd=td,
        check=True,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    test_bin = (pathlib.Path(td) / "squashfs-root/usr/bin/passgui").read_bytes()
    assert b"passgui-update-test-build" in test_bin, "control failed: test AppImage missing marker"
print("    PASS: release AppImage clean; test AppImage contains control marker")
PY
rm -f "$WORK_DIR/bin/passgui-release.bin"

echo "==> [Build] Writing and signing test manifests with OpenSSL 3..."
IMG_041="$WORK_DIR/bin/passGUI-0.4.1-x86_64.AppImage"
IMG_042="$WORK_DIR/bin/passGUI-0.4.2-x86_64.AppImage"
python3 - "$WORK_DIR/assets" "$IMG_041" "$IMG_042" "$COMMIT" <<'PY'
import hashlib, json, pathlib, sys, time

assets = pathlib.Path(sys.argv[1])
img_041 = pathlib.Path(sys.argv[2])
img_042 = pathlib.Path(sys.argv[3])
commit = sys.argv[4]

def digest(p: pathlib.Path):
    b = p.read_bytes()
    return len(b), hashlib.sha256(b).hexdigest()

sz_041, sha_041 = digest(img_041)
sz_042, sha_042 = digest(img_042)
now = int(time.time())
expires_ok = now + 90 * 86400
expires_past = now - 60

def write_json(name, obj):
    (assets / name).write_text(json.dumps(obj, indent=2) + "\n")

valid_042 = {
    "schema": 1,
    "product": "passgui",
    "version": "0.4.2",
    "commit": commit,
    "expires": expires_ok,
    "artifacts": [{
        "kind": "appimage",
        "os": "linux",
        "arch": "x86_64",
        "file": "passGUI-0.4.2-x86_64.AppImage",
        "size": sz_042,
        "sha256": sha_042,
    }],
}
write_json("valid_042.json", valid_042)

valid_041 = {
    "schema": 1,
    "product": "passgui",
    "version": "0.4.1",
    "commit": commit,
    "expires": expires_ok,
    "artifacts": [{
        "kind": "appimage",
        "os": "linux",
        "arch": "x86_64",
        "file": "passGUI-0.4.1-x86_64.AppImage",
        "size": sz_041,
        "sha256": sha_041,
    }],
}
write_json("valid_041.json", valid_041)

expired = dict(valid_042, expires=expires_past)
write_json("expired.json", expired)

wrong_key = dict(valid_042)
write_json("wrong_key.json", wrong_key)

no_target = {
    "schema": 1,
    "product": "passgui",
    "version": "0.4.2",
    "commit": commit,
    "expires": expires_ok,
    "artifacts": [{
        "kind": "extension",
        "browser": "chromium",
        "file": "passgui-extension-chromium-0.4.2.zip",
        "size": 1024,
        "sha256": "a" * 64,
    }],
}
write_json("no_target.json", no_target)
PY

sign_manifest() {
  local key="$1"
  local file="$2"
  openssl pkeyutl -sign -rawin -inkey "$key" -in "$file" -out "${file}.sig"
}

sign_manifest "$KEY_DIR/main.pem" "$WORK_DIR/assets/valid_042.json"
sign_manifest "$KEY_DIR/main.pem" "$WORK_DIR/assets/valid_041.json"
sign_manifest "$KEY_DIR/main.pem" "$WORK_DIR/assets/expired.json"
sign_manifest "$KEY_DIR/main.pem" "$WORK_DIR/assets/no_target.json"
sign_manifest "$KEY_DIR/other.pem" "$WORK_DIR/assets/wrong_key.json"

# Create 1-byte tampered manifest and 1-byte tampered signature variants.
python3 - "$WORK_DIR/assets" <<'PY'
import pathlib, sys
assets = pathlib.Path(sys.argv[1])
mb = bytearray((assets / "valid_042.json").read_bytes())
mb[10] ^= 0x01
(assets / "bad_manifest_byte.json").write_bytes(mb)

sb = bytearray((assets / "valid_042.json.sig").read_bytes())
sb[0] ^= 0x01
(assets / "bad_sig_byte.json.sig").write_bytes(sb)
PY

echo "==> [Build] Deleting throwaway private keys and release build cache before test phase..."
rm -rf "$KEY_DIR" "$WORK_DIR/cargo-target"
KEY_DIR=""

# ==============================================================================
# TEST PHASE (no private keys exist)
# ==============================================================================
echo "==> [Test] Starting Xvfb..."
DISPLAY_NUM=":99"
Xvfb "$DISPLAY_NUM" -screen 0 1280x800x24 -nolisten tcp >/dev/null 2>&1 &
XVFB_PID=$!
sleep 0.5

# Attempt small exec tmpfs mount for the disk-full scenario (size = 0.4.1 + ~4 MiB < 2 * image).
SMALL_TMPFS=""
IMG_MB="$(( ($(stat -c %s "$IMG_041") / 1048576) + 4 ))"
mkdir -p "$WORK_DIR/small-tmpfs"
if sudo -n mount -t tmpfs -o "size=${IMG_MB}m,exec,uid=$(id -u),gid=$(id -g),mode=0755" tmpfs "$WORK_DIR/small-tmpfs" 2>/dev/null; then
  TMPFS_MOUNTED=1
  SMALL_TMPFS="$WORK_DIR/small-tmpfs"
  echo "==> [Test] Mounted ${IMG_MB} MiB exec tmpfs for disk-full scenario"
else
  if ! command -v prlimit >/dev/null 2>&1; then
    echo "error: mount -t tmpfs is not permitted and prlimit is not installed for the EFBIG fallback" >&2
    exit 1
  fi
  echo "==> [Test] NOTE: sudo mount -t tmpfs not permitted in this environment; will run write-failure (EFBIG via prlimit --fsize) scenario instead"
fi

run_test_cmd() {
  DISPLAY="$DISPLAY_NUM" \
  RUNE_CPU_FIRST=only \
  PASSGUI_E2E_APPIMAGE_041="$IMG_041" \
  PASSGUI_E2E_APPIMAGE_042="$IMG_042" \
  PASSGUI_E2E_ASSETS_DIR="$WORK_DIR/assets" \
  PASSGUI_E2E_PORT="$PORT" \
  PASSGUI_E2E_SMALL_TMPFS="$SMALL_TMPFS" \
  dbus-run-session -- "$WORK_DIR/bin/update_e2e" --ignored --nocapture --test-threads=1
}

if sudo -n unshare -n true 2>/dev/null; then
  echo "==> [Test] Running test phase in isolated network namespace (sudo unshare -n, dropping back to $(id -un))..."
  USER_NAME="$(id -un)"
  sudo -n unshare -n -- bash -euo pipefail -c "
    ip link set lo up 2>/dev/null || ifconfig lo up 2>/dev/null || true
    exec su -s /bin/bash '$USER_NAME' -c '
      DISPLAY=\"$DISPLAY_NUM\" \
      RUNE_CPU_FIRST=only \
      PASSGUI_E2E_APPIMAGE_041=\"$IMG_041\" \
      PASSGUI_E2E_APPIMAGE_042=\"$IMG_042\" \
      PASSGUI_E2E_ASSETS_DIR=\"$WORK_DIR/assets\" \
      PASSGUI_E2E_PORT=\"$PORT\" \
      PASSGUI_E2E_SMALL_TMPFS=\"$SMALL_TMPFS\" \
      dbus-run-session -- \"$WORK_DIR/bin/update_e2e\" --ignored --nocapture --test-threads=1
    '
  "
else
  echo "==> [Test] NOTE: sudo unshare -n is not permitted in this environment; running test phase without network namespace isolation"
  run_test_cmd
fi

echo "==> [Test] All old-to-new update E2E checks passed!"
