# passGUI

An ultra-lightweight, native Linux and macOS GUI for the standard unix [`pass`](https://www.passwordstore.org/) CLI password manager, built in Rust with [Rune](https://github.com/anomalyco/rune).

Designed to feel like a fast, local-only Proton Pass while staying 100% compatible with your existing `pass` CLI vault (`$PASSWORD_STORE_DIR` / `~/.password-store`), GPG, and `pass git`.

## Features

- **Guided first run**: when `pass` is missing or the store has no `.gpg-id`, passGUI opens an animated onboarding instead of an empty vault (and Settings → **Switch…** reopens it later):
  - **pass isn't installed**: shows the install command for your distribution (apt, dnf, pacman, zypper, apk, xbps, emerge, nix, eopkg, slackpkg), read from `/etc/os-release`.
  - **Use a vault on this computer**: lists the stores it finds and checks the folder you pick (its `.gpg-id`, its entries, whether its key is on this computer).
  - **Clone a vault over SSH**: clones with your SSH keys and reports the key exchange the connection negotiated. Unless it was ML-KEM (`mlkem768x25519-sha256`), it says whose side lacks it and gives the `~/.ssh/config` lines to add. Unknown host keys aren't trusted silently: connect once with `ssh` first.
  - **Start a new vault**: makes an Ed25519 GPG key for your e-mail and a store encrypted to it. The passphrase may be left empty, with a warning about what that exposes, or reuse a key you already have for that e-mail.
  - **Keep a history with git**: offers `pass git init`, which you can decline.
- **Store location**: `--store <dir>`, then the vault picked in the onboarding (`store_dir` in `~/.config/passgui/config.json`), then `$PASSWORD_STORE_DIR`, then `~/.password-store`.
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
  - Closing the window hides passGUI to the Linux StatusNotifierItem topbar tray (the menu bar on macOS) and **releases the GPU device** (`release_gpu_when_closed()`) for minimal idle RAM/CPU.
  - Tray menu: Open, Quick Search, Generate & Copy Password, Recent Entries quick-copy, Clear Clipboard, Lock Vault (flushes `gpg-agent`), Sync Vault, Settings, Quit.
  - Start hidden in the tray with the **Start in the background** setting, or once with `passgui --background`. Windowed launches open with a short animated splash (click or press any key to skip).

## Keyboard Shortcuts

On macOS use `⌘` wherever the table says `Ctrl`.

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

Requires Rust (`1.99.1`), `pass`, `gnupg`, and on Linux the X11/Wayland/Vulkan/D-Bus development libraries (macOS needs only the Xcode command line tools).

```bash
cargo build --release
./target/release/passgui
```

## macOS

```bash
brew install pass gnupg pinentry-mac
# GUI apps have no terminal to ask for your GPG passphrase in: use the native dialog instead.
echo "pinentry-program $(brew --prefix)/bin/pinentry-mac" >> ~/.gnupg/gpg-agent.conf
gpgconf --kill gpg-agent

./packaging/build-macos-app.sh            # -> dist/passGUI.app and dist/passGUI-<version>-<arch>.dmg
UNIVERSAL=1 ./packaging/build-macos-app.sh # arm64 + x86_64 universal binary
open dist/passGUI.app
```

- The app finds `pass` and `gpg` in Homebrew (`/opt/homebrew/bin`, `/usr/local/bin`), MacPorts (`/opt/local/bin`) and GPG Suite (`/usr/local/MacGPG2/bin`) even when launched from Finder or the Dock, whose `PATH` leaves those out.
- The bundle is ad-hoc signed. Set `SIGN_IDENTITY="Developer ID Application: …"` to sign it for distribution; until it is notarized, other Macs open it with right-click → Open.
- The menu-bar icon is a template image, so it follows light and dark menu bars. Click it to open passGUI; right-click (or Control-click) for the menu.

### Touch ID

`passGUI.app` ships `passgui-pinentry`, a pinentry for gpg-agent that unlocks your GPG key with Touch ID. Every GPG client benefits, not only passGUI: `pass show` in a terminal, an AI agent driving `pass`, git commit signing.

```bash
echo "pinentry-program /Applications/passGUI.app/Contents/MacOS/passgui-pinentry" >> ~/.gnupg/gpg-agent.conf
gpgconf --kill gpg-agent
```

- The first time a key is needed, it asks for the passphrase through pinentry-mac (`brew install pinentry-mac`; `PASSGUI_PINENTRY_FALLBACK` points elsewhere) and saves it in your login Keychain under "passGUI GnuPG passphrase".
- After that, whenever gpg-agent needs the key again, the system Touch ID sheet appears (or your Mac's password, on Macs without Touch ID). Cancelling it falls back to typing the passphrase.
- A wrong saved passphrase (you changed it) is forgotten at the first "Bad passphrase" and replaced by the one you type.
- passGUI shows "Touch ID unlocks this vault" in the sidebar; "Ask for the passphrase instead" deletes the Keychain copy and turns off gpg-agent's external cache, which also turns Touch ID off.
- Touch ID is the gate in `passgui-pinentry`; the Keychain item is readable without a prompt only by the `passgui-pinentry` build that saved it (any other program, or a rebuilt one, gets the Keychain's own "allow access" prompt).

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

The onboarding's SSH test needs a server: point it at a bare pass repository reachable with key auth and an already trusted host key.

```bash
PASSGUI_SSH_E2E_URL=ssh://you@host/path/pass.git cargo test --test onboarding_e2e -- --include-ignored
```

## License

Released into the public domain under **The Unlicense**. See [LICENSE](LICENSE).
