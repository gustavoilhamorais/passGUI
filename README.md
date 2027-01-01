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
- **Orkestia Vault**: an organization's vault next to the pass store: store secrets and say which workflows and agents may use them, without revealing their values. See [Orkestia Vault](#orkestia-vault).
- **Passkeys and a browser extension**: passGUI keeps WebAuthn passkeys (ES256 and Ed25519) in ordinary pass entries and answers sites' passkey requests in Chrome, Chromium, Brave, Edge, Vivaldi and Firefox through a companion extension, which also fills logins and one-time codes. Passkeys move in and out as Bitwarden JSON, KeePassXC `.passkey` and FIDO CXF files. See [Passkeys and the browser extension](#passkeys-and-the-browser-extension).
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

## Passkeys and the browser extension

passGUI can be your passkey manager. Its extension sends a site's passkey requests to the passGUI you have running, and fills logins from it. Passkeys are lines in ordinary pass entries, so `pass`, GPG and `pass git` carry them like everything else.

### Set up

1. **Build the extension**:

   ```bash
   ./packaging/build-extension.sh
   ```

   This writes `dist/passgui-extension-chromium/`, `dist/passgui-extension-firefox/`, and a zip of each.
2. **Let your browsers reach passGUI**: Settings → **Browser integration** → **Install**, or `passgui --install-browser-hosts`. To undo it, use **Remove** or `--uninstall-browser-hosts`.
   - This writes the native messaging manifest `io.github.passgui.json` into each browser you have.
   - The manifest points at `passgui-native-host`, which ships next to `passgui` in the `.deb`, the AppImage and `passGUI.app`.
   - Run from an AppImage, the host is copied to `~/.local/share/passgui/bin`, because the AppImage's own path changes on every run.
3. **Load the extension**:
   - **Chrome, Chromium, Brave, Edge, Vivaldi** (111+): `chrome://extensions` → Developer mode → **Load unpacked** → `dist/passgui-extension-chromium`. The manifest's `key` pins the extension ID that the host manifest allows (`mbngcdnekchkpiaiogidiodpeaojfeep`).
   - **Firefox** (128+): `about:debugging` → This Firefox → **Load Temporary Add-on** → `dist/passgui-extension-firefox/manifest.json`.

passGUI doesn't have to be open. When a request comes in, the host starts `passgui --background`. Launching passGUI while it is already running brings up the running one's window instead of a second tray icon.

### Passkeys

- **Creating or using a passkey**: when a site asks, passGUI comes forward with a prompt. It shows the site, the account and, for a new passkey, where it will be stored. Your choices:
  - **Approve**.
  - **Deny**.
  - **Use another device**, which hands the request back to the browser's own sheet (a phone or a security key).

  Escape, closing the prompt, locking the vault and the site's timeout (30 s to 10 min) all deny. While the vault is locked, the lock screen comes first. On macOS with Touch ID, approving also takes a touch.
- **Where a new passkey goes**:
  - The prompt offers a new entry, `passkeys/<site>/<user>`, or any login for the site that has no passkey yet.
  - A login with the same username is picked for you.
  - Either way it is a `pass insert`, so `pass git` commits it.
- **How they work**:
  - Passkeys are ES256 or Ed25519 with `none` attestation. The sign-in counter stays at 0, as with iCloud Keychain and Bitwarden, so signing in never writes the vault or makes a commit.
  - Approving with the vault unlocked is user verification. With a GPG key that has no passphrase, that verification is only a click.
  - Passkeys are marked as backed up when the store has a git upstream.
- **In the entry**: the passkey is a set of lines before `notes:`. `pass show` prints them, and the private key is the PKCS#8 key, base64url:

  ```
  passkeyRpId: github.com
  passkeyRpName: GitHub
  passkeyUserName: alice
  passkeyUserDisplayName: Alice
  passkeyUserHandle: <base64url>
  passkeyCredentialId: <base64url>
  passkeyAlgorithm: ES256
  passkeyKey: <base64url PKCS#8>
  passkeyCreated: 2026-12-07T23:41:33Z
  ```

  - Each entry holds one passkey. Editing the entry in passGUI keeps these lines.
  - The inspector shows the site, user, algorithm, creation date and credential ID, but never the key. Only the Raw view, once you reveal it, shows the entry as `pass show` does.
- **In the inspector**:
  - **Rename** changes the name passGUI shows. The site keeps its own.
  - **Delete** removes the passkey, but the site still lists it until you remove it there.
  - **Export** saves that one passkey as a KeePassXC `.passkey` file.
- **Turning it off**: in the extension's popup, turn off "Answer passkey requests with passGUI" to leave passkeys to the browser.

### Import and export

Settings → **Passkeys**:

- **Import…** reads three kinds of file:
  - a Bitwarden export in plain `.json` (encrypted exports are refused),
  - a KeePassXC `.passkey` file,
  - a FIDO CXF file.

  It lists the passkeys it found and what it will skip before writing anything. Each passkey is attached to the matching login or saved as a new entry. A passkey already in the store (same credential ID) is skipped, so importing twice is harmless.
- **Export…** writes every passkey to one CXF file.
- Exported files are **not encrypted**. passGUI says so first and saves them with mode 0600. Delete them once they have been imported elsewhere.

### Finding entries without decrypting

passGUI never decrypts the store to answer the browser. The extension learns only the names of the entries that match the open site. It receives a password only from an entry you fill or copy from, and for a passkey only the signed answer you approve.

Entries match a site in three ways:

- **By path**: a folder or name that is the site, such as `websites/github.com` or `github.com/alice`, as in browserpass.
- **By passkey folder**: entries under `passkeys/<site>/`.
- **By index**: entries recorded in a local index, `~/.config/passgui/sites.json`.

The index (mode 0600) records an entry's `url:` hosts and passkey whenever passGUI decrypts or saves it. It holds no secrets, but it does name the sites behind entries whose paths don't. It stays up to date as you use passGUI, at no extra decryption.

After `pass git pull` brings in passkeys or logins from another computer, use Settings → Passkeys → **Rebuild index**. It decrypts every entry once.

### Security

- **Private keys**: the extension never sees a private key or the list of your entries. The native host is a relay, and keys are decrypted and used only in passGUI's vault worker.
- **Origins**:
  - The site's origin comes from the browser, not the page. It must be `https://`, or `http://localhost`.
  - passGUI checks that origin again, together with the site ID (`rpId`) the site asks for, against the Public Suffix List. A page can't ask for a passkey of a sibling domain or a public suffix.
- **The socket**: passGUI listens on a Unix socket in a directory only you can open (`$XDG_RUNTIME_DIR/passgui`, or your temp folder). Anything running as you can already `pass show` while gpg-agent is unlocked, so the socket reaches nothing new.
- **Approval**: every passkey use needs your approval in passGUI. Filling needs a click in the popup, and passGUI refuses to fill an entry that doesn't match the page.

### Limitations

- Browsers installed as Flatpak packages are supported per browser via explicit opt-in in Settings → Browser integration (read-only socket and static relay, without `flatpak-spawn`); start passGUI before opening the Flatpak browser, or restart it once after enabling. Browsers installed as snap packages may not be allowed to start the native host.
- Only top-level pages are handled. Passkeys in iframes, and passkey autofill (`mediation: "conditional"`), stay with the browser.
- On Wayland, the compositor may refuse to bring the prompt's window to the front: look for it in your taskbar.
- Firefox keeps an unsigned add-on only until it restarts. A permanent install needs a build signed through addons.mozilla.org, or Firefox Developer Edition or Nightly with `xpinstall.signatures.required` set to `false`.
- Logins whose path doesn't name the site are offered only after passGUI has opened them once, or after **Rebuild index**.

## Orkestia Vault

passGUI can also open an organization's [Orkestia](https://orkestia.dev) Vault. It is a different kind of vault from the pass store: a secret's value is sealed, workflows and agents use it by reference, and access rules say which of them may. So it has its own screen, for storing secrets and saying how they may be used.

Connect with an Orkestia API key in Settings → **Orkestia Vault** → **Connect…**, or with **Connect an Orkestia Vault** in the onboarding. The vault selector at the top of the sidebar then switches between the two.

![A secret in the Orkestia Vault](docs/screenshots/orkestia-vault.png)

- **Connecting** takes only the API key. **Advanced** has the server (`https://mcp.orkestia.dev/mcp` by default), the organization (taken from the key when left empty), the mount (`kv`) and a folder to stay under. **Test connection** shows who the key signs in as and how many secrets it sees; nothing is saved until **Connect**.
- **Browsing**: secrets by folder, with their description, last change and version. Search looks in paths and descriptions. The list stops at 500 secrets; connect with a folder to narrow it.
- **A secret** shows:
  - **Who can use it**: each access rule in words: who, in which workflows, started how, and whether the value is revealed. A new secret has no rules, so nobody can use it yet.
  - **Where it can be sent**: the hosts, methods and header of its HTTP binding.
  - **Activity**: the vault's audit log for the path, allowed and denied. A key that may not read the log is told so.
  - **Versions**.
- **Storing**: **New secret** takes a path, the value (typed, pasted or generated), and a description and labels, which aren't encrypted. The value is saved exactly as typed, and the path must be free. **Rotate** writes a new version over the one you opened, and fails if someone else wrote one since.
- **Allowing use**: **Allow use** takes who (a role, or a member, agent or API token by ID), which workflows, how their runs start, and the hosts, methods and header. Workflows are picked by name, never typed: the built-in ones (HTTP request, deploy an app, run a job, roll back an app), your organization's saved workflows that use secrets, each with what it does, and any already named on the secret. Listing the saved ones needs an API key that may list them; without it the built-in ones remain. By default the value is never revealed: the vault uses it on the workflow's behalf. Every change to access is shown for review before it is applied, is refused if someone else changed the access since you opened the secret, and keeps what passGUI doesn't show (limits, destinations) as it was.

  ![Choosing who may use a secret, and which workflows](docs/screenshots/orkestia-allow-use.png)
- **Deleting** asks first, then removes the path with all its versions.

The browser extension, passkeys, the tray, deep search and git sync keep using the pass store, whichever vault is on screen. The lock screen's passphrase is the pass store's, so it covers the Orkestia screen only when one of those needs it. **Use pass** in Settings goes back to pass, and **Disconnect** deletes the saved key.

### Security

- The API key lives in the desktop keyring: the Secret Service on Linux, the login Keychain on macOS. It is never written to `config.json`. The typed key is wiped from the form once saved.
- The key goes only in the `Authorization` header to the configured server, over TLS. rustls verifies against the Mozilla roots and prefers the X25519MLKEM768 key exchange. `http://` is accepted only for `localhost`, for tests. Redirects aren't followed, and addresses with a user name or password are refused.
- Every call has a 30 s timeout (10 s to connect) and reads at most 4 MiB.
- Values are written and never read back: passGUI reads only metadata and the audit log. A typed value is masked, and is dropped when its form closes, on lock and after the idle timeout.
- Answers are parsed into JSON whose strings are zeroed on drop.
- passGUI logs nothing. Errors are fixed sentences or the vault's own error codes, never server text that could echo a request.

## Packaging (`.deb` and `.AppImage`)

```bash
# Build Debian package -> dist/passgui_<version>_amd64.deb
./packaging/build-deb.sh

# Build portable AppImage -> dist/passGUI-<version>-x86_64.AppImage
./packaging/build-appimage.sh

# Build the browser extension -> dist/passgui-extension-{chromium,firefox}/ and their zips
./packaging/build-extension.sh
```

Every package ships `passgui-native-host` next to `passgui`.

## Automatic Updates

passGUI checks for signed releases in **Settings → Updates** (**Check now**, plus an opt-in daily background check while running). It never downloads or installs without your approval, never elevates, and never touches your password store.

- **What a check sends:** a plain `GET` over HTTPS to GitHub Releases (`github.com`, `release-assets.githubusercontent.com`, `objects.githubusercontent.com`) with `User-Agent: passGUI` — no cookies, no credentials, no installed version, and no vault data.
- **Verification:** `update.json` and its raw 64-byte Ed25519 signature (`update.json.sig`) are verified with passGUI's pinned public key (`RELEASE_KEY`) before JSON parsing. Releases must be unexpired, match OS/architecture/package, have a higher stable `MAJOR.MINOR.PATCH` version, and never regress below the highest verified version stored in `~/.config/passgui/updates.json` (mode `0600`). Downloaded artifacts are staged privately and checked for exact byte length and SHA-256.
- **Per-package update paths:**
  - **AppImage:** **Install and quit** stages the verified file beside `$APPIMAGE`, waits until vault work is idle, locks the vault and clears the secret clipboard, keeps the old image as `<name>.previous`, atomically renames the new image into place, and quits. On the next launch, passGUI removes `<name>.previous` and atomically refreshes copied native helpers (`passgui-native-host`, `passgui-launcher`, and the staged Flatpak `passgui-native-relay` where enabled) without modifying browser manifests or Flatpak overrides.
  - **`.deb`:** downloads and verifies the `.deb` into `$XDG_DATA_HOME/passgui/updates/` (mode `0700`) and gives you the `sudo apt install <path>` command to run manually.
  - **macOS (`.dmg` / `passGUI.app`):** **untested on Mac hardware**; macOS DMGs stay out of the signed release manifest until verified on a real Mac (including Gatekeeper quarantine preservation and Touch ID via the new `passgui-pinentry`).
  - **Browser extensions:** downloads verified Chromium/Firefox ZIPs into `$XDG_DATA_HOME/passgui/updates/` with manual reload steps; passGUI never extracts them.
  - **Source builds:** no automatic background checks; rebuild the signed commit hash shown in the update dialog manually.
- **Restoring `.previous` (AppImage):** if a new AppImage fails to start, restore the previous version from a terminal:
  ```bash
  mv /path/to/passGUI.AppImage.previous /path/to/passGUI.AppImage
  ```
- **Upgrading from v0.4.0:** passGUI 0.4.0 has no updater, so upgrading from 0.4.0 requires one manual install from GitHub Releases. Builds without a pinned `RELEASE_KEY` keep update checks disabled and make no network requests.

For maintainers creating signed releases, see [docs/releasing.md](docs/releasing.md).

## Testing

All tests use isolated ephemeral `GNUPGHOME` and `PASSWORD_STORE_DIR` temporary directories and never touch your real password store:

```bash
cargo test
```

The Orkestia Vault tests (`tests/orkestia_e2e.rs`) run against a fake MCP server on 127.0.0.1. Its answers are shaped like the real server's (`tests/fixtures/orkestia/`, with every identifier replaced). Keys are kept in memory, never in your keyring. To try the screen by hand, `cargo run --example fake_orkestia` serves that fake vault with sample secrets and prints the address and API key to connect with.

The onboarding's SSH test needs a server: point it at a bare pass repository reachable with key auth and an already trusted host key.

```bash
PASSGUI_SSH_E2E_URL=ssh://you@host/path/pass.git cargo test --test onboarding_e2e -- --include-ignored
```

The browser extension's tests drive headless browsers:
- **Passkeys**: a page registers a passkey and signs in with it, in Chromium and in Firefox.
- **Filling**: Chromium fills a login form.

Each browser needs its path. Use Chromium rather than Google Chrome, which ignores `--load-extension`. Use Firefox ESR, Developer Edition or Nightly, because release Firefox refuses unsigned add-ons.

```bash
PASSGUI_CHROMIUM_E2E=/usr/bin/chromium PASSGUI_FIREFOX_E2E=/usr/bin/firefox-esr \
  cargo test --test browser_e2e -- --ignored
```

## License

Released into the public domain under **The Unlicense**. See [LICENSE](LICENSE).
