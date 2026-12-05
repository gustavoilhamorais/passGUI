//! How the store's GPG key unlocks, and the checks behind passGUI's lock screen.
//!
//! `pass` decrypts through gpg-agent, which asks pinentry for the passphrase and caches it.
//! pinentry-gnome3 (and the other libsecret pinentries) can also save the passphrase in the
//! desktop keyring ("Save in password manager"). The keyring opens when you log in, so from then
//! on gpg never asks, and locking passGUI only hides the screen. [`status`] tells these cases
//! apart, [`require_passphrase`] turns the keyring copy off, and [`verify`] checks a passphrase
//! typed on passGUI's lock screen.

use crate::vault::PassBackend;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{SystemTime, UNIX_EPOCH};
use zeroize::Zeroizing;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UnlockMode {
    /// Not checked yet, or nothing passGUI can gate: no secret key on this computer, or one on a
    /// smartcard (gpg asks for its PIN itself).
    #[default]
    Unknown,
    /// The key has no passphrase: anything running as you can decrypt the store.
    NoPassphrase,
    /// gpg-agent takes the passphrase from the desktop keyring, which opens at login.
    Keyring,
    /// gpg needs the passphrase typed, so passGUI locks behind its own lock screen.
    Passphrase,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnlockStatus {
    pub mode: UnlockMode,
    /// The store's `.gpg-id` recipients; an unlock check encrypts its probe to them.
    pub recipients: Vec<String>,
    /// Keygrips of the secret encryption keys this computer holds for those recipients.
    pub keygrips: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnlockError {
    WrongPassphrase,
    Failed(String),
}

impl fmt::Display for UnlockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WrongPassphrase => f.write_str("wrong passphrase"),
            Self::Failed(e) => f.write_str(e),
        }
    }
}

/// A typed passphrase on its way to gpg: wiped on drop, and never shown by `Debug`.
pub struct Passphrase(Zeroizing<String>);

impl Passphrase {
    pub fn new(text: &str) -> Self {
        Self(Zeroizing::new(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Passphrase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Passphrase(..)")
    }
}

/// Error code gpg-agent reports for a passphrase that doesn't open the key (`GPG_ERR_BAD_PASSPHRASE`).
const GPG_ERR_BAD_PASSPHRASE: u32 = 11;
/// The gpg-agent option that stops pinentry from reading (or offering to save to) the keyring.
const NO_EXTERNAL_CACHE: &str = "no-allow-external-cache";

pub fn status(backend: &PassBackend) -> UnlockStatus {
    let recipients = read_gpg_id(backend.store_dir());
    let keys = secret_encryption_keys(backend, &recipients);
    let keygrips: Vec<String> = keys.iter().map(|k| k.grip.clone()).collect();
    let info = keyinfo(backend, &keygrips);
    let mode = if keys.is_empty()
        || info.len() != keys.len()
        || keys.iter().any(|k| k.on_card)
        || info.iter().any(|k| k.on_card)
    {
        UnlockMode::Unknown
    } else if info.iter().all(|k| !k.protected) {
        UnlockMode::NoPassphrase
    } else if external_cache_allowed(backend) && keyring::holds_any(&keygrips) {
        UnlockMode::Keyring
    } else {
        UnlockMode::Passphrase
    };
    UnlockStatus {
        mode,
        recipients,
        keygrips,
    }
}

/// Whether gpg-agent has a passphrase cached for any of `keygrips`.
pub fn is_cached(backend: &PassBackend, keygrips: &[String]) -> bool {
    keyinfo(backend, keygrips).iter().any(|k| k.cached)
}

/// Checks `passphrase` against the store's key by decrypting a probe with it. gpg-agent forgets
/// what it had cached first (or any guess would pass), and caches the passphrase when it's right.
pub fn verify(
    backend: &PassBackend,
    st: &UnlockStatus,
    passphrase: &Passphrase,
) -> Result<(), UnlockError> {
    // Flush with a reload, not CLEAR_PASSPHRASE: that one also has pinentry delete the copy
    // saved in the desktop keyring, which a wrong guess in the keyring dialog must not do.
    backend.lock_gpg_agent().map_err(UnlockError::Failed)?;
    let probe = Probe::encrypt(backend, &st.recipients).map_err(UnlockError::Failed)?;

    let mut child = backend
        .gpg_cmd("gpg")
        .args([
            "--batch",
            "--quiet",
            "--pinentry-mode",
            "loopback",
            "--passphrase-fd",
            "0",
            "--status-fd",
            "2",
            // `-` (stdout, discarded below), not `/dev/null`: gpg 2.5 writes the output to
            // `<name>.part` and renames it, which fails for a device ("/dev/null.part:
            // Operation not permitted") and made every right passphrase look wrong.
            "--output",
            "-",
            "--decrypt",
        ])
        .arg(&probe.path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| UnlockError::Failed(format!("failed to run gpg: {e}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        let mut line = Zeroizing::new(String::with_capacity(passphrase.as_str().len() + 1));
        line.push_str(passphrase.as_str());
        line.push('\n');
        // gpg may quit before reading it; its status lines say why.
        let _ = stdin.write_all(line.as_bytes());
    }
    let out = child
        .wait_with_output()
        .map_err(|e| UnlockError::Failed(format!("gpg failed: {e}")))?;
    if out.status.success() {
        return Ok(());
    }
    let log = String::from_utf8_lossy(&out.stderr);
    if log.lines().any(is_bad_passphrase) {
        Err(UnlockError::WrongPassphrase)
    } else {
        Err(UnlockError::Failed(last_gpg_message(&log)))
    }
}

/// Stops the desktop keyring from unlocking the vault. Checks `passphrase` first, so nobody
/// deletes the only copy of a passphrase they don't know; then tells gpg-agent never to use an
/// external cache, deletes the copies the keyring holds, and caches the passphrase in gpg-agent
/// again so the vault stays open.
pub fn require_passphrase(
    backend: &PassBackend,
    st: &UnlockStatus,
    passphrase: &Passphrase,
) -> Result<(), UnlockError> {
    verify(backend, st, passphrase)?;
    set_agent_option(backend, &format!("{NO_EXTERNAL_CACHE}:0:1")).map_err(UnlockError::Failed)?;
    // Every subkey of the recipients' keys, not only the encryption ones: a signing subkey's
    // passphrase saved for git signing must stop unlocking too.
    let mut grips = recipient_keygrips(backend, &st.recipients);
    for grip in &st.keygrips {
        if !grips.contains(grip) {
            grips.push(grip.clone());
        }
    }
    let deleted = keyring::delete(&grips);
    backend.lock_gpg_agent().map_err(UnlockError::Failed)?;
    verify(backend, st, passphrase)?;
    deleted.map_err(|e| {
        UnlockError::Failed(format!(
            "gpg-agent no longer reads the keyring, but the passphrase saved there couldn't be \
             removed ({e}). Delete the “GnuPG” item in your keyring app."
        ))
    })
}

/// The recipients a store's `.gpg-id` lists (comments and blank lines skipped).
pub(crate) fn read_gpg_id(store: &Path) -> Vec<String> {
    fs::read_to_string(store.join(".gpg-id"))
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
struct SecretKey {
    grip: String,
    on_card: bool,
}

/// The keygrip of every secret key and subkey of `recipients`, whatever its capabilities.
fn recipient_keygrips(backend: &PassBackend, recipients: &[String]) -> Vec<String> {
    if recipients.is_empty() {
        return Vec::new();
    }
    let listing = backend
        .gpg_cmd("gpg")
        .args([
            "--batch",
            "--with-colons",
            "--with-keygrip",
            "--list-secret-keys",
            "--",
        ])
        .args(recipients)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    parse_all_keygrips(&listing)
}

/// Every `grp` record's keygrip in a `--with-colons --with-keygrip` listing, once each.
fn parse_all_keygrips(listing: &str) -> Vec<String> {
    let mut grips: Vec<String> = Vec::new();
    for line in listing.lines() {
        let f: Vec<&str> = line.split(':').collect();
        if f.first() == Some(&"grp")
            && let Some(grip) = f.get(9).filter(|g| !g.is_empty())
            && !grips.iter().any(|g| g == grip)
        {
            grips.push((*grip).to_owned());
        }
    }
    grips
}

fn secret_encryption_keys(backend: &PassBackend, recipients: &[String]) -> Vec<SecretKey> {
    if recipients.is_empty() {
        return Vec::new();
    }
    // A recipient without a secret key here fails the listing but not the others: read stdout
    // whatever the exit status.
    backend
        .gpg_cmd("gpg")
        .args([
            "--batch",
            "--with-colons",
            "--with-keygrip",
            "--list-secret-keys",
            "--",
        ])
        .args(recipients)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map(|o| parse_secret_keys(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default()
}

/// The usable encryption keys (`sec`/`ssb` records with the `e` capability) in a
/// `--with-colons --with-keygrip --list-secret-keys` listing, by the keygrip of the `grp` record
/// that follows each.
fn parse_secret_keys(listing: &str) -> Vec<SecretKey> {
    let mut keys: Vec<SecretKey> = Vec::new();
    // Set by a usable encryption key, to whether it lives on a card; taken by its `grp` record.
    let mut pending: Option<bool> = None;
    for line in listing.lines() {
        let f: Vec<&str> = line.split(':').collect();
        let field = |i: usize| f.get(i).copied().unwrap_or("");
        match field(0) {
            "sec" | "ssb" => {
                let valid = !matches!(field(1), "r" | "e" | "d" | "i");
                // Field 15: `+` the secret key is here, `#` only a stub, else a card's serial.
                let token = field(14);
                let usable = valid && field(11).contains('e') && token != "#";
                pending = usable.then(|| !token.is_empty() && token != "+");
            }
            "grp" => {
                let grip = field(9);
                if let Some(on_card) = pending.take()
                    && !grip.is_empty()
                    && !keys.iter().any(|k| k.grip == grip)
                {
                    keys.push(SecretKey {
                        grip: grip.to_owned(),
                        on_card,
                    });
                }
            }
            _ => {}
        }
    }
    keys
}

#[derive(Debug, PartialEq, Eq)]
struct KeyInfo {
    on_card: bool,
    cached: bool,
    protected: bool,
}

fn keyinfo(backend: &PassBackend, keygrips: &[String]) -> Vec<KeyInfo> {
    if keygrips.is_empty() {
        return Vec::new();
    }
    agent(backend, keygrips.iter().map(|g| format!("KEYINFO {g}")))
        .map(|out| parse_keyinfo(&out))
        .unwrap_or_default()
}

/// `S KEYINFO <grip> <type> <serial> <idstr> <cached> <protection> ...` lines from gpg-agent.
fn parse_keyinfo(out: &str) -> Vec<KeyInfo> {
    out.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            (f.len() >= 8 && f[0] == "S" && f[1] == "KEYINFO").then(|| KeyInfo {
                on_card: f[3] == "T",
                cached: f[6] == "1",
                // `C`: stored in the clear. `-` (unknown) counts as protected.
                protected: f[7] != "C",
            })
        })
        .collect()
}

/// Runs gpg-agent commands through `gpg-connect-agent`, which starts the agent if needed.
fn agent(
    backend: &PassBackend,
    commands: impl IntoIterator<Item = String>,
) -> Result<String, String> {
    let out = backend
        .gpg_cmd("gpg-connect-agent")
        .args(commands)
        .arg("/bye")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("failed to run gpg-connect-agent: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn external_cache_allowed(backend: &PassBackend) -> bool {
    backend
        .gpg_cmd("gpgconf")
        .args(["--list-options", "gpg-agent"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map(|o| !option_set(&String::from_utf8_lossy(&o.stdout), NO_EXTERNAL_CACHE))
        .unwrap_or(true)
}

/// Whether a `gpgconf --list-options` listing gives boolean option `name` a value (field 10).
fn option_set(listing: &str, name: &str) -> bool {
    listing
        .lines()
        .map(|l| l.split(':').collect::<Vec<_>>())
        .find(|f| f[0] == name)
        .and_then(|f| f.get(9).copied())
        .is_some_and(|v| !v.is_empty() && v != "0")
}

/// Writes one `name:flags:value` change to gpg-agent.conf through gpgconf.
fn set_agent_option(backend: &PassBackend, change: &str) -> Result<(), String> {
    let mut child = backend
        .gpg_cmd("gpgconf")
        .args(["--change-options", "gpg-agent"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("failed to run gpgconf: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = writeln!(stdin, "{change}");
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("gpgconf failed: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    Ok(())
}

fn is_bad_passphrase(line: &str) -> bool {
    let Some(status) = line.strip_prefix("[GNUPG:] ") else {
        return false;
    };
    status.starts_with("BAD_PASSPHRASE")
        || (status.starts_with("ERROR ")
            && status
                .rsplit(' ')
                .next()
                .and_then(|code| code.parse::<u32>().ok())
                .is_some_and(|code| code & 0xFFFF == GPG_ERR_BAD_PASSPHRASE))
}

fn last_gpg_message(log: &str) -> String {
    log.lines()
        .rfind(|l| !l.starts_with("[GNUPG:]") && !l.trim().is_empty())
        .map(|l| l.trim().to_owned())
        .unwrap_or_else(|| "gpg couldn't check the passphrase".to_owned())
}

/// A throwaway message encrypted to the store's recipients, for gpg to decrypt with a typed
/// passphrase (stdin carries the passphrase, so the message has to be a file). Removed on drop.
struct Probe {
    path: PathBuf,
}

impl Probe {
    fn encrypt(backend: &PassBackend, recipients: &[String]) -> Result<Self, String> {
        if recipients.is_empty() {
            return Err("the store has no .gpg-id".to_owned());
        }
        let mut cmd = backend.gpg_cmd("gpg");
        cmd.args([
            "--batch",
            "--quiet",
            "--trust-model",
            "always",
            "--output",
            "-",
            "--encrypt",
        ]);
        for r in recipients {
            cmd.arg("--recipient").arg(r);
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("failed to run gpg: {e}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(b"passGUI unlock check\n");
        }
        let out = child
            .wait_with_output()
            .map_err(|e| format!("gpg failed: {e}"))?;
        if !out.status.success() {
            return Err(last_gpg_message(&String::from_utf8_lossy(&out.stderr)));
        }

        let dir = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|d| d.is_dir())
            .unwrap_or_else(std::env::temp_dir);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        let path = dir.join(format!("passgui-unlock-{}-{nanos}.gpg", std::process::id()));
        // `create_new` never follows a link someone planted at the path.
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .map_err(|e| format!("couldn't write {}: {e}", path.display()))?;
        let probe = Self { path };
        file.write_all(&out.stdout)
            .map_err(|e| format!("couldn't write {}: {e}", probe.path.display()))?;
        Ok(probe)
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// On macOS the "keyring" is the login Keychain, where `passgui-pinentry` keeps passphrases for
/// Touch ID.
#[cfg(target_os = "macos")]
mod keyring {
    pub fn holds_any(keygrips: &[String]) -> bool {
        crate::keychain::holds_any(keygrips)
    }

    pub fn delete(keygrips: &[String]) -> Result<(), String> {
        keygrips
            .iter()
            .try_for_each(|grip| crate::keychain::delete(grip))
    }
}

/// The passphrases GnuPG's pinentry saved in the desktop keyring, over the Secret Service D-Bus
/// API (GNOME Keyring, KWallet, KeePassXC).
#[cfg(not(target_os = "macos"))]
mod keyring {
    use std::collections::HashMap;
    use std::time::Duration;
    use zbus::blocking::Connection;
    use zbus::blocking::connection::Builder;
    use zbus::zvariant::OwnedObjectPath;

    const SERVICE: &str = "org.freedesktop.secrets";

    fn connect() -> zbus::Result<Connection> {
        Builder::session()?
            .method_timeout(Duration::from_secs(5))
            .build()
    }

    /// The items pinentry saved for `keygrips`, found by the attributes it stores them with.
    fn items(conn: &Connection, keygrips: &[String]) -> zbus::Result<Vec<OwnedObjectPath>> {
        let mut found = Vec::new();
        for grip in keygrips {
            let keygrip = format!("n/{grip}");
            let attrs = HashMap::from([
                ("xdg:schema", "org.gnupg.Passphrase"),
                ("keygrip", keygrip.as_str()),
            ]);
            let reply = conn.call_method(
                Some(SERVICE),
                "/org/freedesktop/secrets",
                Some("org.freedesktop.Secret.Service"),
                "SearchItems",
                &(attrs,),
            )?;
            let (unlocked, locked): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) =
                reply.body().deserialize()?;
            found.extend(unlocked.into_iter().chain(locked));
        }
        Ok(found)
    }

    /// Whether the keyring holds a passphrase for any of `keygrips`. No Secret Service (no
    /// session bus, a desktop without a keyring) counts as no.
    pub fn holds_any(keygrips: &[String]) -> bool {
        connect()
            .and_then(|c| items(&c, keygrips))
            .is_ok_and(|found| !found.is_empty())
    }

    /// Deletes the items pinentry saved for `keygrips`. Like [`holds_any`], a Secret Service
    /// that can't be reached holds nothing gpg could read, so there's nothing to delete.
    pub fn delete(keygrips: &[String]) -> Result<(), String> {
        let Ok(conn) = connect() else {
            return Ok(());
        };
        let Ok(found) = items(&conn, keygrips) else {
            return Ok(());
        };
        for item in found {
            let reply = conn
                .call_method(
                    Some(SERVICE),
                    item.as_str(),
                    Some("org.freedesktop.Secret.Item"),
                    "Delete",
                    &(),
                )
                .map_err(|e| e.to_string())?;
            let prompt: OwnedObjectPath = reply.body().deserialize().map_err(|e| e.to_string())?;
            // "/" means deleted; anything else is a confirmation prompt passGUI doesn't drive.
            if prompt.as_str() != "/" {
                return Err("the keyring asked to confirm the removal".to_owned());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_every_subkey_keygrip_once() {
        let listing = "sec:u:255:22:AAAA:1:::::scESC:::+:::23::0:\n\
                       grp:::::::::SIGNGRIP:\n\
                       ssb:u:255:18:BBBB:1::::::e:::+:::23:\n\
                       grp:::::::::ENCGRIP:\n\
                       grp:::::::::ENCGRIP:\n";
        assert_eq!(parse_all_keygrips(listing), ["SIGNGRIP", "ENCGRIP"]);
    }

    const LISTING: &str = "\
sec:u:255:22:353876C5E5DF6BAD:1796417738:::u:::scESC:::+::ed25519:::0:
fpr:::::::::8A3A8C57D702E5147972F8EC353876C5E5DF6BAD:
grp:::::::::2F32B81D3E03B9EBEAED21A44A732E8A4386D644:
uid:u::::1796417738::059B6929D66CC415F25ED28E300E1D7DF803B8E9::Probe <probe@example.invalid>::::::::::0:
ssb:u:255:18:500CF6655B266CC9:1796417738::::::e:::+::cv25519::
fpr:::::::::AA53CD40649C06BF6B8AA4AB500CF6655B266CC9:
grp:::::::::6E0C34FFA6C37EEC3A6C5E23D96477BBF697922B:
ssb:r:255:18:1111111111111111:1796417738::::::e:::+::cv25519::
grp:::::::::REVOKEDREVOKEDREVOKEDREVOKEDREVOKEDREVOK:
ssb:u:255:18:2222222222222222:1796417738::::::e:::D2760001240103040006:::cv25519::
grp:::::::::CARDCARDCARDCARDCARDCARDCARDCARDCARDCARD:
ssb:u:255:18:3333333333333333:1796417738::::::e:::#::cv25519::
grp:::::::::STUBSTUBSTUBSTUBSTUBSTUBSTUBSTUBSTUBSTUB:
";

    #[test]
    fn finds_usable_encryption_keys_and_their_grips() {
        assert_eq!(
            parse_secret_keys(LISTING),
            vec![
                SecretKey {
                    grip: "6E0C34FFA6C37EEC3A6C5E23D96477BBF697922B".into(),
                    on_card: false,
                },
                SecretKey {
                    grip: "CARDCARDCARDCARDCARDCARDCARDCARDCARDCARD".into(),
                    on_card: true,
                },
            ]
        );
    }

    #[test]
    fn reads_gpg_agent_keyinfo() {
        let out = "S KEYINFO 6E0C34FFA6C37EEC3A6C5E23D96477BBF697922B D - - 1 P - - -\n\
                   S KEYINFO 2F32B81D3E03B9EBEAED21A44A732E8A4386D644 D - - - C - - -\n\
                   ERR 67108881 No secret key <GPG Agent>\nOK\n";
        assert_eq!(
            parse_keyinfo(out),
            vec![
                KeyInfo {
                    on_card: false,
                    cached: true,
                    protected: true,
                },
                KeyInfo {
                    on_card: false,
                    cached: false,
                    protected: false,
                },
            ]
        );
    }

    #[test]
    fn reads_boolean_gpgconf_options() {
        let off =
            "no-allow-external-cache:8:0:disallow the use of an external password cache:0:0::::\n";
        let on =
            "no-allow-external-cache:8:0:disallow the use of an external password cache:0:0::::1\n";
        assert!(!option_set(off, NO_EXTERNAL_CACHE));
        assert!(option_set(on, NO_EXTERNAL_CACHE));
        assert!(!option_set(on, "no-allow-loopback-pinentry"));
    }

    #[test]
    fn tells_a_wrong_passphrase_from_other_failures() {
        assert!(is_bad_passphrase(
            "[GNUPG:] ERROR pkdecrypt_failed 67108875"
        ));
        assert!(is_bad_passphrase(
            "[GNUPG:] BAD_PASSPHRASE 500CF6655B266CC9"
        ));
        // No pinentry (67108949) and a localized message aren't a wrong passphrase.
        assert!(!is_bad_passphrase(
            "[GNUPG:] ERROR pkdecrypt_failed 67108949"
        ));
        assert!(!is_bad_passphrase(
            "gpg: falha ao decifrar: Frase secreta incorreta"
        ));
        assert_eq!(
            last_gpg_message(
                "[GNUPG:] NO_SECKEY 1\ngpg: decryption failed: No secret key\n[GNUPG:] END_DECRYPTION\n"
            ),
            "gpg: decryption failed: No secret key"
        );
    }

    #[test]
    fn passphrase_debug_hides_the_secret() {
        assert_eq!(
            format!("{:?}", Passphrase::new("hunter2")),
            "Passphrase(..)"
        );
    }
}
