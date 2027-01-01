# Releasing passGUI with signed updates

passGUI verifies updates with a single dedicated Ed25519 public key pinned in `src/update/trust.rs` (`RELEASE_KEY`). The private key never enters Git, CI, build machines, or GitHub Releases.

## 1. One-time keypair setup (offline)

Generate the dedicated release keypair on an offline machine and store the encrypted private key on encrypted offline media (with its passphrase in your password manager):

```bash
# Offline machine (OpenSSL 3):
openssl genpkey -algorithm ED25519 -aes-256-cbc -out passgui-release-key.pem
chmod 0400 passgui-release-key.pem

# Extract the 32-byte raw public key (SPKI DER is 44 bytes: 12-byte header + 32-byte key):
openssl pkey -in passgui-release-key.pem -pubout -outform DER \
  | tail -c 32 \
  | od -An -tx1 -v \
  | awk '{for (i=1; i<=NF; i++) printf "0x%s, ", $i} END {print ""}'
```

Commit **only** the 32-byte public key into `RELEASE_KEY` in `src/update/trust.rs`, and verify `cargo test --locked --lib update::trust::` passes (which checks that `RELEASE_KEY` decodes and is not weak).

## 2. Build and tag the release

1. Bump `version` in `Cargo.toml` (strict `MAJOR.MINOR.PATCH`), update `Cargo.lock`, commit, and tag `HEAD` with `v<version>`:
   ```bash
   git tag -a v0.4.1 -m "v0.4.1"
   ```
2. Build packages from a clean working tree using the pinned scripts:
   ```bash
   ./packaging/build-appimage.sh
   ./packaging/build-deb.sh
   ./packaging/build-extension.sh
   ```
   `build-appimage.sh` verifies both `appimagetool` (`1.9.1`) and the Type 2 runtime (`20251108`) against `packaging/appimage-tools.sha256` on every run and passes `--runtime-file`.

   > **macOS:** Keep `.dmg` files out of `update.json` until someone tests the full macOS flow on real Mac hardware (build, update, relaunch, Gatekeeper quarantine prompt, and Touch ID via the new `passgui-pinentry`).

3. Generate `dist/update.json` (never touches any private key):
   ```bash
   ./packaging/update-manifest.py
   ```
   This verifies a clean Git tree, matching `v<version>` tag on `HEAD`, non-null `RELEASE_KEY`, matching `--build-info` on every binary, and absence of any test-updater markers.

## 3. Sign offline and verify

Transfer `dist/update.json` to the offline machine and sign the exact raw bytes with OpenSSL 3:

```bash
openssl pkeyutl -sign -rawin -inkey passgui-release-key.pem \
  -in update.json -out update.json.sig
```

Transfer `update.json.sig` back into `dist/` and verify the entire release directory with passGUI's own verification code:

```bash
./target/release/passgui --verify-release dist
```

## 4. Publish atomically

1. Create a **draft** GitHub Release for tag `v<version>`.
2. Upload **all** artifacts (`update.json`, `update.json.sig`, AppImage, `.deb`, extension ZIPs).
3. Publish the release in a single step so `releases/latest/download/update.json` never points to a half-uploaded release.

## 5. Manifest renewal (every 90 days)

Manifests expire 90 days after creation (`expires` in Unix seconds). Before expiry, regenerate `update.json` for the latest released version with a fresh `expires`, sign it offline, verify with `--verify-release`, and replace `update.json` and `update.json.sig` on the release. Clients accept a renewed manifest for the same version (their anti-replay floor only refuses strictly older versions).

## 6. Lost or compromised release key

If the private key is lost or suspected compromised:

1. Generate a brand-new offline Ed25519 keypair.
2. Replace `RELEASE_KEY` in `src/update/trust.rs` with the new public key and publish a security notice.
3. Users must perform one independently verified manual install of the new release, because installed versions reject manifests signed by any key other than their pinned `RELEASE_KEY`.

## 7. Manual checks before the first signed release

Before publishing the first release with `RELEASE_KEY` enabled, verify by hand in a disposable VM:

- A FUSE-mounted AppImage update (in addition to the `APPIMAGE_EXTRACT_AND_RUN=1` automated E2E test).
- Updating with a real desktop system tray active (closing to tray must not install).
- Running `sudo apt install <path>` on the verified `.deb` offered by passGUI.
- Reloading the verified Chromium and Firefox extension ZIPs in real browsers.
- On real Mac hardware (before adding DMGs to `update.json`): build, update, relaunch, Gatekeeper prompt, and Touch ID via the new `passgui-pinentry`.
