//! A made-up organization's Orkestia Vault, "Acme Robotics", on this computer only: the fake
//! server the tests use, seeded with fake secrets, access rules and history, to try passGUI's
//! vault screen or record it. Connect with the server and key it prints.
//!
//! While passGUI is open, type on its stdin what happens elsewhere:
//! `use <path>` (workflow runs ask for the secret) or `rotate <path>` (an agent writes a new
//! version).
//!
//!     cargo run --example fake_orkestia [address]

#[path = "../tests/support/fake_mcp.rs"]
mod fake_mcp;

use fake_mcp::{FakeMcp, KEY, ME, composition_orn};
use serde_json::{Value, json};
use std::io::BufRead;
use std::time::Duration;

const AGENT: &str = "0b9f2d11a7c34e5f9012ab34cd56ef78";
const RELEASE_NOTES: &str = "5d1c7a0e9b8f4e2a8c6b1f3a9d7e5c42";

/// The organization's saved workflows: id, name, what it does and its steps. The last one uses no
/// secret, so passGUI doesn't offer it.
const WORKFLOWS: [(&str, &str, &str, &[&str]); 4] = [
    (
        "7a1c4e9b2d8f4a6c9e3b5d7f1a2c4e60",
        "Nightly invoice charges",
        "Charges the day's open invoices through the payments API, every night at 2:00. A failed \
         charge is retried once, then finance gets a summary of what failed.",
        &[
            "control.time.now",
            "vault.http.request",
            "email.message.send",
        ],
    ),
    (
        RELEASE_NOTES,
        "Publish release notes",
        "Posts the release notes to GitHub when a tag is pushed.",
        &["vault.http.request"],
    ),
    (
        "c4f8a2e6b0d14c7a9e5f3b1d8a6c2e40",
        "Rebuild the staging database",
        "Restores last night's backup into staging. Ops runs it before a demo.",
        &["apphost.job.run"],
    ),
    (
        "9e3b7d1f5a2c4e8b0d6f4a2c8e1b7d30",
        "Triage support tickets",
        "Labels new tickets and assigns them.",
        &["email.message.list"],
    ),
];

/// A rule for the role `admin` in HTTP calls.
fn admins_over_http() -> Value {
    json!([{
        "name": "role-admin",
        "principals": [{ "kind": "role", "ref": "admin" }],
        "consumers": ["vault.http.request"],
        "modes": ["broker"],
        "origins": ["manual", "schedule"],
        "destinations": [],
        "limits": {}
    }])
}

fn bearer(host: &str, methods: &[&str]) -> Value {
    json!({
        "allowed_hosts": [host],
        "methods": methods,
        "placement": { "kind": "header", "name": "Authorization", "template": "Bearer {value}" }
    })
}

fn seed(server: &FakeMcp) {
    let secrets: [(&str, &str, Value, &str); 7] = [
        (
            "aws/prod/deploy",
            "CI deploy role",
            json!({ "owner": "platform" }),
            "2026-11-12T10:20:00+00:00",
        ),
        (
            "aws/staging/deploy",
            "Staging deploy role",
            json!({ "owner": "platform" }),
            "2026-12-02T13:40:00+00:00",
        ),
        (
            "github/release-bot",
            "Release automation token",
            json!({ "owner": "platform-team" }),
            "2026-09-02T10:00:00+00:00",
        ),
        (
            "payments/stripe-live",
            "Stripe live key",
            json!({ "owner": "billing" }),
            "2026-12-21T18:30:00+00:00",
        ),
        (
            "payments/stripe-test",
            "Stripe test key",
            json!({ "owner": "billing" }),
            "2026-12-10T11:05:00+00:00",
        ),
        (
            "team/ops/grafana-admin",
            "Grafana admin login",
            json!({ "username": "admin@acme.example" }),
            "2026-12-16T15:22:00+00:00",
        ),
        (
            "team/ops/pagerduty",
            "On-call webhook",
            json!({}),
            "2026-10-30T08:00:00+00:00",
        ),
    ];
    let mut v = server.vault.lock().unwrap();
    v.signed_in = Some(("Acme Robotics".into(), "ops-bot@acme.example".into()));
    v.delay = Duration::from_millis(250);
    for (path, description, labels, at) in secrets {
        v.insert(path, "fake-value", description, labels, at);
    }
    for (path, host, methods) in [
        ("github/release-bot", "api.github.com", &["GET", "POST"][..]),
        ("aws/prod/deploy", "deploy.acme.example", &["POST"][..]),
        ("team/ops/pagerduty", "events.pagerduty.com", &["POST"][..]),
    ] {
        let secret = v.secrets.get_mut(path).expect("seeded");
        secret.rules = admins_over_http().as_array().cloned().unwrap_or_default();
        secret.usage = Some(bearer(host, methods));
    }
    // The release token is also the release notes workflow's.
    let release_bot = v.secrets.get_mut("github/release-bot").expect("seeded");
    release_bot.rules[0]["consumers"] =
        json!(["vault.http.request", composition_orn(RELEASE_NOTES)]);
    v.write_elsewhere(
        "github/release-bot",
        "fake-value-2",
        &format!("member:{ME}"),
    );
    v.use_secret(
        "github/release-bot",
        ("member", ME),
        "vault.http.request",
        "schedule",
    );
    v.use_secret(
        "github/release-bot",
        ("agent", AGENT),
        "vault.http.request",
        "agent",
    );
}

fn main() {
    let address = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "127.0.0.1:8765".to_owned());
    let server = WORKFLOWS.iter().fold(
        FakeMcp::start_on(&address),
        |server, (id, name, about, steps)| server.with_workflow(id, name, about, steps),
    );
    seed(&server);
    println!("A fake Orkestia Vault is on {}", server.url);
    println!("API key: {KEY}");
    println!("Commands: use <path>, rotate <path>, quit");

    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let mut v = server.vault.lock().unwrap();
        match line.split_whitespace().collect::<Vec<_>>().as_slice() {
            ["use", path] => {
                let scheduled =
                    v.use_secret(path, ("member", ME), "vault.http.request", "schedule");
                let agent = v.use_secret(path, ("agent", AGENT), "vault.http.request", "agent");
                println!("use {path}: scheduled run {scheduled}, agent {agent}");
            }
            ["rotate", path] => {
                let version = v.write_elsewhere(path, "fake-value-new", &format!("agent:{AGENT}"));
                println!("rotate {path}: version {version}");
            }
            ["quit"] => return,
            _ => println!("Unknown command: {line}"),
        }
    }
    // Stdin closed: keep serving.
    loop {
        std::thread::park();
    }
}
