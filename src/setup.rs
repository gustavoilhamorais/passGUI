//! First-run setup: what the onboarding ([`crate::onboarding`]) asks of the system. Finds `pass`
//! (and says how to install it on this distro), looks at pass stores on disk, clones one over SSH
//! while reading which key exchange the connection negotiated, creates a GPG key and a new store,
//! and turns on `pass git`. Everything here blocks; the vault worker runs it.

use crate::unlock::Passphrase;
use crate::vault::PassBackend;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// OpenSSH's hybrid ML-KEM key exchange (OpenSSH 9.9+, the default since 10.0).
pub const MLKEM_KEX: &str = "mlkem768x25519-sha256";

/// The programs passGUI drives.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tools {
    pub pass: bool,
    pub gpg: bool,
    pub git: bool,
}

impl Tools {
    pub fn find() -> Self {
        Self {
            pass: on_path("pass"),
            gpg: on_path("gpg"),
            git: on_path("git"),
        }
    }
}

/// Whether `program` is an executable file in one of the folders spawned tools search: `$PATH`
/// plus [`crate::vault::EXTRA_TOOL_DIRS`] (a Mac app opened from Finder has no Homebrew on `$PATH`).
pub fn on_path(program: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let current = std::env::var_os("PATH");
    let Some(path) = crate::vault::augmented_path(current.clone()).or(current) else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| {
        fs::metadata(dir.join(program))
            .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    })
}

/// How to install `pass` here: the distro's name and the command its package manager takes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallHint {
    /// `PRETTY_NAME` from os-release, or `NAME`, or "Linux".
    pub distro: String,
    /// `None` when the distro isn't one passGUI knows.
    pub command: Option<String>,
}

/// Reads `/etc/os-release` (or `/usr/lib/os-release`, its fallback).
pub fn read_os_release() -> String {
    fs::read_to_string("/etc/os-release")
        .or_else(|_| fs::read_to_string("/usr/lib/os-release"))
        .unwrap_or_default()
}

/// The install command for `pass` on the distro an os-release file describes, matching its
/// `ID` first and then each `ID_LIKE` parent (Pop!_OS is like Ubuntu, which is like Debian).
pub fn install_hint(os_release: &str) -> InstallHint {
    let field = |key: &str| {
        os_release.lines().find_map(|l| {
            let v = l.trim().strip_prefix(key)?.strip_prefix('=')?;
            Some(v.trim().trim_matches('"').trim_matches('\'').to_owned())
        })
    };
    let distro = field("PRETTY_NAME")
        .or_else(|| field("NAME"))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Linux".to_owned());
    let mut ids: Vec<String> = Vec::new();
    ids.extend(field("ID"));
    if let Some(like) = field("ID_LIKE") {
        ids.extend(like.split_whitespace().map(str::to_owned));
    }
    let command = ids.iter().find_map(|id| {
        let id = id.to_ascii_lowercase();
        let cmd = match id.as_str() {
            "debian" | "ubuntu" | "pop" | "linuxmint" | "elementary" | "zorin" | "kali"
            | "raspbian" | "neon" => "sudo apt install pass",
            "fedora" | "rhel" | "centos" | "rocky" | "almalinux" | "nobara" => {
                "sudo dnf install pass"
            }
            "arch" | "manjaro" | "endeavouros" | "garuda" | "artix" | "cachyos" => {
                "sudo pacman -S pass"
            }
            "opensuse" | "opensuse-tumbleweed" | "opensuse-leap" | "suse" | "sles" => {
                "sudo zypper install password-store"
            }
            "alpine" => "sudo apk add pass",
            "void" => "sudo xbps-install -S pass",
            "gentoo" => "sudo emerge --ask app-admin/pass",
            "nixos" => "nix profile install nixpkgs#pass",
            "solus" => "sudo eopkg install password-store",
            "slackware" => "sudo slackpkg install password-store",
            _ => return None,
        };
        Some(cmd.to_owned())
    });
    InstallHint { distro, command }
}

/// `~/...` and a bare `~` against `$HOME`; anything else as typed (trimmed).
pub fn expand_home(path: &str) -> PathBuf {
    let path = path.trim();
    let home = std::env::var("HOME").unwrap_or_default();
    if path == "~" {
        return PathBuf::from(home);
    }
    match path.strip_prefix("~/") {
        Some(rest) if !home.is_empty() => PathBuf::from(home).join(rest),
        _ => PathBuf::from(path),
    }
}

/// `path` with `$HOME` written as `~`.
pub fn tilde(path: &Path) -> String {
    if let Ok(home) = std::env::var("HOME")
        && !home.is_empty()
        && let Ok(rest) = path.strip_prefix(&home)
    {
        return if rest.as_os_str().is_empty() {
            "~".to_owned()
        } else {
            format!("~/{}", rest.display())
        };
    }
    path.display().to_string()
}

/// `path` for a shell line, quoted: `"$HOME/..."` under the home folder (a `~` after `=` isn't
/// expanded by every shell), else single quotes.
pub fn shell_path(path: &Path) -> String {
    match tilde(path).strip_prefix("~/") {
        Some(rest) if !rest.contains(['"', '$', '`', '\\']) => format!("\"$HOME/{rest}\""),
        _ => format!("'{}'", path.display().to_string().replace('\'', r"'\''")),
    }
}

/// `~/.password-store`, where `pass` looks without `PASSWORD_STORE_DIR`.
pub fn default_store_dir() -> PathBuf {
    expand_home("~/.password-store")
}

/// What a folder holds, as a pass store.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StoreInfo {
    pub path: PathBuf,
    pub exists: bool,
    /// Has a `.gpg-id`, so `pass` treats it as a store.
    pub initialized: bool,
    pub entries: usize,
    pub git: bool,
    /// The `.gpg-id` recipients the store encrypts to.
    pub recipients: Vec<String>,
    /// Recipients this computer holds no secret key for: their entries won't decrypt here.
    pub missing_keys: Vec<String>,
}

impl StoreInfo {
    /// Nothing in it yet: a folder to clone or create a store into.
    pub fn is_empty_or_missing(&self) -> bool {
        !self.exists || fs::read_dir(&self.path).is_ok_and(|mut d| d.next().is_none())
    }
}

/// Looks at `path` as a pass store, against `backend`'s GnuPG home.
pub fn inspect_store(backend: &PassBackend, path: &Path) -> StoreInfo {
    let exists = path.is_dir();
    let recipients = crate::unlock::read_gpg_id(path);
    let initialized = path.join(".gpg-id").is_file();
    let entries = if initialized {
        backend
            .with_store(path.to_path_buf())
            .list_entries()
            .map(|e| e.len())
            .unwrap_or(0)
    } else {
        0
    };
    let missing_keys = recipients
        .iter()
        .filter(|r| secret_key_fingerprint(backend, r).is_none())
        .cloned()
        .collect();
    StoreInfo {
        path: path.to_path_buf(),
        exists,
        initialized,
        entries,
        git: path.join(".git").exists(),
        recipients,
        missing_keys,
    }
}

/// The stores worth offering on the "use a vault on this computer" step: `~/.password-store`,
/// `$PASSWORD_STORE_DIR` and the one passGUI has open, each once, initialized ones only.
pub fn find_local_stores(backend: &PassBackend) -> Vec<StoreInfo> {
    let mut paths = vec![default_store_dir()];
    if let Ok(env) = std::env::var("PASSWORD_STORE_DIR")
        && !env.trim().is_empty()
    {
        paths.push(PathBuf::from(env));
    }
    paths.push(backend.store_dir().to_path_buf());
    let mut out: Vec<StoreInfo> = Vec::new();
    for p in paths {
        if out.iter().any(|s| s.path == p) {
            continue;
        }
        let info = inspect_store(backend, &p);
        if info.initialized {
            out.push(info);
        }
    }
    out
}

/// Where a new or cloned store goes by default: `~/.password-store` while it's free, else the
/// first free `~/.password-store-2`, `-3`, ...
pub fn free_store_dir() -> PathBuf {
    let base = default_store_dir();
    let free = |p: &Path| !p.exists() || fs::read_dir(p).is_ok_and(|mut d| d.next().is_none());
    if free(&base) {
        return base;
    }
    (2..100)
        .map(|n| PathBuf::from(format!("{}-{n}", base.display())))
        .find(|p| free(p))
        .unwrap_or(base)
}

// --- SSH ---------------------------------------------------------------------------------

/// The SSH endpoint of a git remote URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SshTarget {
    pub user: Option<String>,
    pub host: String,
    pub port: Option<u16>,
}

impl SshTarget {
    /// Arguments that make `ssh` address this endpoint: `[-p port] [user@]host`.
    pub fn ssh_args(&self) -> Vec<String> {
        let mut args = Vec::new();
        if let Some(port) = self.port {
            args.push("-p".to_owned());
            args.push(port.to_string());
        }
        args.push(match &self.user {
            Some(u) => format!("{u}@{}", self.host),
            None => self.host.clone(),
        });
        args
    }
}

/// The SSH endpoint of `url`: `ssh://[user@]host[:port]/path` (also `git+ssh://` and
/// `ssh+git://`) or scp-like `[user@]host:path`. `None` for other URLs (https, file, a path).
pub fn parse_ssh_url(url: &str) -> Option<SshTarget> {
    let url = url.trim();
    let split_user = |s: &str| match s.rsplit_once('@') {
        Some((u, h)) if !u.is_empty() => (Some(u.to_owned()), h.to_owned()),
        _ => (None, s.trim_start_matches('@').to_owned()),
    };
    for scheme in ["ssh://", "git+ssh://", "ssh+git://"] {
        if let Some(rest) = url.strip_prefix(scheme) {
            let authority = rest.split('/').next().unwrap_or("");
            let (user, hostport) = split_user(authority);
            let (host, port) = match hostport.strip_prefix('[') {
                // [v6]:port
                Some(v6) => {
                    let (h, tail) = v6.split_once(']')?;
                    (
                        h.to_owned(),
                        tail.strip_prefix(':').and_then(|p| p.parse().ok()),
                    )
                }
                None => match hostport.rsplit_once(':') {
                    Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty() => {
                        (h.to_owned(), p.parse().ok())
                    }
                    _ => (hostport.clone(), None),
                },
            };
            return (!host.is_empty()).then_some(SshTarget { user, host, port });
        }
    }
    if url.contains("://") {
        return None;
    }
    // scp-like: a colon before the first slash, and not a Windows drive letter or a path.
    let (authority, path) = url.split_once(':')?;
    if authority.is_empty() || authority.contains('/') || path.is_empty() {
        return None;
    }
    let (user, host) = split_user(authority);
    (!host.is_empty()).then_some(SshTarget {
        user,
        host,
        port: None,
    })
}

/// The key exchange `ssh -v` reports agreeing on (`debug1: kex: algorithm: ...`).
pub fn negotiated_kex(ssh_verbose: &str) -> Option<String> {
    ssh_verbose.lines().find_map(|l| {
        let rest = l.split("kex: algorithm: ").nth(1)?;
        Some(rest.split_whitespace().next()?.to_owned())
    })
}

/// What this computer's ssh can do about ML-KEM, and for one host.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SshClient {
    /// `ssh -V`, e.g. `OpenSSH_9.6p1 Ubuntu-3ubuntu13.5, OpenSSL 3.0.13 30 Jan 2024`.
    pub version: String,
    /// `ssh -Q kex` lists [`MLKEM_KEX`].
    pub supports_mlkem: bool,
    /// `ssh -G` for the host puts [`MLKEM_KEX`] in its `kexalgorithms`.
    pub offers_mlkem: bool,
}

impl SshClient {
    pub fn probe(target: Option<&SshTarget>) -> Self {
        let run = |args: &[String]| {
            Command::new("ssh")
                .args(args)
                .stdin(Stdio::null())
                .output()
                .ok()
        };
        let version = run(&["-V".to_owned()])
            .map(|o| {
                let text = if o.stderr.is_empty() {
                    o.stdout
                } else {
                    o.stderr
                };
                String::from_utf8_lossy(&text).trim().to_owned()
            })
            .unwrap_or_default();
        let supports_mlkem = run(&["-Q".to_owned(), "kex".to_owned()]).is_some_and(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .any(|l| l.trim() == MLKEM_KEX)
        });
        let offers_mlkem = target
            .and_then(|t| {
                let mut args = vec!["-G".to_owned()];
                args.extend(t.ssh_args());
                run(&args)
            })
            .is_some_and(|o| {
                String::from_utf8_lossy(&o.stdout).lines().any(|l| {
                    l.strip_prefix("kexalgorithms ")
                        .is_some_and(|algs| algs.split(',').any(|a| a == MLKEM_KEX))
                })
            });
        Self {
            version,
            supports_mlkem,
            offers_mlkem,
        }
    }

    /// The OpenSSH release, `OpenSSH_9.6p1` -> `9.6p1`.
    pub fn short_version(&self) -> &str {
        self.version
            .split([' ', ','])
            .next()
            .and_then(|v| v.strip_prefix("OpenSSH_"))
            .unwrap_or("")
    }
}

/// What to tell the user about the key exchange a connection used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KexAdvice {
    /// ML-KEM was used: nothing to do.
    MlKem,
    /// This computer's ssh predates ML-KEM (OpenSSH < 9.9).
    UpgradeClient,
    /// ssh supports ML-KEM but doesn't offer it to this host: `snippet` for `~/.ssh/config`.
    EnableInConfig { snippet: String },
    /// ssh offered ML-KEM and the server picked something else: it doesn't support it.
    UpgradeServer,
}

/// Advice for a connection that negotiated `kex` (`None` when ssh never got that far).
pub fn kex_advice(kex: Option<&str>, client: &SshClient, target: &SshTarget) -> Option<KexAdvice> {
    let kex = kex?;
    Some(if kex.contains("mlkem") {
        KexAdvice::MlKem
    } else if !client.supports_mlkem {
        KexAdvice::UpgradeClient
    } else if client.offers_mlkem {
        KexAdvice::UpgradeServer
    } else {
        KexAdvice::EnableInConfig {
            snippet: ssh_config_snippet(&target.host),
        }
    })
}

/// A `~/.ssh/config` block that puts ML-KEM first for `host` and keeps ssh's other defaults.
pub fn ssh_config_snippet(host: &str) -> String {
    format!("Host {host}\n    KexAlgorithms ^{MLKEM_KEX}")
}

/// The key exchange's family, for display: post-quantum or classical.
pub fn kex_is_post_quantum(kex: &str) -> bool {
    kex.contains("mlkem") || kex.contains("sntrup")
}

/// What reaching a remote showed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteReport {
    /// `None` for a remote that isn't SSH (https, a path): no key exchange to judge.
    pub target: Option<SshTarget>,
    pub client: SshClient,
    pub kex: Option<String>,
    pub advice: Option<KexAdvice>,
    /// `Ok(())` when git reached the repository.
    pub result: Result<(), String>,
}

impl Default for RemoteReport {
    fn default() -> Self {
        Self {
            target: None,
            client: SshClient::default(),
            kex: None,
            advice: None,
            result: Ok(()),
        }
    }
}

/// `git` with an ssh that reports its key exchange, never prompts, and gives up on a host it
/// can't reach in 10 seconds.
fn git_cmd() -> Command {
    let mut cmd = Command::new("git");
    cmd.env(
        "GIT_SSH_COMMAND",
        "ssh -v -o BatchMode=yes -o ConnectTimeout=10",
    )
    .env("GIT_TERMINAL_PROMPT", "0")
    .stdin(Stdio::null());
    cmd
}

fn report(url: &str, output: std::io::Result<Output>) -> RemoteReport {
    let target = parse_ssh_url(url);
    let client = SshClient::probe(target.as_ref());
    let (kex, result) = match output {
        Ok(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let kex = negotiated_kex(&stderr);
            let result = if out.status.success() {
                Ok(())
            } else {
                Err(friendly_git_error(&stderr, target.as_ref()))
            };
            (kex, result)
        }
        Err(e) => (None, Err(format!("couldn't run git: {e}"))),
    };
    let advice = target
        .as_ref()
        .and_then(|t| kex_advice(kex.as_deref(), &client, t));
    RemoteReport {
        target,
        client,
        kex,
        advice,
        result,
    }
}

/// Checks that git can reach the repository at `url` (`git ls-remote`).
pub fn test_remote(url: &str) -> RemoteReport {
    let out = git_cmd().args(["ls-remote", "--", url.trim()]).output();
    report(url, out)
}

/// Clones the store at `url` into `dest`, which has to be empty or missing. A clone that turns
/// out not to be a pass store (no `.gpg-id`) is removed again.
pub fn clone_store(
    backend: &PassBackend,
    url: &str,
    dest: &Path,
) -> (RemoteReport, Result<StoreInfo, String>) {
    let before = inspect_store(backend, dest);
    if !before.is_empty_or_missing() {
        let err = format!(
            "{} already has files in it. Pick an empty folder.",
            tilde(dest)
        );
        return (RemoteReport::default(), Err(err));
    }
    let out = git_cmd()
        .arg("clone")
        .arg("--")
        .arg(url.trim())
        .arg(dest)
        .output();
    let rep = report(url, out);
    if let Err(e) = &rep.result {
        return (rep.clone(), Err(e.clone()));
    }
    let info = inspect_store(backend, dest);
    if !info.initialized {
        // It was empty or missing before the clone, so everything in it is the clone's.
        if before.exists {
            if let Ok(dir) = fs::read_dir(dest) {
                for e in dir.flatten() {
                    let p = e.path();
                    let _ = if p.is_dir() {
                        fs::remove_dir_all(&p)
                    } else {
                        fs::remove_file(&p)
                    };
                }
            }
        } else {
            let _ = fs::remove_dir_all(dest);
        }
        let err = "That repository isn't a pass vault: it has no .gpg-id at its top.".to_owned();
        return (rep, Err(err));
    }
    (rep, Ok(info))
}

/// git's (and ssh's) complaint, minus `ssh -v`'s debug lines, said plainly where it's a common one.
pub fn friendly_git_error(stderr: &str, target: Option<&SshTarget>) -> String {
    let host = target.map(|t| t.host.as_str()).unwrap_or("the server");
    let has = |needle: &str| stderr.contains(needle);
    if has("Host key verification failed") || has("No ED25519 host key is known") {
        let login = target
            .map(|t| t.ssh_args().join(" "))
            .unwrap_or_else(|| host.to_owned());
        return format!(
            "{host}'s host key isn't known yet. Connect once in a terminal (ssh {login}) to check and trust it, then try again."
        );
    }
    if has("REMOTE HOST IDENTIFICATION HAS CHANGED") {
        return format!(
            "{host}'s host key has changed since you last connected. That can mean an attack: check with its admin before trusting the new key."
        );
    }
    if has("Permission denied") {
        return format!(
            "{host} refused your SSH key. Check that your public key is authorized there (ssh-add -l lists the keys loaded)."
        );
    }
    if has("Could not resolve hostname") {
        return format!("Couldn't find a host called {host}. Check the address.");
    }
    if has("Connection refused") || has("Connection timed out") || has("No route to host") {
        return format!("Couldn't reach {host}. Check the address and that SSH runs there.");
    }
    if has("does not appear to be a git repository") || has("Repository not found") {
        return "There's no git repository at that path.".to_owned();
    }
    stderr
        .lines()
        .map(str::trim)
        .rfind(|l| {
            !l.is_empty()
                && !l.starts_with("debug")
                && !l.starts_with("OpenSSH_")
                && !l.starts_with("Cloning into")
                && !l.starts_with("Transferred:")
                && !l.starts_with("Bytes per second")
        })
        .map(|l| l.trim_start_matches("fatal: ").to_owned())
        .unwrap_or_else(|| "git couldn't reach the repository.".to_owned())
}

// --- GPG key and new store ---------------------------------------------------------------

/// Loosely an e-mail address: something@something, without spaces or the characters a GPG
/// user ID gives meaning to.
pub fn valid_email(email: &str) -> bool {
    let e = email.trim();
    match e.split_once('@') {
        Some((local, domain)) => {
            !local.is_empty()
                && !domain.is_empty()
                && !domain.contains('@')
                && !e
                    .chars()
                    .any(|c| c.is_whitespace() || "<>()\"'".contains(c))
        }
        None => false,
    }
}

/// The fingerprint of a secret key on this computer whose user ID holds `id` (an e-mail address,
/// a fingerprint, a key ID), if there is one.
pub fn secret_key_fingerprint(backend: &PassBackend, id: &str) -> Option<String> {
    let out = backend
        .gpg_cmd("gpg")
        .args(["--batch", "--with-colons", "--list-secret-keys", "--", id])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut lines = text.lines().skip_while(|l| !l.starts_with("sec:"));
    lines.find_map(|l| {
        let f = l.strip_prefix("fpr:")?;
        Some(f.split(':').nth(8)?.to_owned()).filter(|s| !s.is_empty())
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CreateError {
    /// A secret key for that e-mail is already here, with this fingerprint: use it instead?
    KeyExists(String),
    Failed(String),
}

impl std::fmt::Display for CreateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::KeyExists(fpr) => write!(f, "a key for that e-mail already exists ({fpr})"),
            Self::Failed(e) => f.write_str(e),
        }
    }
}

/// A store made by [`create_store`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreatedStore {
    pub store: StoreInfo,
    pub fingerprint: String,
    /// The key was made now (not an existing one reused).
    pub new_key: bool,
}

/// Creates a GPG key for `email` (Ed25519 signing, Curve25519 encryption, no expiry) protected
/// by `passphrase` (none when it's empty) and a pass store in `dest` encrypted to it. With
/// `reuse_existing`, uses the secret key already here for `email` instead.
pub fn create_store(
    backend: &PassBackend,
    email: &str,
    passphrase: &Passphrase,
    dest: &Path,
    reuse_existing: bool,
) -> Result<CreatedStore, CreateError> {
    let email = email.trim();
    let existing = secret_key_fingerprint(backend, email);
    let (fingerprint, new_key) = match existing {
        Some(fpr) if reuse_existing => (fpr, false),
        Some(fpr) => return Err(CreateError::KeyExists(fpr)),
        None => (
            create_key(backend, email, passphrase).map_err(CreateError::Failed)?,
            true,
        ),
    };
    init_store(backend, dest, &fingerprint).map_err(CreateError::Failed)?;
    Ok(CreatedStore {
        store: inspect_store(backend, dest),
        fingerprint,
        new_key,
    })
}

/// `gpg --quick-gen-key` for `email`; the passphrase goes through stdin, never the command line.
fn create_key(
    backend: &PassBackend,
    email: &str,
    passphrase: &Passphrase,
) -> Result<String, String> {
    let mut cmd = backend.gpg_cmd("gpg");
    cmd.args(["--batch", "--pinentry-mode", "loopback", "--status-fd", "1"]);
    let empty = passphrase.as_str().is_empty();
    if empty {
        // gpg's documented way to make a key without protection.
        cmd.args(["--passphrase", ""]);
    } else {
        cmd.args(["--passphrase-fd", "0"]);
    }
    cmd.args([
        "--quick-gen-key",
        "--",
        email,
        "future-default",
        "default",
        "never",
    ])
    .stdin(if empty { Stdio::null() } else { Stdio::piped() })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("couldn't run gpg: {e}"))?;
    if !empty && let Some(mut stdin) = child.stdin.take() {
        let mut line = zeroize::Zeroizing::new(passphrase.as_str().to_owned());
        line.push('\n');
        stdin
            .write_all(line.as_bytes())
            .map_err(|e| format!("couldn't hand gpg the passphrase: {e}"))?;
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("gpg failed: {e}"))?;
    let status = String::from_utf8_lossy(&out.stdout);
    let created = status.lines().find_map(|l| {
        let rest = l.strip_prefix("[GNUPG:] KEY_CREATED ")?;
        rest.split_whitespace().nth(1).map(str::to_owned)
    });
    match created {
        Some(fpr) if out.status.success() => Ok(fpr),
        _ => Err(last_line(&out.stderr, "gpg couldn't create the key")),
    }
}

/// `pass init <key>` in `dest`.
pub fn init_store(backend: &PassBackend, dest: &Path, key: &str) -> Result<(), String> {
    let out = pass_in(backend, dest)
        .args(["init", "--", key])
        .output()
        .map_err(|e| format!("couldn't run pass: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(last_line(&out.stderr, "pass init failed"))
    }
}

/// `pass git init` in `store`. When git has no identity to commit with, the commits use
/// `email` (or the store's first recipient) and the store's repository keeps it.
pub fn git_init(backend: &PassBackend, store: &Path, email: Option<&str>) -> Result<(), String> {
    let has_identity = Command::new("git")
        .args(["config", "--get", "user.email"])
        .current_dir(store)
        .stdin(Stdio::null())
        .output()
        .is_ok_and(|o| o.status.success() && !o.stdout.trim_ascii().is_empty());
    let fallback = email
        .map(str::to_owned)
        .or_else(|| {
            crate::unlock::read_gpg_id(store)
                .into_iter()
                .find(|r| r.contains('@'))
        })
        .unwrap_or_else(|| "passgui@localhost".to_owned());
    let name = fallback.split('@').next().unwrap_or("passGUI").to_owned();

    let mut cmd = pass_in(backend, store);
    cmd.args(["git", "init"]);
    if !has_identity {
        cmd.env("GIT_AUTHOR_NAME", &name)
            .env("GIT_AUTHOR_EMAIL", &fallback)
            .env("GIT_COMMITTER_NAME", &name)
            .env("GIT_COMMITTER_EMAIL", &fallback);
    }
    let out = cmd
        .output()
        .map_err(|e| format!("couldn't run pass: {e}"))?;
    if !out.status.success() {
        return Err(last_line(&out.stderr, "pass git init failed"));
    }
    if !has_identity {
        for (k, v) in [("user.email", &fallback), ("user.name", &name)] {
            let _ = pass_in(backend, store)
                .args(["git", "config", k, v])
                .output();
        }
    }
    Ok(())
}

fn pass_in(backend: &PassBackend, store: &Path) -> Command {
    let mut cmd = backend.gpg_cmd("pass");
    cmd.env("PASSWORD_STORE_DIR", store).stdin(Stdio::null());
    cmd
}

fn last_line(stderr: &[u8], fallback: &str) -> String {
    String::from_utf8_lossy(stderr)
        .lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty())
        .map(|l| {
            l.trim_start_matches("gpg: ")
                .trim_start_matches("Error: ")
                .to_owned()
        })
        .unwrap_or_else(|| fallback.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_hint_follows_id_then_id_like() {
        let pop = "NAME=\"Pop!_OS\"\nPRETTY_NAME=\"Pop!_OS 24.04 LTS\"\nID=pop\nID_LIKE=\"ubuntu debian\"\n";
        assert_eq!(
            install_hint(pop),
            InstallHint {
                distro: "Pop!_OS 24.04 LTS".into(),
                command: Some("sudo apt install pass".into()),
            }
        );
        let fedora = "NAME=\"Fedora Linux\"\nID=fedora\n";
        assert_eq!(
            install_hint(fedora).command.as_deref(),
            Some("sudo dnf install pass")
        );
        assert_eq!(install_hint(fedora).distro, "Fedora Linux");
        let tumbleweed = "ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\n";
        assert_eq!(
            install_hint(tumbleweed).command.as_deref(),
            Some("sudo zypper install password-store")
        );
        let derivative = "ID=garbage\nID_LIKE=arch\n";
        assert_eq!(
            install_hint(derivative).command.as_deref(),
            Some("sudo pacman -S pass")
        );
        let unknown = install_hint("ID=plan9\n");
        assert_eq!(unknown.command, None);
        assert_eq!(unknown.distro, "Linux");
    }

    #[test]
    fn ssh_urls_parse_and_others_dont() {
        let t = |user: Option<&str>, host: &str, port: Option<u16>| SshTarget {
            user: user.map(str::to_owned),
            host: host.to_owned(),
            port,
        };
        assert_eq!(
            parse_ssh_url("git@github.com:me/pass.git"),
            Some(t(Some("git"), "github.com", None))
        );
        assert_eq!(
            parse_ssh_url("ssh://me@vault.example.org:2222/~/pass.git"),
            Some(t(Some("me"), "vault.example.org", Some(2222)))
        );
        assert_eq!(
            parse_ssh_url("ssh://box/srv/pass"),
            Some(t(None, "box", None))
        );
        assert_eq!(
            parse_ssh_url("ssh://u@[::1]:22/x"),
            Some(t(Some("u"), "::1", Some(22)))
        );
        assert_eq!(
            parse_ssh_url("server:pass.git"),
            Some(t(None, "server", None))
        );
        assert_eq!(parse_ssh_url("https://example.org/pass.git"), None);
        assert_eq!(parse_ssh_url("file:///srv/pass.git"), None);
        assert_eq!(parse_ssh_url("/srv/pass.git"), None);
        assert_eq!(parse_ssh_url("./a:b"), None);
        assert_eq!(
            t(Some("me"), "h", Some(2222)).ssh_args(),
            vec!["-p", "2222", "me@h"]
        );
    }

    #[test]
    fn negotiated_kex_is_read_from_ssh_debug_output() {
        let log = "OpenSSH_9.6p1 Ubuntu-3ubuntu13.5, OpenSSL 3.0.13 30 Jan 2024\n\
                   debug1: Connecting to box [127.0.0.1] port 22.\n\
                   debug1: kex: algorithm: sntrup761x25519-sha512@openssh.com\n\
                   debug1: kex: host key algorithm: ssh-ed25519\n";
        assert_eq!(
            negotiated_kex(log).as_deref(),
            Some("sntrup761x25519-sha512@openssh.com")
        );
        assert_eq!(
            negotiated_kex("debug1: kex: algorithm: mlkem768x25519-sha256\r\n").as_deref(),
            Some(MLKEM_KEX)
        );
        assert_eq!(negotiated_kex("ssh: Could not resolve hostname x"), None);
    }

    #[test]
    fn kex_advice_points_at_whoever_lacks_ml_kem() {
        let target = parse_ssh_url("git@vault.example.org:pass.git").unwrap();
        let old = SshClient {
            version: "OpenSSH_9.6p1".into(),
            supports_mlkem: false,
            offers_mlkem: false,
        };
        let capable_off = SshClient {
            supports_mlkem: true,
            ..old.clone()
        };
        let capable_on = SshClient {
            supports_mlkem: true,
            offers_mlkem: true,
            ..old.clone()
        };
        assert_eq!(old.short_version(), "9.6p1");
        assert_eq!(kex_advice(None, &old, &target), None);
        assert_eq!(
            kex_advice(Some(MLKEM_KEX), &capable_on, &target),
            Some(KexAdvice::MlKem)
        );
        assert_eq!(
            kex_advice(Some("curve25519-sha256"), &old, &target),
            Some(KexAdvice::UpgradeClient)
        );
        assert_eq!(
            kex_advice(Some("curve25519-sha256"), &capable_on, &target),
            Some(KexAdvice::UpgradeServer)
        );
        assert_eq!(
            kex_advice(
                Some("sntrup761x25519-sha512@openssh.com"),
                &capable_off,
                &target
            ),
            Some(KexAdvice::EnableInConfig {
                snippet: "Host vault.example.org\n    KexAlgorithms ^mlkem768x25519-sha256".into()
            })
        );
        assert!(kex_is_post_quantum("sntrup761x25519-sha512@openssh.com"));
        assert!(!kex_is_post_quantum("curve25519-sha256"));
    }

    #[test]
    fn git_errors_read_plainly() {
        let target = parse_ssh_url("git@vault.example.org:pass.git");
        let e = friendly_git_error(
            "debug1: Connecting\nHost key verification failed.\nfatal: Could not read from remote repository.",
            target.as_ref(),
        );
        assert!(e.contains("host key isn't known"), "{e}");
        assert!(e.contains("ssh git@vault.example.org"), "{e}");
        let e = friendly_git_error(
            "git@vault.example.org: Permission denied (publickey).",
            target.as_ref(),
        );
        assert!(e.contains("refused your SSH key"), "{e}");
        let e = friendly_git_error("debug1: x\nfatal: something odd happened\n", None);
        assert_eq!(e, "something odd happened");
    }

    #[test]
    fn emails_and_home_paths() {
        assert!(valid_email("me@example.org"));
        assert!(valid_email(" me@localhost "));
        assert!(!valid_email("me"));
        assert!(!valid_email("me@"));
        assert!(!valid_email("a b@example.org"));
        assert!(!valid_email("Me <me@example.org>"));
        let home = std::env::var("HOME").unwrap();
        assert_eq!(
            expand_home("~/.password-store"),
            PathBuf::from(&home).join(".password-store")
        );
        assert_eq!(expand_home("/srv/pass"), PathBuf::from("/srv/pass"));
        assert_eq!(tilde(&PathBuf::from(&home).join("x")), "~/x");
        assert_eq!(tilde(Path::new("/srv/pass")), "/srv/pass");
        assert_eq!(
            shell_path(&PathBuf::from(&home).join(".password-store-2")),
            "\"$HOME/.password-store-2\""
        );
        assert_eq!(shell_path(Path::new("/srv/my pass")), "'/srv/my pass'");
        assert_eq!(shell_path(Path::new("/srv/it's")), r"'/srv/it'\''s'");
    }
}
