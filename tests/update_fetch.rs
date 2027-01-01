#![forbid(unsafe_code)]
//! Component tests for `passgui::update::fetch` against a local loopback fake releases server.

mod support {
    pub mod fake_releases;
}

use ed25519_dalek::{Signer, SigningKey};
use passgui::update::fetch::{
    Endpoint, FetchError, USER_AGENT, download_verified_artifact, fetch_verified_manifest,
};
use passgui::update::manifest::{Artifact, MAX_MANIFEST_BYTES, Target};
use passgui::update::package::Package;
use passgui::update::trust::Trust;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use support::fake_releases::{FakeReleases, RouteAction};

const NOW: u64 = 1_800_000_000;
const EXPIRES: u64 = NOW + 86_400 * 90;
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

fn gen_keypair() -> (SigningKey, Trust) {
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed).unwrap();
    let sk = SigningKey::from_bytes(&seed);
    let trust = Trust::test(sk.verifying_key().to_bytes()).unwrap();
    (sk, trust)
}

fn hex_sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut s = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

fn make_signed_manifest(sk: &SigningKey, version: &str, payload: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let doc = json!({
        "schema": 1,
        "product": "passgui",
        "version": version,
        "commit": COMMIT,
        "expires": EXPIRES,
        "artifacts": [{
            "kind": "appimage",
            "os": "linux",
            "arch": "x86_64",
            "file": format!("passGUI-{version}-x86_64.AppImage"),
            "size": payload.len() as u64,
            "sha256": hex_sha256(payload),
        }]
    });
    let bytes = serde_json::to_vec(&doc).unwrap();
    let sig = sk.sign(&bytes).to_bytes().to_vec();
    (bytes, sig)
}

fn assert_dir_empty(dir: &std::path::Path) {
    let entries: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert!(
        entries.is_empty(),
        "staging directory must have no leftover partial files, found: {entries:?}"
    );
}

fn linux_appimage_artifact(manifest: &passgui::update::manifest::VerifiedManifest) -> Artifact {
    let target = Target::App {
        package: Package::AppImage,
        os: "linux".into(),
        arch: "x86_64".into(),
    };
    manifest.artifact_for(&target).unwrap().clone()
}

#[test]
fn full_download_verifies_headers_redirects_and_sha256() {
    let (sk, trust) = gen_keypair();
    let payload = vec![0xABu8; 64 * 1024 + 137];
    let (manifest_bytes, sig_bytes) = make_signed_manifest(&sk, "0.4.2", &payload);

    let srv = FakeReleases::start();
    srv.serve_release(
        "v0.4.2",
        manifest_bytes,
        sig_bytes,
        "passGUI-0.4.2-x86_64.AppImage",
        payload.clone(),
    );

    let ep = Endpoint::loopback(&srv.base_url).unwrap();
    let cancel = AtomicBool::new(false);
    let fetched = fetch_verified_manifest(&ep, &trust, NOW, &cancel).unwrap();
    assert_eq!(fetched.tag, "v0.4.2");

    let artifact = linux_appimage_artifact(&fetched.manifest);
    let staging = tempfile::tempdir().unwrap();
    let mut progress_seen = Vec::new();
    let staged = download_verified_artifact(
        &ep,
        &fetched.tag,
        &artifact,
        staging.path(),
        "passGUI.AppImage",
        &cancel,
        |done, total| progress_seen.push((done, total)),
    )
    .unwrap();

    assert_eq!(std::fs::read(&staged).unwrap(), payload);
    assert_eq!(
        progress_seen.last().copied(),
        Some((payload.len() as u64, payload.len() as u64))
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&staged).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    // Verify request headers hold nothing unexpected (no cookies, no auth, no version in UA).
    let reqs = srv.requests();
    assert!(!reqs.is_empty());
    for req in &reqs {
        assert_eq!(req.method, "GET");
        assert_eq!(
            req.headers.get("user-agent").map(String::as_str),
            Some(USER_AGENT),
            "User-Agent must be exactly passGUI (no version)"
        );
        for (name, val) in &req.headers {
            assert!(
                matches!(
                    name.as_str(),
                    "host" | "user-agent" | "accept" | "accept-encoding" | "connection"
                ),
                "unexpected header sent to release server: {name}: {val}"
            );
            assert!(
                !val.contains(env!("CARGO_PKG_VERSION")),
                "header {name} must not leak installed version: {val}"
            );
        }
    }
}

#[test]
fn refuses_oversized_manifest() {
    let (_sk, trust) = gen_keypair();
    let srv = FakeReleases::start();
    srv.set_route(
        "/releases/latest/download/update.json",
        RouteAction::Redirect("/releases/download/v0.4.2/update.json".into()),
    );
    srv.set_route(
        "/releases/download/v0.4.2/update.json",
        RouteAction::Ok(vec![b' '; MAX_MANIFEST_BYTES + 1]),
    );
    let ep = Endpoint::loopback(&srv.base_url).unwrap();
    let err = fetch_verified_manifest(&ep, &trust, NOW, &AtomicBool::new(false)).unwrap_err();
    assert_eq!(
        err,
        FetchError::TooLarge {
            limit: MAX_MANIFEST_BYTES as u64,
        }
    );
}

#[test]
fn refuses_body_too_long_too_short_cut_off_and_wrong_hash_without_leftovers() {
    let (sk, trust) = gen_keypair();
    let payload = vec![0x42u8; 4096];
    let (manifest_bytes, sig_bytes) = make_signed_manifest(&sk, "0.4.2", &payload);

    // 1. Body too long
    let srv = FakeReleases::start();
    let mut too_long = payload.clone();
    too_long.push(0xFF);
    srv.serve_release(
        "v0.4.2",
        manifest_bytes.clone(),
        sig_bytes.clone(),
        "passGUI-0.4.2-x86_64.AppImage",
        too_long,
    );
    let ep = Endpoint::loopback(&srv.base_url).unwrap();
    let fetched = fetch_verified_manifest(&ep, &trust, NOW, &AtomicBool::new(false)).unwrap();
    let artifact = linux_appimage_artifact(&fetched.manifest);
    let staging = tempfile::tempdir().unwrap();
    let err = download_verified_artifact(
        &ep,
        "v0.4.2",
        &artifact,
        staging.path(),
        "img",
        &AtomicBool::new(false),
        |_, _| {},
    )
    .unwrap_err();
    assert_eq!(
        err,
        FetchError::TooLarge {
            limit: payload.len() as u64
        }
    );
    assert_dir_empty(staging.path());

    // 2. Body too short
    srv.set_route(
        "/assets/v0.4.2/passGUI-0.4.2-x86_64.AppImage",
        RouteAction::Ok(payload[..2048].to_vec()),
    );
    let err = download_verified_artifact(
        &ep,
        "v0.4.2",
        &artifact,
        staging.path(),
        "img",
        &AtomicBool::new(false),
        |_, _| {},
    )
    .unwrap_err();
    assert_eq!(
        err,
        FetchError::SizeMismatch {
            expected: 4096,
            actual: 2048
        }
    );
    assert_dir_empty(staging.path());

    // 3. Body cut off mid-stream
    srv.set_route(
        "/assets/v0.4.2/passGUI-0.4.2-x86_64.AppImage",
        RouteAction::CutOff {
            declared_len: 4096,
            chunk: payload[..1000].to_vec(),
        },
    );
    let err = download_verified_artifact(
        &ep,
        "v0.4.2",
        &artifact,
        staging.path(),
        "img",
        &AtomicBool::new(false),
        |_, _| {},
    )
    .unwrap_err();
    assert!(
        matches!(
            err,
            FetchError::SizeMismatch { .. } | FetchError::Network(_)
        ),
        "expected cut-off failure, got {err:?}"
    );
    assert_dir_empty(staging.path());

    // 4. Wrong SHA-256 (exact length)
    let mut wrong = payload.clone();
    wrong[0] ^= 0x01;
    srv.set_route(
        "/assets/v0.4.2/passGUI-0.4.2-x86_64.AppImage",
        RouteAction::Ok(wrong),
    );
    let err = download_verified_artifact(
        &ep,
        "v0.4.2",
        &artifact,
        staging.path(),
        "img",
        &AtomicBool::new(false),
        |_, _| {},
    )
    .unwrap_err();
    assert_eq!(err, FetchError::HashMismatch);
    assert_dir_empty(staging.path());
}

#[test]
fn refuses_disallowed_redirect_and_redirect_loop() {
    let (_sk, trust) = gen_keypair();
    let srv = FakeReleases::start();
    let ep = Endpoint::loopback(&srv.base_url).unwrap();

    // Disallowed host redirect
    srv.set_route(
        "/releases/latest/download/update.json",
        RouteAction::Redirect("https://evil.example/update.json".into()),
    );
    let err = fetch_verified_manifest(&ep, &trust, NOW, &AtomicBool::new(false)).unwrap_err();
    assert!(matches!(err, FetchError::DisallowedRedirect(_)));

    // Redirect loop
    srv.set_route(
        "/releases/latest/download/update.json",
        RouteAction::Redirect("/releases/download/v0.4.2/update.json".into()),
    );
    srv.set_route(
        "/releases/download/v0.4.2/update.json",
        RouteAction::Redirect("/releases/download/v0.4.2/update.json".into()),
    );
    let err = fetch_verified_manifest(&ep, &trust, NOW, &AtomicBool::new(false)).unwrap_err();
    assert_eq!(err, FetchError::TooManyRedirects);
}

#[test]
fn handles_unresponsive_server_and_mid_download_cancel_without_leftovers() {
    let (sk, trust) = gen_keypair();
    let payload = vec![0x77u8; 32 * 1024];
    let (manifest_bytes, sig_bytes) = make_signed_manifest(&sk, "0.4.2", &payload);

    let srv = FakeReleases::start();
    srv.serve_release(
        "v0.4.2",
        manifest_bytes,
        sig_bytes,
        "passGUI-0.4.2-x86_64.AppImage",
        payload.clone(),
    );
    let ep = Endpoint::loopback(&srv.base_url)
        .unwrap()
        .with_timeouts(Duration::from_millis(400), Duration::from_millis(400));

    let fetched = fetch_verified_manifest(&ep, &trust, NOW, &AtomicBool::new(false)).unwrap();
    let artifact = linux_appimage_artifact(&fetched.manifest);
    let staging = tempfile::tempdir().unwrap();

    // Server stops answering -> timeout, no leftover file
    srv.set_route(
        "/assets/v0.4.2/passGUI-0.4.2-x86_64.AppImage",
        RouteAction::Hang(Duration::from_secs(3)),
    );
    let err = download_verified_artifact(
        &ep,
        "v0.4.2",
        &artifact,
        staging.path(),
        "img",
        &AtomicBool::new(false),
        |_, _| {},
    )
    .unwrap_err();
    assert_eq!(err, FetchError::Timeout);
    assert_dir_empty(staging.path());

    // Cancel mid-download -> Cancelled, no leftover file
    let ep_slow = Endpoint::loopback(&srv.base_url)
        .unwrap()
        .with_timeouts(Duration::from_secs(5), Duration::from_secs(5));
    srv.set_route(
        "/assets/v0.4.2/passGUI-0.4.2-x86_64.AppImage",
        RouteAction::Trickle {
            body: payload,
            chunk_size: 4096,
            delay: Duration::from_millis(30),
        },
    );
    let cancel = AtomicBool::new(false);
    let err = download_verified_artifact(
        &ep_slow,
        "v0.4.2",
        &artifact,
        staging.path(),
        "img",
        &cancel,
        |done, _| {
            if done >= 4096 {
                cancel.store(true, Ordering::Relaxed);
            }
        },
    )
    .unwrap_err();
    assert_eq!(err, FetchError::Cancelled);
    assert_dir_empty(staging.path());
}
