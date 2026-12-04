#![forbid(unsafe_code)]

//! The unlock checks against a real gpg and gpg-agent, in a throwaway GNUPGHOME.

use passgui::unlock::{self, Passphrase, UnlockError, UnlockMode};
use passgui::vault::PassBackend;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use tempfile::TempDir;

const PASS: &str = "correct horse battery";

/// A pass store whose ed25519/cv25519 key has `passphrase` (or none).
fn store_with_key(passphrase: Option<&str>) -> (TempDir, PassBackend) {
    let root = TempDir::new().expect("tempdir");
    let gnupg = root.path().join("gnupg");
    let store = root.path().join("store");
    std::fs::create_dir_all(&gnupg).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&gnupg, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let protection = match passphrase {
        Some(p) => format!("Passphrase: {p}"),
        None => "%no-protection".to_owned(),
    };
    let batch = format!(
        "Key-Type: EDDSA\nKey-Curve: ed25519\nKey-Usage: sign\nSubkey-Type: ECDH\n\
         Subkey-Curve: cv25519\nSubkey-Usage: encrypt\nName-Real: Unlock Test\n\
         Name-Email: unlock-test@example.invalid\nExpire-Date: 0\n{protection}\n%commit\n"
    );
    let mut child = Command::new("gpg")
        .env("GNUPGHOME", &gnupg)
        .args(["--batch", "--pinentry-mode", "loopback", "--gen-key"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(batch.as_bytes())
        .unwrap();
    assert!(child.wait_with_output().unwrap().status.success());
    assert!(
        Command::new("pass")
            .env("GNUPGHOME", &gnupg)
            .env("PASSWORD_STORE_DIR", &store)
            .args(["init", "unlock-test@example.invalid"])
            .output()
            .unwrap()
            .status
            .success()
    );
    let backend = PassBackend::new(store, Some(gnupg));
    backend
        .insert_multiline("work/acme", "S3cret!\nlogin: alice\n", false)
        .unwrap();
    (root, backend)
}

fn agent_conf(root: &Path) -> String {
    std::fs::read_to_string(root.join("gnupg").join("gpg-agent.conf")).unwrap_or_default()
}

#[test]
fn a_key_with_a_passphrase_locks_behind_passgui() {
    let (_tmp, backend) = store_with_key(Some(PASS));
    let st = unlock::status(&backend);
    assert_eq!(st.mode, UnlockMode::Passphrase);
    assert_eq!(
        st.recipients,
        vec!["unlock-test@example.invalid".to_owned()]
    );
    assert_eq!(st.keygrips.len(), 1, "one encryption subkey");

    assert_eq!(
        unlock::verify(&backend, &st, &Passphrase::new("wrong")),
        Err(UnlockError::WrongPassphrase)
    );
    assert!(!unlock::is_cached(&backend, &st.keygrips));

    assert_eq!(
        unlock::verify(&backend, &st, &Passphrase::new(PASS)),
        Ok(())
    );
    assert!(
        unlock::is_cached(&backend, &st.keygrips),
        "the right passphrase stays cached in gpg-agent"
    );
    assert!(backend.show("work/acme").unwrap().starts_with("S3cret!"));

    // A cached passphrase must not let a wrong guess through.
    assert_eq!(
        unlock::verify(&backend, &st, &Passphrase::new("wrong")),
        Err(UnlockError::WrongPassphrase)
    );
    assert!(!unlock::is_cached(&backend, &st.keygrips));

    unlock::verify(&backend, &st, &Passphrase::new(PASS)).unwrap();
    backend.lock_gpg_agent().unwrap();
    assert!(
        !unlock::is_cached(&backend, &st.keygrips),
        "locking flushes gpg-agent"
    );
}

#[test]
fn a_key_without_a_passphrase_has_nothing_to_ask() {
    let (_tmp, backend) = store_with_key(None);
    assert_eq!(unlock::status(&backend).mode, UnlockMode::NoPassphrase);
}

#[test]
fn a_store_without_a_secret_key_here_is_unknown() {
    let (_tmp, backend) = store_with_key(Some(PASS));
    std::fs::write(
        backend.store_dir().join(".gpg-id"),
        "nobody@example.invalid\n",
    )
    .unwrap();
    let st = unlock::status(&backend);
    assert_eq!(st.mode, UnlockMode::Unknown);
    assert!(st.keygrips.is_empty());
}

#[test]
fn requiring_the_passphrase_checks_it_before_turning_the_keyring_cache_off() {
    let (tmp, backend) = store_with_key(Some(PASS));
    let st = unlock::status(&backend);

    assert_eq!(
        unlock::require_passphrase(&backend, &st, &Passphrase::new("wrong")),
        Err(UnlockError::WrongPassphrase)
    );
    assert!(
        !agent_conf(tmp.path()).contains("no-allow-external-cache"),
        "a wrong passphrase changed gpg-agent.conf"
    );

    assert_eq!(
        unlock::require_passphrase(&backend, &st, &Passphrase::new(PASS)),
        Ok(())
    );
    assert!(agent_conf(tmp.path()).contains("no-allow-external-cache"));
    assert!(
        unlock::is_cached(&backend, &st.keygrips),
        "the vault stays open after the change"
    );
    assert_eq!(unlock::status(&backend).mode, UnlockMode::Passphrase);
}

/// The keyring path against a real Secret Service. Opt-in: it needs a session bus with an
/// unlocked keyring and `secret-tool`, so run it inside a throwaway one, for example:
///
/// ```sh
/// dbus-run-session -- sh -c 'echo -n pw | gnome-keyring-daemon --unlock --components=secrets \
///   && PASSGUI_KEYRING_E2E=1 cargo test --test unlock_e2e -- --ignored'
/// ```
#[test]
#[ignore = "needs a session bus with an unlocked Secret Service (PASSGUI_KEYRING_E2E=1)"]
fn a_passphrase_saved_in_the_keyring_is_found_and_removed() {
    if std::env::var_os("PASSGUI_KEYRING_E2E").is_none() {
        return;
    }
    let (tmp, backend) = store_with_key(Some(PASS));
    let grip = unlock::status(&backend).keygrips[0].clone();
    let keygrip = format!("n/{grip}");

    // What pinentry-gnome3 stores when "Save in password manager" is ticked.
    let mut child = Command::new("secret-tool")
        .args([
            "store",
            "--label",
            &format!("GnuPG: {keygrip}"),
            "xdg:schema",
            "org.gnupg.Passphrase",
            "keygrip",
            &keygrip,
            "stored-by",
            "GnuPG Pinentry",
        ])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(PASS.as_bytes())
        .unwrap();
    assert!(child.wait().unwrap().success());
    let saved = || {
        let out = Command::new("secret-tool")
            .args([
                "lookup",
                "xdg:schema",
                "org.gnupg.Passphrase",
                "keygrip",
                &keygrip,
            ])
            .output()
            .unwrap();
        out.status.success() && !out.stdout.is_empty()
    };
    assert!(saved());

    let st = unlock::status(&backend);
    assert_eq!(st.mode, UnlockMode::Keyring);

    assert_eq!(
        unlock::require_passphrase(&backend, &st, &Passphrase::new("wrong")),
        Err(UnlockError::WrongPassphrase)
    );
    assert!(saved(), "a wrong passphrase deleted the keyring copy");

    assert_eq!(
        unlock::require_passphrase(&backend, &st, &Passphrase::new(PASS)),
        Ok(())
    );
    assert!(!saved(), "the keyring copy is still there");
    assert!(agent_conf(tmp.path()).contains("no-allow-external-cache"));
    assert_eq!(unlock::status(&backend).mode, UnlockMode::Passphrase);
}
