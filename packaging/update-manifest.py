#!/usr/bin/env python3
"""Generates dist/update.json for a signed passGUI release (standard library only).

Checks performed before writing dist/update.json:
- src/update/trust.rs sets a production RELEASE_KEY (not None).
- The Git worktree is clean and HEAD is tagged v<Cargo.toml version>.
- Every packaged AppImage and .deb in dist/ reports matching version, commit, package,
  update_key fingerprint, and test_updater=false via --build-info, and contains no test-updater
  marker or test env var names in its binary bytes.
- macOS DMGs are excluded by default until tested on real Mac hardware (--include-untested-macos
  opts in explicitly).

This script NEVER reads or touches any private key. Sign dist/update.json on the offline
signing machine with OpenSSL 3, then run `passgui --verify-release dist`.
"""

import argparse
import hashlib
import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile
import time

TEST_NEEDLES = (
    b"passgui-update-test-build",
    b"PASSGUI_UPDATE_TEST_PUBKEY",
    b"PASSGUI_UPDATE_TEST_URL",
)
EXPIRY_DAYS = 90


def die(msg: str) -> None:
    print(f"error: {msg}", file=sys.stderr)
    sys.exit(1)


def read_cargo_version(root: pathlib.Path) -> str:
    text = (root / "Cargo.toml").read_text(encoding="utf-8")
    m = re.search(r'^version\s*=\s*"([^"]+)"', text, flags=re.M)
    if not m:
        die("could not read version from Cargo.toml")
    ver = m.group(1)
    if not re.fullmatch(r"(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)", ver):
        die(f"Cargo.toml version {ver!r} is not strict MAJOR.MINOR.PATCH")
    return ver


def read_release_key_fingerprint(root: pathlib.Path) -> str:
    trust_rs = (root / "src/update/trust.rs").read_text(encoding="utf-8")
    m = re.search(
        r"pub\s+const\s+RELEASE_KEY\s*:\s*Option<\[u8;\s*32\]>\s*=\s*(.*?);",
        trust_rs,
        flags=re.S,
    )
    if not m:
        die("could not find RELEASE_KEY in src/update/trust.rs")
    rhs = m.group(1).strip()
    if rhs == "None":
        die(
            "RELEASE_KEY is None in src/update/trust.rs; refusing to generate a release "
            "manifest without a production Ed25519 public key"
        )
    # Parse 32 byte literals inside Some([ ... ])
    nums = re.findall(r"0x[0-9a-fA-F]+|\b[0-9]+\b", rhs)
    if len(nums) != 32:
        die(f"expected 32 bytes in RELEASE_KEY, found {len(nums)}")
    key_bytes = bytes(int(n, 0) for n in nums)
    return hashlib.sha256(key_bytes).hexdigest()[:16]


def check_git_state(root: pathlib.Path, version: str) -> str:
    status = subprocess.run(
        ["git", "-C", str(root), "status", "--porcelain"],
        capture_output=True,
        text=True,
        check=True,
    )
    if status.stdout.strip():
        die("git working tree is dirty; commit or clean changes before creating a release manifest")

    commit = subprocess.run(
        ["git", "-C", str(root), "rev-parse", "HEAD"],
        capture_output=True,
        text=True,
        check=True,
    ).stdout.strip()
    if not re.fullmatch(r"[0-9a-f]{40}", commit):
        die(f"unexpected HEAD commit hash: {commit!r}")

    expected_tag = f"v{version}"
    tags = subprocess.run(
        ["git", "-C", str(root), "tag", "--points-at", "HEAD"],
        capture_output=True,
        text=True,
        check=True,
    ).stdout.splitlines()
    if expected_tag not in [t.strip() for t in tags]:
        die(f"HEAD ({commit[:12]}) is not tagged {expected_tag!r} (found tags: {tags})")

    return commit


def sha256_and_size(path: pathlib.Path) -> tuple[int, str]:
    h = hashlib.sha256()
    size = 0
    with path.open("rb") as f:
        while chunk := f.read(65536):
            size += len(chunk)
            h.update(chunk)
    return size, h.hexdigest()


def scan_binary_for_test_markers(bin_path: pathlib.Path) -> None:
    data = bin_path.read_bytes()
    for needle in TEST_NEEDLES:
        if needle in data:
            die(f"binary {bin_path} contains forbidden test-updater marker {needle!r}")


def check_build_info(
    exe: pathlib.Path,
    expected_version: str,
    expected_commit: str,
    expected_package: str,
    expected_arch: str,
    expected_key_fp: str,
    extra_env: dict[str, str] | None = None,
) -> None:
    env = os.environ.copy()
    env.pop("PASSGUI_UPDATE_TEST_PUBKEY", None)
    env.pop("PASSGUI_UPDATE_TEST_URL", None)
    if extra_env:
        env.update(extra_env)
    proc = subprocess.run(
        [str(exe), "--build-info"],
        capture_output=True,
        text=True,
        env=env,
    )
    if proc.returncode != 0:
        die(f"{exe} --build-info failed (exit {proc.returncode}): {proc.stderr.strip()}")
    try:
        info = json.loads(proc.stdout)
    except json.JSONDecodeError as e:
        die(f"{exe} --build-info returned invalid JSON: {e}")

    if info.get("test_updater") is not False:
        die(f"{exe} has test_updater={info.get('test_updater')!r}; refusing test build")
    if info.get("version") != expected_version:
        die(f"{exe} version {info.get('version')!r} != {expected_version!r}")
    if info.get("commit") != expected_commit:
        die(f"{exe} commit {info.get('commit')!r} != {expected_commit!r}")
    if info.get("package") != expected_package:
        die(f"{exe} package {info.get('package')!r} != {expected_package!r}")
    if info.get("arch") != expected_arch:
        die(f"{exe} arch {info.get('arch')!r} != {expected_arch!r}")
    if info.get("update_key") != expected_key_fp:
        die(
            f"{exe} update_key {info.get('update_key')!r} != expected {expected_key_fp!r}"
        )


def verify_appimage(
    path: pathlib.Path,
    version: str,
    commit: str,
    arch: str,
    key_fp: str,
) -> None:
    check_build_info(
        path,
        version,
        commit,
        "appimage",
        arch,
        key_fp,
        extra_env={"APPIMAGE_EXTRACT_AND_RUN": "1"},
    )
    with tempfile.TemporaryDirectory() as td:
        subprocess.run(
            [str(path), "--appimage-extract"],
            cwd=td,
            check=True,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        extracted_bin = pathlib.Path(td) / "squashfs-root/usr/bin/passgui"
        if not extracted_bin.is_file():
            die(f"extracted AppImage {path.name} missing usr/bin/passgui")
        scan_binary_for_test_markers(extracted_bin)


def verify_deb(
    path: pathlib.Path,
    version: str,
    commit: str,
    arch: str,
    key_fp: str,
) -> None:
    with tempfile.TemporaryDirectory() as td:
        subprocess.run(
            ["dpkg-deb", "-x", str(path), td],
            check=True,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        extracted_bin = pathlib.Path(td) / "usr/bin/passgui"
        if not extracted_bin.is_file():
            die(f"extracted .deb {path.name} missing usr/bin/passgui")
        scan_binary_for_test_markers(extracted_bin)
        check_build_info(extracted_bin, version, commit, "deb", arch, key_fp)


def main() -> None:
    parser = argparse.ArgumentParser(description="Generate dist/update.json for a passGUI release")
    parser.add_argument(
        "--root",
        type=pathlib.Path,
        default=pathlib.Path(__file__).resolve().parent.parent,
        help="Repository root directory",
    )
    parser.add_argument(
        "--dist",
        type=pathlib.Path,
        default=None,
        help="Directory containing built release artifacts (default: <root>/dist)",
    )
    parser.add_argument(
        "--include-untested-macos",
        action="store_true",
        help="Include macOS .dmg artifacts (disabled by default until verified on Mac hardware)",
    )
    args = parser.parse_args()

    root = args.root.resolve()
    dist = (args.dist or (root / "dist")).resolve()
    if not dist.is_dir():
        die(f"dist directory does not exist: {dist}")

    version = read_cargo_version(root)
    key_fp = read_release_key_fingerprint(root)
    commit = check_git_state(root, version)

    artifacts: list[dict] = []

    # AppImages: passGUI-<version>-<arch>.AppImage
    for arch in ("x86_64", "aarch64"):
        p = dist / f"passGUI-{version}-{arch}.AppImage"
        if p.is_file():
            verify_appimage(p, version, commit, arch, key_fp)
            size, digest = sha256_and_size(p)
            artifacts.append(
                {
                    "kind": "appimage",
                    "os": "linux",
                    "arch": arch,
                    "file": p.name,
                    "size": size,
                    "sha256": digest,
                }
            )

    # Debian packages: passgui_<version>_<dpkg_arch>.deb
    for arch, dpkg_arch in (("x86_64", "amd64"), ("aarch64", "arm64")):
        p = dist / f"passgui_{version}_{dpkg_arch}.deb"
        if p.is_file():
            verify_deb(p, version, commit, arch, key_fp)
            size, digest = sha256_and_size(p)
            artifacts.append(
                {
                    "kind": "deb",
                    "os": "linux",
                    "arch": arch,
                    "file": p.name,
                    "size": size,
                    "sha256": digest,
                }
            )

    # macOS DMGs: kept out by default until tested on a real Mac
    for dmg in sorted(dist.glob(f"passGUI-{version}-*.dmg")):
        if not args.include_untested_macos:
            print(
                f"note: omitting {dmg.name} (macOS updater is untested on Mac hardware; "
                "pass --include-untested-macos after verifying on a Mac)",
                file=sys.stderr,
            )
            continue
        m = re.fullmatch(rf"passGUI-{re.escape(version)}-(arm64|x86_64|universal)\.dmg", dmg.name)
        if not m:
            die(f"unexpected DMG filename: {dmg.name}")
        dmg_arch = "aarch64" if m.group(1) == "arm64" else m.group(1)
        size, digest = sha256_and_size(dmg)
        artifacts.append(
            {
                "kind": "dmg",
                "os": "macos",
                "arch": dmg_arch,
                "file": dmg.name,
                "size": size,
                "sha256": digest,
            }
        )

    # Browser extensions: passgui-extension-<browser>-<version>.zip
    for browser in ("chromium", "firefox"):
        p = dist / f"passgui-extension-{browser}-{version}.zip"
        if p.is_file():
            size, digest = sha256_and_size(p)
            artifacts.append(
                {
                    "kind": "extension",
                    "browser": browser,
                    "file": p.name,
                    "size": size,
                    "sha256": digest,
                }
            )

    if not artifacts:
        die(f"no release artifacts for version {version} found in {dist}")

    manifest = {
        "schema": 1,
        "product": "passgui",
        "version": version,
        "commit": commit,
        "expires": int(time.time()) + EXPIRY_DAYS * 86400,
        "artifacts": artifacts,
    }
    out = dist / "update.json"
    out.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    print(f"Wrote {out} ({len(artifacts)} artifact(s), key {key_fp}).")
    print("Next steps:")
    print(
        f"  1. Copy {out} to your offline signing machine and sign it with OpenSSL 3:\n"
        f"     openssl pkeyutl -sign -rawin -inkey <release-key.pem> -in update.json -out update.json.sig"
    )
    print(f"  2. Copy update.json.sig back to {dist}/ and verify:")
    print(f"     passgui --verify-release {dist}")


if __name__ == "__main__":
    main()
