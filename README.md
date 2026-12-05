# passGUI

An ultra-lightweight, native Linux GUI for the standard unix [`pass`](https://www.passwordstore.org/) CLI password manager, built in Rust with [Rune](https://github.com/anomalyco/rune).

Designed to feel like a fast, local-only Proton Pass while staying 100% compatible with your existing `pass` CLI vault (`$PASSWORD_STORE_DIR` / `~/.password-store`), GPG, and `pass git`.

## Features

- **Zero-decryption startup**: Indexes thousands of `.gpg` entries directly from the filesystem in milliseconds with zero GPG calls until you select an entry.
- **Proton Pass-inspired three-pane UI**:
  - Hierarchical folder sidebar with item counts and Git vault sync (`pass git pull` / `pass git push`).
  - Instant search-as-you-type (`Ctrl+K`) + explicit Deep Search (`pass grep`) + sorting (`A-Z`, `Z-A`, `Recent`) + windowed list rendering for huge vaults.
  - Structured detail inspector for Logins, Payment Cards, SSH Keys, Identities, Custom Fields, and Secure Notes, plus a Raw `pass` view toggle.
- **Responsive layout**: three panes in a wide window; the sidebar slides in over the list and entry below 960pt; below 680pt one pane at a time, with a back button from the entry to the list. The window resizes between 480×440 and 1600×1200 and doesn't maximize.
- **Built-in Live 2FA / TOTP**: Pure-Rust RFC 6238 generator supporting both `otpauth://totp/...` URIs and bare Base32 `totp:` secrets with countdown timers.
- **CSPRNG Password & Passphrase Generator**: Random passwords (length, uppercase, lowercase, digits, symbols, ambiguous exclusion) and memorable passphrases with live entropy & strength scoring.
- **Secret Clipboard & Memory Hygiene**:
  - Uses Rune's `SecretCopy` (suppresses Linux clipboard history managers and auto-clears after a configurable timeout, default 45s).
  - Decrypted secrets are held in `Zeroizing<String>` and wiped on lock (`Ctrl+L`), auto-lock idle timeout, or window close.
- **A lock that actually locks**:
  - When your GPG key needs its passphrase, passGUI opens behind a lock screen and returns to it on lock, idle timeout, or when `gpg-agent` forgets the passphrase. The passphrase goes straight to gpg (loopback pinentry) and is cached in `gpg-agent`, never kept by passGUI.
  - If your passphrase is saved in the desktop keyring (pinentry's "Save in password manager"), gpg never asks for it, so the vault is locked only while your computer is. passGUI flags this in the sidebar and Settings, and can switch to asking for the passphrase: after you confirm it, it deletes the keyring copy and sets `no-allow-external-cache` in `gpg-agent.conf` (which also affects other GPG tools).
- **Background Mode & Topbar Tray Icon**:
  - Closing the window hides passGUI to the Linux StatusNotifierItem topbar tray and **releases the GPU device** (`release_gpu_when_closed()`) for minimal idle RAM/CPU.
  - Tray menu: Open, Quick Search, Generate & Copy Password, Recent Entries quick-copy, Clear Clipboard, Lock Vault (flushes `gpg-agent`), Sync Vault, Settings, Quit.
  - Start hidden in the tray with the **Start in the background** setting, or once with `passgui --background`. Windowed launches open with a short animated splash (click or press any key to skip).

## Keyboard Shortcuts

| Shortcut | Action |
| --- | --- |
| `Ctrl+K` / `Ctrl+F` | Focus vault search |
| `Ctrl+N` | Create new entry |
| `Ctrl+G` | Open password / passphrase generator |
| `Ctrl+L` | Lock vault & flush `gpg-agent` cache (shows the lock screen when the key has a passphrase) |
| `Ctrl+R` | Refresh vault index |
| `Ctrl+,` | Open settings |
| `Ctrl+W` | Close window to tray |
| `Ctrl+Q` | Quit passGUI |
| `Esc` | Close active modal |

## Building from Source

Requires Rust (`1.99.1`), `pass`, `gnupg`, and Linux X11/Wayland/Vulkan/D-Bus development libraries.

```bash
cargo build --release
./target/release/passgui
```

## Packaging (`.deb` and `.AppImage`)

```bash
# Build Debian package -> dist/passgui_<version>_amd64.deb
./packaging/build-deb.sh

# Build portable AppImage -> dist/passGUI-<version>-x86_64.AppImage
./packaging/build-appimage.sh
```

## Testing

All tests use isolated ephemeral `GNUPGHOME` and `PASSWORD_STORE_DIR` temporary directories and never touch your real password store:

```bash
cargo test
```

## License

Released into the public domain under **The Unlicense**. See [LICENSE](LICENSE).
