# ADR 0001 — Automatic updates

## Context

passGUI 0.4.0 has no updater. Users must be able to authenticate code that reads their passwords even if the release host is compromised.

## Decision

**Automate checks and require approval to download and install.** Settings offers **Check now** and opt-in daily checks while running. Check in the background with timeouts, without credentials or vault data. Show both versions, download size and a **Later** option.

Packaging identifies official builds by format and architecture.

| Installation | Update path |
| --- | --- |
| AppImage | **Install and quit** replaces the user-owned [`$APPIMAGE`](https://docs.appimage.org/packaging-guide/environment-variables.html) at its original path. |
| `.deb` | Offer the verified file for manual installation with apt. Leave `/usr/bin` to dpkg. |
| macOS | Quit and replace the whole `passGUI.app`, including pinentry, from the verified DMG. Respect [Gatekeeper](https://support.apple.com/en-us/102445) even for ad-hoc builds. |
| Browser extensions | Manually reload Chromium's unpacked or Firefox's temporary extension from verified ZIPs. Browsers manage future store updates. |
| Native helpers | All packages update `passgui-native-host`. Both Linux packages also update the static Flatpak `passgui-native-relay`. Neither helper self-updates. |
| Source (default) | No automatic checks. Rebuild the commit in the signed manifest manually. |

On first launch after upgrade, atomically refresh the AppImage's copied host, its `passgui-launcher` path and the staged Flatpak relay where enabled. Preserve browser permissions.

**Verification** starts with the installed app's pinned Ed25519 public key. Fetch size-limited `update.json` and `update.json.sig` from GitHub Releases over HTTPS. Verify the signature over the exact manifest bytes before parsing. Require an unexpired passGUI release matching OS, architecture and format or browser. The signed stable SemVer must exceed the installed version (`CARGO_PKG_VERSION` for the app). Persist the highest verified version per target and reject older replays.

Limit redirects to GitHub's HTTPS asset hosts. Stage privately and verify filename, length and SHA-256 against the signed entry before execution, extraction or handoff.

For AppImages, stage alongside the original, then make the verified file executable and sync it. Once idle, lock the vault, clear the secret clipboard, confirm the destination is unchanged, [atomically swap](https://man7.org/linux/man-pages/man2/rename.2.html) files and sync the directory. Keep the old image until successful launch. Closing to tray never installs.

Network loss, interruption, disk exhaustion, permission errors and failed verification leave the working install intact. Clean up partial files on recovery and show the reason with **Retry**. Never elevate or modify the vault.

**Releases** need one dedicated Ed25519 keypair. Store the private key on encrypted offline media and its passphrase in the maintainer's password manager. Embed only the public key. Keep all secrets out of Git, builds and releases.

Match the tag to `Cargo.toml`. Run `packaging/` with a pinned, verified `appimagetool`. Hash final artifacts locally, sign the manifest offline and publish it and its signature alongside them. Renew before expiry.

## Alternatives considered

A compromised host can replace unsigned checksums. A universal installer would need privileges and bundle handling.

## Consequences

The host can withhold updates. Upgrading from 0.4.0 or recovering from a lost or compromised key requires an independently verified manual install.

**Local test.** Build two updater-enabled AppImages with a test-only public key and loopback URL. Serve 0.4.2 and its manifest signed with the disposable private key on `127.0.0.1`. In a temporary home and vault, update 0.4.1, relaunch the same path and assert IPC `status` reports 0.4.2. Tampering, replay and interruption must leave the installed image unchanged.
