#![forbid(unsafe_code)]

use passgui::pass_format::{EntryKind, ParsedEntry};
use passgui::totp::TotpConfig;
use passgui::vault::{PassBackend, SortMode, build_folder_tree, filter_and_sort_entries};
use std::io::Write;
use std::process::{Command, Stdio};
use tempfile::TempDir;

struct TestVault {
    _root: TempDir,
    backend: PassBackend,
}

impl TestVault {
    fn create() -> Self {
        let root = TempDir::new().expect("create temp dir");
        let gnupg = root.path().join("gnupg");
        let store = root.path().join("store");
        std::fs::create_dir_all(&gnupg).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&gnupg, std::fs::Permissions::from_mode(0o700)).unwrap();
        }

        // Generate an ephemeral passwordless GPG key for isolated E2E testing.
        let batch = "\
%echo Generating ephemeral test key
Key-Type: RSA
Key-Length: 2048
Name-Real: PassGUI Test
Name-Email: test@example.invalid
Expire-Date: 0
%no-protection
%commit
";
        let mut child = Command::new("gpg")
            .env("GNUPGHOME", &gnupg)
            .args(["--batch", "--gen-key"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn gpg --gen-key");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(batch.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "gpg --gen-key failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );

        // Initialize pass store and git repo.
        let init = Command::new("pass")
            .env("GNUPGHOME", &gnupg)
            .env("PASSWORD_STORE_DIR", &store)
            .args(["init", "test@example.invalid"])
            .output()
            .expect("run pass init");
        assert!(
            init.status.success(),
            "pass init failed: {}",
            String::from_utf8_lossy(&init.stderr)
        );

        let git_init = Command::new("pass")
            .env("GNUPGHOME", &gnupg)
            .env("PASSWORD_STORE_DIR", &store)
            .args(["git", "init"])
            .output()
            .expect("run pass git init");
        assert!(
            git_init.status.success(),
            "pass git init failed: {}",
            String::from_utf8_lossy(&git_init.stderr)
        );
        // Set local git user inside the temp store so pass auto-commits work.
        let _ = Command::new("git")
            .current_dir(&store)
            .args(["config", "user.name", "PassGUI Test"])
            .status();
        let _ = Command::new("git")
            .current_dir(&store)
            .args(["config", "user.email", "test@example.invalid"])
            .status();

        let backend = PassBackend::new(store, Some(gnupg));
        Self {
            _root: root,
            backend,
        }
    }
}

#[test]
fn full_pass_cli_crud_totp_grep_and_git_e2e() {
    let vault = TestVault::create();
    let b = &vault.backend;

    // 1. Empty vault lists 0 entries.
    assert!(b.list_entries().unwrap().is_empty());
    assert!(b.git_status().is_repo);

    // 2. Insert Login with TOTP, Card, SSH Key, and Note.
    let login_raw = "Sup3r-S3cret!Pass\nlogin: demo@example.org\nurl: https://portal.example.org\notpauth://totp/Portal:demo?secret=JBSWY3DPEHPK3PXP&issuer=Portal\nnotes:\nWork portal account\n";
    b.insert_multiline("work/acme-portal", login_raw, false)
        .unwrap();

    let card_raw = "4111111111111111\ncardholderName: Demo User\nbrand: Visa\nexpMonth: 12\nexpYear: 2029\ncode: 999\n";
    b.insert_multiline("finance/sample-card", card_raw, false)
        .unwrap();

    let note_raw = "\nnotes:\nRecovery phrase placeholder\n";
    b.insert_multiline("notes/recovery", note_raw, false)
        .unwrap();

    // 3. Zero-decryption index and folder tree.
    let entries = b.list_entries().unwrap();
    assert_eq!(entries.len(), 3);
    let folders = build_folder_tree(&entries);
    assert_eq!(folders.len(), 3);
    let work_only = filter_and_sort_entries(&entries, Some("work"), "", SortMode::NameAsc);
    assert_eq!(work_only.len(), 1);

    // 4. Decrypt and verify structured parsing + live TOTP.
    let decrypted = b.show("work/acme-portal").unwrap();
    let parsed = ParsedEntry::parse(&decrypted);
    assert_eq!(parsed.kind, EntryKind::Login);
    assert_eq!(parsed.secret.as_str(), "Sup3r-S3cret!Pass");
    assert_eq!(parsed.username.as_deref(), Some("demo@example.org"));
    let totp_cfg = TotpConfig::parse(parsed.totp.as_deref().unwrap()).unwrap();
    let code = totp_cfg.generate_now();
    assert_eq!(code.code.len(), 6);

    // 5. Edit existing entry with force=true.
    let updated = "R0tated-Pass#2026\nlogin: demo@example.org\nurl: https://portal.example.org\n";
    b.insert_multiline("work/acme-portal", updated, true)
        .unwrap();
    let re_read = ParsedEntry::parse(&b.show("work/acme-portal").unwrap());
    assert_eq!(re_read.secret.as_str(), "R0tated-Pass#2026");

    // 6. Duplicate and Rename.
    b.copy_entry("work/acme-portal", "work/acme-portal-backup")
        .unwrap();
    b.move_entry("work/acme-portal-backup", "archive/acme-old")
        .unwrap();
    assert_eq!(b.list_entries().unwrap().len(), 4);

    // 7. Deep search via pass grep.
    let matches = b.grep("Recovery phrase").unwrap();
    assert!(
        matches.iter().any(|m| m.path == "notes/recovery"),
        "expected notes/recovery in grep matches: {matches:?}"
    );

    // 8. Delete entry.
    b.remove_entry("archive/acme-old").unwrap();
    assert_eq!(b.list_entries().unwrap().len(), 3);

    // 9. Lock GPG agent succeeds.
    b.lock_gpg_agent().unwrap();
}
