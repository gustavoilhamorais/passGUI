#![forbid(unsafe_code)]
//! Real old-to-new packaged AppImage E2E update test and refusal scenarios.
//!
//! Invoked by `packaging/update-e2e/run.sh` (ignored by default). No private signing key exists
//! in this test phase; all manifests and signatures are pre-signed by the build phase and read
//! from `PASSGUI_E2E_ASSETS_DIR`.

mod support {
    pub mod fake_releases;
}

use passgui::browser::ipc;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};
use support::fake_releases::{FakeReleases, RouteAction};
use tempfile::TempDir;

struct EnvFixture {
    _root: TempDir,
    home: PathBuf,
    xdg_config: PathBuf,
    xdg_data: PathBuf,
    xdg_runtime: PathBuf,
    gnupg: PathBuf,
    store: PathBuf,
    socket: PathBuf,
}

impl EnvFixture {
    fn create() -> Self {
        let root = TempDir::new().expect("tempdir");
        let home = root.path().join("home");
        let xdg_config = home.join(".config");
        let xdg_data = home.join(".local/share");
        let xdg_runtime = root.path().join("run");
        let gnupg = root.path().join("gnupg");
        let store = root.path().join("store");
        let apps = home.join("Applications");

        for d in [&home, &xdg_config, &xdg_data, &xdg_runtime, &gnupg, &apps] {
            fs::create_dir_all(d).unwrap();
        }
        fs::set_permissions(&xdg_runtime, fs::Permissions::from_mode(0o700)).unwrap();
        fs::set_permissions(&gnupg, fs::Permissions::from_mode(0o700)).unwrap();
        fs::set_permissions(&apps, fs::Permissions::from_mode(0o755)).unwrap();

        // Create a throwaway passwordless GPG key and a pass store with one entry.
        let batch = "Key-Type: RSA\nKey-Length: 2048\nName-Real: PassGUI Update E2E\n\
                     Name-Email: update-e2e@example.invalid\nExpire-Date: 0\n\
                     %no-protection\n%commit\n";
        let mut child = Command::new("gpg")
            .env("GNUPGHOME", &gnupg)
            .args(["--batch", "--pinentry-mode", "loopback", "--gen-key"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn gpg");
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

        let init = Command::new("pass")
            .env("GNUPGHOME", &gnupg)
            .env("PASSWORD_STORE_DIR", &store)
            .args(["init", "update-e2e@example.invalid"])
            .output()
            .expect("pass init");
        assert!(
            init.status.success(),
            "pass init failed: {}",
            String::from_utf8_lossy(&init.stderr)
        );

        let mut ins = Command::new("pass")
            .env("GNUPGHOME", &gnupg)
            .env("PASSWORD_STORE_DIR", &store)
            .args(["insert", "-m", "work/e2e-entry"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("pass insert");
        ins.stdin
            .take()
            .unwrap()
            .write_all(b"SuperSecret!42\nlogin: alice@example.invalid\n")
            .unwrap();
        let ins_out = ins.wait_with_output().unwrap();
        assert!(
            ins_out.status.success(),
            "pass insert failed: {}",
            String::from_utf8_lossy(&ins_out.stderr)
        );

        let socket = xdg_runtime.join("passgui/passgui.sock");
        Self {
            _root: root,
            home,
            xdg_config,
            xdg_data,
            xdg_runtime,
            gnupg,
            store,
            socket,
        }
    }

    fn appimage_path(&self) -> PathBuf {
        self.home.join("Applications/passGUI.AppImage")
    }

    fn configure_cmd(&self, cmd: &mut Command) {
        cmd.env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", &self.xdg_config)
            .env("XDG_DATA_HOME", &self.xdg_data)
            .env("XDG_RUNTIME_DIR", &self.xdg_runtime)
            .env("GNUPGHOME", &self.gnupg)
            .env("PASSWORD_STORE_DIR", &self.store)
            .env("APPIMAGE_EXTRACT_AND_RUN", "1")
            .env("PASSGUI_SOCKET", &self.socket);
    }

    fn spawn_appimage(&self, path: &Path) -> Child {
        let mut cmd = Command::new(path);
        self.configure_cmd(&mut cmd);
        cmd.stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|e| panic!("spawn {}: {e}", path.display()))
    }

    /// Spawns the AppImage with `SIGXFSZ` ignored (`trap '' XFSZ` before `exec`), so hitting a
    /// lowered `RLIMIT_FSIZE` returns `EFBIG` to `write(2)` instead of terminating the process.
    fn spawn_appimage_ignoring_sigxfsz(&self, path: &Path) -> Child {
        let mut cmd = Command::new("sh");
        cmd.args([
            "-c",
            "trap '' XFSZ; exec \"$1\"",
            "_",
            &path.to_string_lossy(),
        ]);
        self.configure_cmd(&mut cmd);
        cmd.stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|e| panic!("spawn {} via sh: {e}", path.display()))
    }

    fn wait_for_ipc(&self, child: &mut Child, timeout: Duration) -> Value {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if let Ok(Some(status)) = child.try_wait() {
                let mut err = String::new();
                if let Some(mut stderr) = child.stderr.take() {
                    use std::io::Read;
                    let _ = stderr.read_to_string(&mut err);
                }
                panic!("passGUI exited early ({status}) before IPC ready:\n{err}");
            }
            if let Some(resp) = ipc::request(
                &self.socket,
                &json!({ "id": 1, "type": "status" }),
                Duration::from_secs(2),
            ) {
                return resp;
            }
            thread::sleep(Duration::from_millis(100));
        }
        let _ = child.kill();
        let _ = child.wait();
        let mut err = String::new();
        if let Some(mut stderr) = child.stderr.take() {
            use std::io::Read;
            let _ = stderr.read_to_string(&mut err);
        }
        panic!("timed out waiting for passGUI IPC socket:\n{err}");
    }

    fn ipc(&self, body: Value) -> Value {
        ipc::request(&self.socket, &body, Duration::from_secs(5))
            .unwrap_or_else(|| panic!("no IPC reply for {body}"))
    }

    fn update_action(&self, action: &str) -> Value {
        self.ipc(json!({ "id": 10, "type": "update_test", "action": action }))
    }

    fn poll_update_state(&self, timeout: Duration, mut pred: impl FnMut(&Value) -> bool) -> Value {
        let deadline = Instant::now() + timeout;
        let mut last = Value::Null;
        while Instant::now() < deadline {
            if let Some(v) = ipc::request(
                &self.socket,
                &json!({ "id": 11, "type": "update_test", "action": "state" }),
                Duration::from_secs(2),
            ) {
                if pred(&v) {
                    return v;
                }
                last = v;
            }
            thread::sleep(Duration::from_millis(100));
        }
        panic!("timed out waiting for update state predicate; last={last}");
    }

    fn pass_show(&self, entry: &str) -> String {
        let out = Command::new("pass")
            .env("GNUPGHOME", &self.gnupg)
            .env("PASSWORD_STORE_DIR", &self.store)
            .args(["show", entry])
            .output()
            .expect("pass show");
        assert!(
            out.status.success(),
            "pass show failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }
}

fn sha256_file(path: &Path) -> String {
    let bytes = fs::read(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    let digest = Sha256::digest(&bytes);
    let mut s = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

fn wait_exit(child: &mut Child, timeout: Duration) -> std::process::ExitStatus {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Ok(Some(st)) = child.try_wait() {
            return st;
        }
        thread::sleep(Duration::from_millis(100));
    }
    let _ = child.kill();
    panic!("timed out waiting for passGUI process to exit");
}

fn stop_cleanly(env: &EnvFixture, child: &mut Child) {
    let _ = ipc::request(
        &env.socket,
        &json!({ "id": 99, "type": "update_test", "action": "quit" }),
        Duration::from_secs(2),
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if let Ok(Some(_)) = child.try_wait() {
            return;
        }
        thread::sleep(Duration::from_millis(100));
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn staging_files_in(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.contains(".staging."))
        .collect()
}

/// Returns `root_pid` plus all of its descendant PIDs by reading `/proc/<pid>/status` (`PPid:`).
fn process_tree_pids(root_pid: u32) -> Vec<u32> {
    let mut children_by_parent: std::collections::BTreeMap<u32, Vec<u32>> =
        std::collections::BTreeMap::new();
    if let Ok(entries) = fs::read_dir("/proc") {
        for entry in entries.flatten() {
            let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
                continue;
            };
            let Ok(status) = fs::read_to_string(entry.path().join("status")) else {
                continue;
            };
            if let Some(ppid) = status.lines().find_map(|line| {
                line.strip_prefix("PPid:")
                    .and_then(|rest| rest.trim().parse::<u32>().ok())
            }) {
                children_by_parent.entry(ppid).or_default().push(pid);
            }
        }
    }
    let mut out = Vec::new();
    let mut stack = vec![root_pid];
    while let Some(pid) = stack.pop() {
        out.push(pid);
        if let Some(kids) = children_by_parent.get(&pid) {
            stack.extend_from_slice(kids);
        }
    }
    out
}

fn read_asset(assets: &Path, name: &str) -> Vec<u8> {
    fs::read(assets.join(name)).unwrap_or_else(|e| panic!("missing pre-signed asset {name}: {e}"))
}

#[test]
#[ignore = "requires prebuilt 0.4.1/0.4.2 test AppImages; run via packaging/update-e2e/run.sh"]
fn old_to_new_update_and_refusal_scenarios() {
    let img_041 =
        PathBuf::from(std::env::var("PASSGUI_E2E_APPIMAGE_041").expect("PASSGUI_E2E_APPIMAGE_041"));
    let img_042 =
        PathBuf::from(std::env::var("PASSGUI_E2E_APPIMAGE_042").expect("PASSGUI_E2E_APPIMAGE_042"));
    let assets =
        PathBuf::from(std::env::var("PASSGUI_E2E_ASSETS_DIR").expect("PASSGUI_E2E_ASSETS_DIR"));
    let port: u16 = std::env::var("PASSGUI_E2E_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(8765);

    let bytes_041 = fs::read(&img_041).expect("read 0.4.1 AppImage");
    let bytes_042 = fs::read(&img_042).expect("read 0.4.2 AppImage");
    let sha_041 = sha256_file(&img_041);
    let sha_042 = sha256_file(&img_042);

    let srv = FakeReleases::start_on(&format!("127.0.0.1:{port}"));

    // =========================================================================
    // 1. MAIN SCENARIO: 0.4.1 -> 0.4.2 real AppImage update + helper refresh
    // =========================================================================
    println!("==> [E2E] 1. Main scenario: 0.4.1 -> 0.4.2 AppImage update");
    {
        let env = EnvFixture::create();
        let target_img = env.appimage_path();
        fs::copy(&img_041, &target_img).unwrap();
        fs::set_permissions(&target_img, fs::Permissions::from_mode(0o755)).unwrap();

        // Create fake Chrome profile & install browser hosts from 0.4.1 AppImage.
        let chrome_profile = env.xdg_config.join("google-chrome");
        fs::create_dir_all(&chrome_profile).unwrap();
        let mut install_hosts = Command::new(&target_img);
        env.configure_cmd(&mut install_hosts);
        install_hosts.arg("--install-browser-hosts");
        let hosts_out = install_hosts.output().expect("run --install-browser-hosts");
        assert!(
            hosts_out.status.success(),
            "--install-browser-hosts failed: {}",
            String::from_utf8_lossy(&hosts_out.stderr)
        );
        let chrome_manifest_path =
            chrome_profile.join("NativeMessagingHosts/io.github.passgui.json");
        assert!(chrome_manifest_path.is_file());
        let orig_chrome_manifest = fs::read(&chrome_manifest_path).unwrap();

        // Stage a Flatpak relay + override to verify relay refresh without touching override.
        let relay_dest = env
            .xdg_data
            .join("passgui/native-host/passgui-native-relay");
        fs::create_dir_all(relay_dest.parent().unwrap()).unwrap();
        fs::write(&relay_dest, b"#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&relay_dest, fs::Permissions::from_mode(0o755)).unwrap();

        let fp_override_path = env.xdg_data.join("flatpak/overrides/com.google.Chrome");
        fs::create_dir_all(fp_override_path.parent().unwrap()).unwrap();
        let orig_fp_override =
            b"[Context]\nfilesystems=xdg-run/passgui:ro;xdg-data/passgui/native-host:ro;\n";
        fs::write(&fp_override_path, orig_fp_override).unwrap();

        let gpg_entry_path = env.store.join("work/e2e-entry.gpg");
        let orig_gpg_entry = fs::read(&gpg_entry_path).unwrap();

        // Serve valid 0.4.2 release
        srv.clear_routes();
        srv.serve_release(
            "v0.4.2",
            read_asset(&assets, "valid_042.json"),
            read_asset(&assets, "valid_042.json.sig"),
            "passGUI-0.4.2-x86_64.AppImage",
            bytes_042.clone(),
        );

        // Launch 0.4.1
        let mut child = env.spawn_appimage(&target_img);
        let st = env.wait_for_ipc(&mut child, Duration::from_secs(30));
        assert_eq!(st["ok"], true);
        assert_eq!(st["version"], "0.4.1");

        // Check -> Available
        env.update_action("check");
        let s = env.poll_update_state(Duration::from_secs(15), |v| v["state"] != "checking");
        assert_eq!(s["state"], "available", "expected available, got {s}");
        assert_eq!(s["available_version"], "0.4.2");

        // Download -> Ready
        env.update_action("download");
        let s = env.poll_update_state(Duration::from_secs(30), |v| {
            v["state"] == "ready" || v["state"] == "failed"
        });
        assert_eq!(s["state"], "ready", "expected ready, got {s}");

        // Install -> exits cleanly
        env.update_action("install");
        let exit = wait_exit(&mut child, Duration::from_secs(20));
        assert!(
            exit.success(),
            "0.4.1 did not exit cleanly after install: {exit}"
        );

        // Verify swapped AppImage and .previous backup
        assert_eq!(sha256_file(&target_img), sha_042);
        let previous = target_img.with_file_name("passGUI.AppImage.previous");
        assert!(
            previous.is_file(),
            ".previous backup must exist before relaunch"
        );
        assert_eq!(sha256_file(&previous), sha_041);

        // Overwrite copied host and relay with junk so refresh is unmistakably proven
        let copied_host = env
            .home
            .join(".local/share/passgui/bin/passgui-native-host");
        let launcher_file = env.home.join(".local/share/passgui/bin/passgui-launcher");
        fs::write(&copied_host, b"JUNK-HOST-BEFORE-REFRESH").unwrap();
        fs::write(&relay_dest, b"JUNK-RELAY-BEFORE-REFRESH").unwrap();

        // Relaunch the SAME path -> must report 0.4.2!
        let mut child2 = env.spawn_appimage(&target_img);
        let st2 = env.wait_for_ipc(&mut child2, Duration::from_secs(30));
        assert_eq!(st2["ok"], true);
        assert_eq!(
            st2["version"], "0.4.2",
            "relaunched AppImage must report 0.4.2"
        );

        // Wait for first tick to run launch confirmation + helper refresh
        let confirmed =
            env.poll_update_state(Duration::from_secs(10), |v| v["launch_confirmed"] == true);
        assert_eq!(confirmed["installed"], "0.4.2");

        assert!(
            !previous.exists(),
            ".previous backup must be removed after confirmed 0.4.2 launch"
        );
        let refreshed_host = fs::read(&copied_host).unwrap();
        assert!(
            refreshed_host.starts_with(b"\x7fELF"),
            "passgui-native-host should be refreshed to an ELF binary"
        );
        assert_eq!(
            fs::read_to_string(&launcher_file).unwrap(),
            target_img.to_string_lossy()
        );
        let refreshed_relay = fs::read(&relay_dest).unwrap();
        assert!(
            refreshed_relay.starts_with(b"\x7fELF"),
            "passgui-native-relay should be refreshed to an ELF binary"
        );
        assert_eq!(
            fs::read(&chrome_manifest_path).unwrap(),
            orig_chrome_manifest,
            "browser manifest must stay byte-identical"
        );
        assert_eq!(
            fs::read(&fp_override_path).unwrap(),
            orig_fp_override,
            "Flatpak override must stay byte-identical"
        );
        assert_eq!(
            fs::read(&gpg_entry_path).unwrap(),
            orig_gpg_entry,
            "pass store entry must be untouched"
        );
        assert!(
            env.pass_show("work/e2e-entry").contains("SuperSecret!42"),
            "pass entry must still decrypt"
        );

        stop_cleanly(&env, &mut child2);
        println!("    PASS: 0.4.1 -> 0.4.2 update, confirmation, and helper refresh verified");
    }

    // =========================================================================
    // 2. REFUSAL SCENARIOS (0.4.1 must stay byte-identical and still start)
    // =========================================================================
    println!("==> [E2E] 2. Refusal scenarios: bad manifest/sig/key/expired/no-target/bad-appimage");
    {
        let env = EnvFixture::create();
        let target_img = env.appimage_path();
        fs::copy(&img_041, &target_img).unwrap();
        fs::set_permissions(&target_img, fs::Permissions::from_mode(0o755)).unwrap();

        let mut child = env.spawn_appimage(&target_img);
        let st = env.wait_for_ipc(&mut child, Duration::from_secs(30));
        assert_eq!(st["version"], "0.4.1");

        // 2a. One byte changed in manifest
        srv.clear_routes();
        srv.serve_release(
            "v0.4.2",
            read_asset(&assets, "bad_manifest_byte.json"),
            read_asset(&assets, "valid_042.json.sig"),
            "passGUI-0.4.2-x86_64.AppImage",
            bytes_042.clone(),
        );
        env.update_action("check");
        let s = env.poll_update_state(Duration::from_secs(10), |v| v["state"] != "checking");
        assert_eq!(s["state"], "failed", "bad manifest byte must fail: {s}");
        println!("    PASS: bad manifest byte refused");

        // 2b. One byte changed in signature
        srv.clear_routes();
        srv.serve_release(
            "v0.4.2",
            read_asset(&assets, "valid_042.json"),
            read_asset(&assets, "bad_sig_byte.json.sig"),
            "passGUI-0.4.2-x86_64.AppImage",
            bytes_042.clone(),
        );
        env.update_action("check");
        let s = env.poll_update_state(Duration::from_secs(10), |v| v["state"] != "checking");
        assert_eq!(s["state"], "failed", "bad signature byte must fail: {s}");
        println!("    PASS: bad signature byte refused");

        // 2c. Signed by another key
        srv.clear_routes();
        srv.serve_release(
            "v0.4.2",
            read_asset(&assets, "wrong_key.json"),
            read_asset(&assets, "wrong_key.json.sig"),
            "passGUI-0.4.2-x86_64.AppImage",
            bytes_042.clone(),
        );
        env.update_action("check");
        let s = env.poll_update_state(Duration::from_secs(10), |v| v["state"] != "checking");
        assert_eq!(s["state"], "failed", "wrong key must fail: {s}");
        println!("    PASS: wrong signing key refused");

        // 2d. Expired manifest
        srv.clear_routes();
        srv.serve_release(
            "v0.4.2",
            read_asset(&assets, "expired.json"),
            read_asset(&assets, "expired.json.sig"),
            "passGUI-0.4.2-x86_64.AppImage",
            bytes_042.clone(),
        );
        env.update_action("check");
        let s = env.poll_update_state(Duration::from_secs(10), |v| v["state"] != "checking");
        assert_eq!(s["state"], "failed", "expired manifest must fail: {s}");
        println!("    PASS: expired manifest refused");

        // 2e. Manifest without an entry for this target -> no update (up_to_date)
        srv.clear_routes();
        srv.serve_release(
            "v0.4.2",
            read_asset(&assets, "no_target.json"),
            read_asset(&assets, "no_target.json.sig"),
            "passGUI-0.4.2-x86_64.AppImage",
            bytes_042.clone(),
        );
        env.update_action("check");
        let s = env.poll_update_state(Duration::from_secs(10), |v| v["state"] != "checking");
        assert_eq!(
            s["state"], "up_to_date",
            "missing target must report no update: {s}"
        );
        println!("    PASS: manifest without entry for target reports no update");

        // 2f. One byte changed in AppImage artifact -> download fails, no leftover file
        let mut tampered_042 = bytes_042.clone();
        tampered_042[128] ^= 0x01;
        srv.clear_routes();
        srv.serve_release(
            "v0.4.2",
            read_asset(&assets, "valid_042.json"),
            read_asset(&assets, "valid_042.json.sig"),
            "passGUI-0.4.2-x86_64.AppImage",
            tampered_042,
        );
        env.update_action("check");
        let s = env.poll_update_state(Duration::from_secs(10), |v| v["state"] != "checking");
        assert_eq!(s["state"], "available");
        env.update_action("download");
        let s = env.poll_update_state(Duration::from_secs(30), |v| {
            v["state"] == "failed" || v["state"] == "ready"
        });
        assert_eq!(s["state"], "failed", "tampered AppImage must fail: {s}");
        assert!(staging_files_in(target_img.parent().unwrap()).is_empty());
        println!("    PASS: tampered AppImage refused with no leftover");

        // 2g. Replay: floor is now 0.4.2; validly signed 0.4.1 manifest must be refused,
        //     both now and after restarting 0.4.1!
        srv.clear_routes();
        srv.serve_release(
            "v0.4.1",
            read_asset(&assets, "valid_041.json"),
            read_asset(&assets, "valid_041.json.sig"),
            "passGUI-0.4.1-x86_64.AppImage",
            bytes_041.clone(),
        );
        env.update_action("check");
        let s = env.poll_update_state(Duration::from_secs(10), |v| v["state"] != "checking");
        assert_eq!(s["state"], "failed", "replay before restart must fail: {s}");

        stop_cleanly(&env, &mut child);
        assert_eq!(sha256_file(&target_img), sha_041);

        let mut child_replay = env.spawn_appimage(&target_img);
        assert_eq!(
            env.wait_for_ipc(&mut child_replay, Duration::from_secs(30))["version"],
            "0.4.1"
        );
        env.update_action("check");
        let s = env.poll_update_state(Duration::from_secs(10), |v| v["state"] != "checking");
        assert_eq!(
            s["state"], "failed",
            "replay after restart must still fail: {s}"
        );
        println!("    PASS: replay refused before and after restart");

        // 2h. Connection cut during download -> fails, then works once server is back!
        srv.clear_routes();
        srv.serve_release(
            "v0.4.2",
            read_asset(&assets, "valid_042.json"),
            read_asset(&assets, "valid_042.json.sig"),
            "passGUI-0.4.2-x86_64.AppImage",
            bytes_042.clone(),
        );
        srv.set_route(
            "/assets/v0.4.2/passGUI-0.4.2-x86_64.AppImage",
            RouteAction::CutOff {
                declared_len: bytes_042.len(),
                chunk: bytes_042[..4096].to_vec(),
            },
        );
        env.update_action("check");
        let s = env.poll_update_state(Duration::from_secs(10), |v| v["state"] != "checking");
        assert_eq!(s["state"], "available");
        env.update_action("download");
        let s = env.poll_update_state(Duration::from_secs(20), |v| {
            v["state"] == "failed" || v["state"] == "ready"
        });
        assert_eq!(s["state"], "failed", "cut-off download must fail: {s}");
        assert!(staging_files_in(target_img.parent().unwrap()).is_empty());

        // Server comes back -> retry works -> Ready
        srv.set_route(
            "/assets/v0.4.2/passGUI-0.4.2-x86_64.AppImage",
            RouteAction::Ok(bytes_042.clone()),
        );
        env.update_action("download");
        let s = env.poll_update_state(Duration::from_secs(30), |v| {
            v["state"] == "ready" || v["state"] == "failed"
        });
        assert_eq!(
            s["state"], "ready",
            "retry after server recovery must succeed: {s}"
        );
        println!("    PASS: cut-off download failed cleanly and succeeded on retry");

        // 2i. Update ready, then ordinary quit -> nothing installed, 0.4.1 byte-identical
        stop_cleanly(&env, &mut child_replay);
        assert_eq!(sha256_file(&target_img), sha_041);
        assert!(
            !target_img
                .with_file_name("passGUI.AppImage.previous")
                .exists()
        );
        println!("    PASS: quitting with update ready installs nothing");
    }

    // =========================================================================
    // 3. kill -9 DURING DOWNLOAD -> leftovers cleaned at next launch
    // =========================================================================
    println!("==> [E2E] 3. kill -9 during download cleans leftovers on next launch");
    {
        let env = EnvFixture::create();
        let target_img = env.appimage_path();
        fs::copy(&img_041, &target_img).unwrap();
        fs::set_permissions(&target_img, fs::Permissions::from_mode(0o755)).unwrap();

        srv.clear_routes();
        srv.serve_release(
            "v0.4.2",
            read_asset(&assets, "valid_042.json"),
            read_asset(&assets, "valid_042.json.sig"),
            "passGUI-0.4.2-x86_64.AppImage",
            bytes_042.clone(),
        );
        srv.set_route(
            "/assets/v0.4.2/passGUI-0.4.2-x86_64.AppImage",
            RouteAction::Trickle {
                body: bytes_042.clone(),
                chunk_size: 4096,
                delay: Duration::from_millis(50),
            },
        );

        let mut child = env.spawn_appimage(&target_img);
        assert_eq!(
            env.wait_for_ipc(&mut child, Duration::from_secs(30))["version"],
            "0.4.1"
        );
        env.update_action("check");
        let s = env.poll_update_state(Duration::from_secs(10), |v| v["state"] != "checking");
        assert_eq!(s["state"], "available");
        env.update_action("download");

        // Wait until a staging file appears on disk, then SIGKILL!
        let app_dir = target_img.parent().unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while staging_files_in(app_dir).is_empty() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(50));
        }
        assert!(
            !staging_files_in(app_dir).is_empty(),
            "expected a staging file during trickle download"
        );
        child.kill().unwrap();
        let _ = child.wait();
        assert!(
            !staging_files_in(app_dir).is_empty(),
            "staging file remains right after SIGKILL"
        );

        // Relaunch 0.4.1 -> launch confirmation cleans up the stale staging file!
        let mut child2 = env.spawn_appimage(&target_img);
        assert_eq!(
            env.wait_for_ipc(&mut child2, Duration::from_secs(30))["version"],
            "0.4.1"
        );
        env.poll_update_state(Duration::from_secs(10), |v| v["launch_confirmed"] == true);
        assert!(
            staging_files_in(app_dir).is_empty(),
            "next launch must remove kill -9 staging leftovers"
        );
        assert_eq!(sha256_file(&target_img), sha_041);
        stop_cleanly(&env, &mut child2);
        println!("    PASS: kill -9 leftovers removed at next launch");
    }

    // =========================================================================
    // 4. READ-ONLY DIRECTORY & MANUAL REPLACEMENT WHILE RUNNING
    // =========================================================================
    println!("==> [E2E] 4. Read-only directory and manual replacement while running");
    {
        let env = EnvFixture::create();
        let target_img = env.appimage_path();
        let app_dir = target_img.parent().unwrap();
        fs::copy(&img_041, &target_img).unwrap();
        fs::set_permissions(&target_img, fs::Permissions::from_mode(0o755)).unwrap();

        srv.clear_routes();
        srv.serve_release(
            "v0.4.2",
            read_asset(&assets, "valid_042.json"),
            read_asset(&assets, "valid_042.json.sig"),
            "passGUI-0.4.2-x86_64.AppImage",
            bytes_042.clone(),
        );

        let mut child = env.spawn_appimage(&target_img);
        assert_eq!(
            env.wait_for_ipc(&mut child, Duration::from_secs(30))["version"],
            "0.4.1"
        );

        // 4a. Read-only directory -> refused
        fs::set_permissions(app_dir, fs::Permissions::from_mode(0o555)).unwrap();
        env.update_action("check");
        let s = env.poll_update_state(Duration::from_secs(10), |v| v["state"] != "checking");
        assert_eq!(s["state"], "available");
        env.update_action("download");
        let s = env.poll_update_state(Duration::from_secs(10), |v| v["state"] == "failed");
        assert_eq!(s["state"], "failed", "read-only directory must fail: {s}");
        fs::set_permissions(app_dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(sha256_file(&target_img), sha_041);
        println!("    PASS: read-only directory refused");

        // 4b. Replace AppImage by hand while passGUI runs -> install refused, manual file intact
        env.update_action("download");
        let s = env.poll_update_state(Duration::from_secs(30), |v| v["state"] == "ready");
        assert_eq!(s["state"], "ready");

        // Replace target_img atomically with a distinct copy (new inode/size)
        let mut manual_bytes = bytes_041.clone();
        manual_bytes.extend_from_slice(b"MANUAL-REPLACEMENT-MARKER");
        let manual_tmp = app_dir.join("manual.tmp");
        fs::write(&manual_tmp, &manual_bytes).unwrap();
        fs::set_permissions(&manual_tmp, fs::Permissions::from_mode(0o755)).unwrap();
        fs::rename(&manual_tmp, &target_img).unwrap();
        let manual_sha = sha256_file(&target_img);

        env.update_action("install");
        let s = env.poll_update_state(Duration::from_secs(15), |v| v["state"] == "failed");
        assert_eq!(
            s["state"], "failed",
            "manual replacement while running must refuse swap: {s}"
        );
        assert_eq!(
            sha256_file(&target_img),
            manual_sha,
            "manual replacement must stay untouched"
        );
        stop_cleanly(&env, &mut child);
        println!("    PASS: manually replaced AppImage refused and left untouched");
    }

    // =========================================================================
    // 5. DISK FULL (small exec tmpfs) OR WRITE FAILURE (EFBIG via prlimit)
    // =========================================================================
    if let Ok(tmpfs_str) = std::env::var("PASSGUI_E2E_SMALL_TMPFS")
        && !tmpfs_str.is_empty()
    {
        println!("==> [E2E] 5. Disk full on small exec tmpfs ({tmpfs_str})");
        let env = EnvFixture::create();
        let tmpfs_dir = PathBuf::from(tmpfs_str);
        let target_img = tmpfs_dir.join("passGUI.AppImage");
        fs::copy(&img_041, &target_img).unwrap();
        fs::set_permissions(&target_img, fs::Permissions::from_mode(0o755)).unwrap();

        srv.clear_routes();
        srv.serve_release(
            "v0.4.2",
            read_asset(&assets, "valid_042.json"),
            read_asset(&assets, "valid_042.json.sig"),
            "passGUI-0.4.2-x86_64.AppImage",
            bytes_042.clone(),
        );

        let mut child = env.spawn_appimage(&target_img);
        assert_eq!(
            env.wait_for_ipc(&mut child, Duration::from_secs(30))["version"],
            "0.4.1"
        );
        env.update_action("check");
        let s = env.poll_update_state(Duration::from_secs(10), |v| v["state"] != "checking");
        assert_eq!(s["state"], "available");
        env.update_action("download");
        let s = env.poll_update_state(Duration::from_secs(30), |v| {
            v["state"] == "failed" || v["state"] == "ready"
        });
        assert_eq!(s["state"], "failed", "disk-full download must fail: {s}");
        assert!(
            staging_files_in(&tmpfs_dir).is_empty(),
            "disk-full failure must leave no partial staging file"
        );
        assert_eq!(sha256_file(&target_img), sha_041);
        stop_cleanly(&env, &mut child);
        println!("    PASS: disk-full failed cleanly with no partial file");
    } else {
        println!("==> [E2E] 5. Write failure (EFBIG via prlimit --fsize; no small tmpfs mounted)");
        let env = EnvFixture::create();
        let target_img = env.appimage_path();
        let app_dir = target_img.parent().unwrap();
        fs::copy(&img_041, &target_img).unwrap();
        fs::set_permissions(&target_img, fs::Permissions::from_mode(0o755)).unwrap();

        srv.clear_routes();
        srv.serve_release(
            "v0.4.2",
            read_asset(&assets, "valid_042.json"),
            read_asset(&assets, "valid_042.json.sig"),
            "passGUI-0.4.2-x86_64.AppImage",
            bytes_042.clone(),
        );

        let mut child = env.spawn_appimage_ignoring_sigxfsz(&target_img);
        assert_eq!(
            env.wait_for_ipc(&mut child, Duration::from_secs(30))["version"],
            "0.4.1"
        );

        // Run check first with no RLIMIT_FSIZE so UI framebuffers and updates.json are unaffected.
        env.update_action("check");
        let s = env.poll_update_state(Duration::from_secs(10), |v| v["state"] != "checking");
        assert_eq!(s["state"], "available", "expected available, got {s}");

        // Lower RLIMIT_FSIZE on every process in the AppImage's tree to half the image size
        // (~8 MiB: above any ~3-4 MiB memfd/shm framebuffer, well below the ~16 MiB image).
        let fsize_limit = bytes_042.len() / 2;
        assert!(
            fsize_limit > 0 && fsize_limit < bytes_042.len(),
            "fsize limit {fsize_limit} must be smaller than image ({})",
            bytes_042.len()
        );
        let pids = process_tree_pids(child.id());
        assert!(
            !pids.is_empty(),
            "expected at least one process in AppImage tree"
        );
        let mut applied_to_passgui = false;
        let mut applied_count = 0usize;
        for pid in &pids {
            let comm = fs::read_to_string(format!("/proc/{pid}/comm"))
                .unwrap_or_default()
                .trim()
                .to_owned();
            let out = Command::new("prlimit")
                .args(["--pid", &pid.to_string(), &format!("--fsize={fsize_limit}")])
                .output()
                .expect("run prlimit");
            if out.status.success() {
                applied_count += 1;
                if comm == "passgui" {
                    applied_to_passgui = true;
                }
            } else {
                let stderr = String::from_utf8_lossy(&out.stderr);
                // Short-lived helper subprocesses (e.g. gpg/pass) may exit between /proc scan
                // and prlimit; any other error or failure on passgui itself is fatal.
                assert!(
                    comm != "passgui" && stderr.contains("No such process"),
                    "prlimit --pid {pid} ({comm}) --fsize={fsize_limit} failed: {stderr}"
                );
            }
        }
        assert!(
            applied_to_passgui && applied_count >= 1,
            "prlimit must apply to the running passgui process (tree={pids:?}, applied={applied_count})"
        );

        env.update_action("download");
        let s = env.poll_update_state(Duration::from_secs(30), |v| {
            v["state"] == "failed" || v["state"] == "ready"
        });
        assert_eq!(
            s["state"], "failed",
            "write failure (EFBIG) download must end in failed: {s}"
        );
        let reason = s["reason"].as_str().unwrap_or("");
        assert!(
            reason.starts_with("File error while staging update:")
                && (reason.contains("os error 27")
                    || reason.to_ascii_lowercase().contains("too large")),
            "expected staging file write error (EFBIG), got reason={reason:?} (full={s})"
        );
        assert!(
            staging_files_in(app_dir).is_empty(),
            "write failure (EFBIG) must leave no staging file"
        );
        assert_eq!(
            sha256_file(&target_img),
            sha_041,
            "write failure (EFBIG) must leave AppImage byte-identical"
        );
        stop_cleanly(&env, &mut child);
        println!(
            "    PASS: write failure (EFBIG) failed cleanly with no staging file and intact image ({reason})"
        );
    }
}
