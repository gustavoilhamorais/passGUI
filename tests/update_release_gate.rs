#![forbid(unsafe_code)]
//! Release-gate checks proving a default build never enables or embeds the test updater.

use serde_json::Value;
use std::process::Command;

#[cfg(not(feature = "update-test"))]
#[test]
fn plain_build_reports_source_and_ignores_test_env_and_config() {
    let dir = tempfile::tempdir().unwrap();
    let cfg_dir = dir.path().join("passgui");
    std::fs::create_dir_all(&cfg_dir).unwrap();
    std::fs::write(
        cfg_dir.join("config.json"),
        r#"{
            "update_url": "http://127.0.0.1:8765/",
            "update_key": "0000000000000000000000000000000000000000000000000000000000000000"
        }"#,
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_passgui"))
        .arg("--build-info")
        .env("XDG_CONFIG_HOME", dir.path())
        .env(
            "PASSGUI_UPDATE_TEST_PUBKEY",
            "0000000000000000000000000000000000000000000000000000000000000000",
        )
        .env("PASSGUI_UPDATE_TEST_URL", "http://127.0.0.1:8765/")
        .output()
        .expect("run passgui --build-info");

    assert!(
        output.status.success(),
        "passgui --build-info failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let info: Value = serde_json::from_slice(&output.stdout).expect("valid JSON");
    assert_eq!(info["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(info["package"], "source");
    assert_eq!(info["arch"], std::env::consts::ARCH);
    assert_eq!(info["test_updater"], false);
    assert_eq!(
        info["update_key"],
        serde_json::to_value(passgui::update::package::build_info().update_key).unwrap()
    );
}

#[cfg(not(feature = "update-test"))]
#[test]
fn plain_binary_contains_no_test_updater_markers_or_env_names() {
    let bin = std::fs::read(env!("CARGO_BIN_EXE_passgui")).expect("read passgui binary");
    for needle in [
        b"passgui-update-test-build".as_slice(),
        b"PASSGUI_UPDATE_TEST_PUBKEY".as_slice(),
        b"PASSGUI_UPDATE_TEST_URL".as_slice(),
    ] {
        assert!(
            !bin.windows(needle.len()).any(|w| w == needle),
            "default binary must not contain {:?}",
            String::from_utf8_lossy(needle)
        );
    }
}

#[cfg(not(feature = "update-test"))]
#[test]
fn default_redirect_rule_refuses_loopback_and_http() {
    let ep = passgui::update::fetch::Endpoint::active().expect("default GitHub endpoint");
    for bad in [
        "http://127.0.0.1:8765/releases/latest/download/update.json",
        "https://127.0.0.1:8765/releases/latest/download/update.json",
        "http://localhost:8765/releases/latest/download/update.json",
        "http://github.com/gustavoilhamorais/passGUI/releases/latest/download/update.json",
    ] {
        assert!(ep.validate_url(bad).is_err(), "must refuse {bad}");
    }
}

#[cfg(not(feature = "update-test"))]
#[test]
fn daily_check_with_listener_makes_no_loopback_connection() {
    use passgui::app_state::AppState;
    use passgui::vault::PassBackend;
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    listener.set_nonblocking(true).unwrap();
    let hit = Arc::new(AtomicBool::new(false));
    let hit_bg = hit.clone();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_bg = stop.clone();

    let handle = std::thread::spawn(move || {
        while !stop_bg.load(Ordering::Relaxed) {
            if listener.accept().is_ok() {
                hit_bg.store(true, Ordering::Relaxed);
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    });

    let tmp = tempfile::tempdir().unwrap();
    let backend = PassBackend::new(tmp.path().join("store"), None);
    let mut state = AppState::new(backend, None, Some(tmp.path().to_path_buf()));
    state.config.update_checks_daily = true;
    assert!(!state.maybe_start_daily_update_check(1_800_000_000));
    state.check_for_updates_at(1_800_000_000);

    std::thread::sleep(Duration::from_millis(50));
    stop.store(true, Ordering::Relaxed);
    let _ = handle.join();
    assert!(
        !hit.load(Ordering::Relaxed),
        "default build must never connect to loopback test listener"
    );
}
