//! Who may use a secret, and where it may be sent: the vault's access rules
//! (`vault.secret.rules.set`) and usage binding (`vault.secret.usage.set`).
//!
//! Both calls replace everything there is, so the JSON the vault stored is edited in place:
//! whatever passGUI doesn't show (limits, destinations, placements other than a header, fields
//! added later) is written back as it was.

use super::client::{AuditEvent, SecretDetail};
use super::workflows::{self, SavedWorkflow};
use serde_json::{Map, Value, json};

/// A secret takes at most this many rules.
pub const MAX_RULES: usize = 32;
pub const METHODS: [&str; 5] = ["GET", "POST", "PUT", "PATCH", "DELETE"];
pub const DEFAULT_HEADER: &str = "Authorization";
pub const DEFAULT_TEMPLATE: &str = "Bearer {value}";
/// How a run was started, as rules name it, and in words.
pub const ORIGINS: [(&str, &str); 6] = [
    ("manual", "Manual"),
    ("schedule", "Schedule"),
    ("hook", "Webhook"),
    ("api", "API"),
    ("agent", "Agent"),
    ("end_user_app", "End-user app"),
];

/// Who a rule can name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PrincipalKind {
    #[default]
    Role,
    Member,
    Agent,
    ApiToken,
}

impl PrincipalKind {
    pub const ALL: [Self; 4] = [Self::Role, Self::Member, Self::Agent, Self::ApiToken];

    pub fn wire(self) -> &'static str {
        match self {
            Self::Role => "role",
            Self::Member => "member",
            Self::Agent => "agent",
            Self::ApiToken => "api_token",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Role => "Role",
            Self::Member => "Member",
            Self::Agent => "Agent",
            Self::ApiToken => "API token",
        }
    }

    pub fn from_wire(kind: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.wire() == kind)
    }
}

/// The first eight characters of an id, without dashes.
pub fn short_id(id: &str) -> String {
    id.chars().filter(|c| *c != '-').take(8).collect()
}

/// "role admin", "member 0b9f2d11": a principal in a few words.
pub fn principal_words(kind: &str, reference: &str) -> String {
    let shown = if kind != "role" && reference.len() >= 24 {
        short_id(reference)
    } else {
        reference.to_owned()
    };
    let kind = if kind == "api_token" {
        "API token"
    } else {
        kind
    };
    format!("{kind} {shown}").trim().to_owned()
}

/// `member:0b9f…` → "member 0b9f2d11".
pub fn actor_words(actor: &str) -> String {
    match actor.split_once(':') {
        Some((kind, id)) => principal_words(kind, id),
        None => short_id(actor),
    }
}

/// One rule, read from the JSON the vault stored.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rule {
    pub name: String,
    /// `(kind, ref)`.
    pub principals: Vec<(String, String)>,
    /// Workflow type globs (or composition ORNs) that may use it.
    pub consumers: Vec<String>,
    pub modes: Vec<String>,
    pub origins: Vec<String>,
    pub destinations: Vec<String>,
    pub limits: Vec<(String, String)>,
}

impl Rule {
    pub fn parse(v: &Value) -> Self {
        let list = |key: &str| strings(v.get(key));
        Self {
            name: v
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            principals: v
                .get("principals")
                .and_then(Value::as_array)
                .map(|ps| {
                    ps.iter()
                        .map(|p| {
                            let field = |k: &str| {
                                p.get(k)
                                    .and_then(Value::as_str)
                                    .unwrap_or_default()
                                    .to_owned()
                            };
                            (field("kind"), field("ref"))
                        })
                        .collect()
                })
                .unwrap_or_default(),
            consumers: list("consumers"),
            modes: list("modes"),
            origins: list("origins"),
            destinations: list("destinations"),
            limits: v
                .get("limits")
                .and_then(Value::as_object)
                .map(|m| m.iter().map(|(k, v)| (k.clone(), plain(v))).collect())
                .unwrap_or_default(),
        }
    }

    /// "Role admin, member 0b9f2d11".
    pub fn who(&self) -> String {
        let who = self
            .principals
            .iter()
            .map(|(kind, reference)| principal_words(kind, reference))
            .collect::<Vec<_>>()
            .join(", ");
        capitalized(if who.is_empty() { &self.name } else { &who })
    }

    /// Whether the value is handed to the workflow (else the vault only uses it for it).
    pub fn releases(&self) -> bool {
        self.modes.iter().any(|m| m == "release")
    }

    /// The workflows it names, one per line.
    pub fn through(&self, saved: &[SavedWorkflow]) -> String {
        workflows::names(&self.consumers, saved, "\n")
    }

    /// "The value is never revealed · Runs: Manual, Schedule · only to api.example.org".
    pub fn conditions(&self) -> String {
        let value = if self.releases() {
            "The value is handed to the workflow"
        } else {
            "The value is never revealed"
        };
        let mut parts = vec![value.to_owned()];
        if !self.origins.is_empty() {
            let origins = self
                .origins
                .iter()
                .map(|o| origin_words(o))
                .collect::<Vec<_>>();
            parts.push(format!("Runs: {}", origins.join(", ")));
        }
        if !self.destinations.is_empty() {
            parts.push(format!("only to {}", self.destinations.join(", ")));
        }
        parts.extend(self.limits.iter().map(|(k, v)| format!("{k} {v}")));
        parts.join(" · ")
    }
}

fn origin_words(origin: &str) -> String {
    ORIGINS
        .iter()
        .find(|(wire, _)| *wire == origin)
        .map_or(origin, |(_, words)| words)
        .to_owned()
}

/// The usage binding, read from the JSON the vault stored.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub hosts: Vec<String>,
    pub methods: Vec<String>,
    /// How the value travels: `header`, or a kind passGUI leaves alone.
    pub placement: String,
    pub header: String,
    pub template: String,
}

impl Usage {
    pub fn parse(v: &Value) -> Self {
        let text = |p: &str| {
            v.pointer(p)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        Self {
            hosts: strings(v.get("allowed_hosts")),
            methods: strings(v.get("methods")),
            placement: text("/placement/kind"),
            header: text("/placement/name"),
            template: text("/placement/template"),
        }
    }

    /// The binding places the value in a header (or doesn't say: the vault's default).
    pub fn places_in_header(&self) -> bool {
        self.placement.is_empty() || self.placement == "header"
    }

    /// "Authorization: Bearer {value}".
    pub fn placement_words(&self) -> String {
        if !self.places_in_header() {
            return format!("{} placement", self.placement);
        }
        if self.header.is_empty() {
            return "The vault's default header".to_owned();
        }
        format!("{}: {}", self.header, self.template)
    }
}

/// What the "Allow use" form asks for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Grant {
    pub kind: PrincipalKind,
    pub reference: String,
    pub workflows: Vec<String>,
    pub origins: Vec<String>,
    /// Hand the value to the workflow, instead of the vault using it for it.
    pub release: bool,
    /// Where it may be sent. None at all removes the binding.
    pub hosts: Vec<String>,
    pub methods: Vec<String>,
    /// The header the vault puts the value in, and its template; `None` keeps a binding that
    /// places it otherwise.
    pub header: Option<(String, String)>,
}

impl Grant {
    /// What's missing, in the order the form asks for it.
    pub fn check(&self, rules: &[Value]) -> Result<(), &'static str> {
        if self.reference.is_empty() {
            return Err("Say who may use it.");
        }
        if self.workflows.is_empty() {
            return Err("Choose at least one workflow that may use it.");
        }
        if self.origins.is_empty() {
            return Err("Choose how those runs may be started.");
        }
        if !self.hosts.is_empty() {
            if self.hosts.iter().any(|h| h.is_empty() || h.contains('@')) {
                return Err("Write each host as a name, like api.example.org.");
            }
            if self.methods.is_empty() {
                return Err("Choose at least one HTTP method.");
            }
            if let Some((name, template)) = &self.header
                && (name.is_empty() || !template.contains("{value}"))
            {
                return Err("Name the header, and keep {value} in its template.");
            }
        }
        if rules.len() >= MAX_RULES {
            return Err("A secret takes at most 32 rules: remove one first.");
        }
        Ok(())
    }

    /// The rule to add, named after who it's for (a name no other rule has).
    pub fn rule(&self, rules: &[Value]) -> Value {
        let subject: String = self
            .reference
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .take(32)
            .collect();
        let base = format!("{}-{subject}", self.kind.wire().replace('_', "-"));
        let taken = |name: &str| {
            rules
                .iter()
                .any(|r| r.get("name").and_then(Value::as_str) == Some(name))
        };
        let mut name = base.clone();
        let mut n = 2;
        while taken(&name) {
            name = format!("{base}-{n}");
            n += 1;
        }
        json!({
            "name": name,
            "principals": [{ "kind": self.kind.wire(), "ref": self.reference }],
            "consumers": self.workflows,
            "modes": [if self.release { "release" } else { "broker" }],
            "origins": self.origins,
        })
    }

    /// The binding to write over `current`: `None` leaves it as it is, `Null` removes it.
    pub fn usage(&self, current: Option<&Value>) -> Option<Value> {
        if self.hosts.is_empty() {
            return current.map(|_| Value::Null);
        }
        let mut out = current
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        out.insert("allowed_hosts".into(), json!(self.hosts));
        out.insert("methods".into(), json!(self.methods));
        if let Some((name, template)) = &self.header {
            let mut placement: Map<String, Value> = out
                .get("placement")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            placement.insert("kind".into(), "header".into());
            placement.insert("name".into(), name.clone().into());
            placement.insert("template".into(), template.clone().into());
            out.insert("placement".into(), Value::Object(placement));
        }
        let out = Value::Object(out);
        (current != Some(&out)).then_some(out)
    }

    /// What applying it does, as `(label, value)` lines.
    pub fn review(
        &self,
        rules: &[Value],
        usage: Option<&Value>,
        saved: &[SavedWorkflow],
    ) -> Vec<(&'static str, String)> {
        let rule = Rule::parse(&self.rule(rules));
        let mut lines = vec![
            ("Who", rule.who()),
            ("Workflows", rule.through(saved)),
            (
                "Runs started",
                self.origins
                    .iter()
                    .map(|o| origin_words(o))
                    .collect::<Vec<_>>()
                    .join(", "),
            ),
            (
                "The value",
                if self.release {
                    "Handed to the workflow, which can read it"
                } else {
                    "Used by the vault, never revealed"
                }
                .to_owned(),
            ),
        ];
        let now = usage.map(Usage::parse).unwrap_or_default();
        let hosts = |h: &[String]| {
            if h.is_empty() {
                "nowhere".to_owned()
            } else {
                h.join(", ")
            }
        };
        match self.usage(usage) {
            None if self.hosts.is_empty() => lines.push((
                "Sent to",
                "Nowhere: HTTP calls through the vault stay blocked".to_owned(),
            )),
            None => lines.push(("Sent to", format!("{} (unchanged)", hosts(&now.hosts)))),
            Some(Value::Null) => lines.push((
                "Sent to",
                format!(
                    "Nowhere (was {}): the binding is removed",
                    hosts(&now.hosts)
                ),
            )),
            Some(new) => {
                let new = Usage::parse(&new);
                lines.push((
                    "Sent to",
                    format!("{} (was {})", hosts(&new.hosts), hosts(&now.hosts)),
                ));
                lines.push((
                    "Sent as",
                    format!("{} · {}", new.methods.join(", "), new.placement_words()),
                ));
            }
        }
        lines
    }
}

/// `rules` without `rule`.
pub fn without(rules: &[Value], rule: &Value) -> Vec<Value> {
    rules.iter().filter(|r| *r != rule).cloned().collect()
}

/// The items of "a.example.org, b.example.org" (commas, spaces or lines), once each.
pub fn split_list(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in text.split(|c: char| c == ',' || c.is_whitespace()) {
        if !item.is_empty() && !out.iter().any(|o| o == item) {
            out.push(item.to_owned());
        }
    }
    out
}

/// `https://API.example.org/v1` → `api.example.org`.
pub fn host_only(item: &str) -> String {
    let rest = item.split_once("://").map_or(item, |(_, r)| r);
    rest.split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .trim_end_matches('.')
        .to_ascii_lowercase()
}

/// A member, agent or API token the secret's history names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Known {
    pub kind: PrincipalKind,
    pub reference: String,
    /// Where it was seen.
    pub seen: String,
}

/// Who wrote, used or was refused the secret: what the form offers instead of typing an id.
pub fn known_principals(detail: &SecretDetail, activity: &[AuditEvent]) -> Vec<Known> {
    let writers = detail.versions.iter().rev().filter_map(|v| {
        let (kind, id) = v.created_by.split_once(':')?;
        Some((kind, id, format!("wrote v{}", v.version)))
    });
    let users = activity.iter().map(|e| {
        let seen = if e.outcome == "denied" {
            "was refused"
        } else {
            "in activity"
        };
        (
            e.principal_kind.as_str(),
            e.principal_ref.as_str(),
            seen.to_owned(),
        )
    });
    let mut out: Vec<Known> = Vec::new();
    for (kind, reference, seen) in writers.chain(users) {
        let Some(kind) = PrincipalKind::from_wire(kind) else {
            continue;
        };
        if kind == PrincipalKind::Role
            || reference.is_empty()
            || out
                .iter()
                .any(|k| k.kind == kind && k.reference == reference)
        {
            continue;
        }
        out.push(Known {
            kind,
            reference: reference.to_owned(),
            seen,
        });
    }
    out
}

/// An audit event's operation in words: "Used", "Access changed".
pub fn operation_words(operation: &str) -> &str {
    match operation {
        "secret.use" => "Used",
        "secret.write" => "New version",
        "secret.rules.set" => "Access changed",
        "secret.usage.set" => "Destinations set",
        "secret.delete" => "Versions deleted",
        "secret.destroy" => "Versions destroyed",
        "secret.undelete" => "Versions restored",
        "secret.metadata.delete" => "Secret deleted",
        other => other,
    }
}

/// The vault's reason, plainer where passGUI knows it. Empty when it adds nothing.
pub fn reason_words(reason: &str) -> String {
    match reason {
        "rule: no_rules" => "No rule lets anyone use it".to_owned(),
        "rule: principal_not_allowed" => "No rule names who asked".to_owned(),
        "admin" | "usage set" => String::new(),
        "1 rules" => "1 rule".to_owned(),
        "0 rules" => "No rules left".to_owned(),
        other => other.to_owned(),
    }
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn plain(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_owned)
}

pub fn capitalized(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grant() -> Grant {
        Grant {
            kind: PrincipalKind::Role,
            reference: "admin".into(),
            workflows: vec!["vault.http.request".into()],
            origins: vec!["manual".into()],
            release: false,
            hosts: vec!["api.example.org".into()],
            methods: vec!["GET".into()],
            header: Some((DEFAULT_HEADER.into(), DEFAULT_TEMPLATE.into())),
        }
    }

    #[test]
    fn a_grant_needs_what_the_vault_requires() {
        assert!(grant().check(&[]).is_ok());
        let missing = |f: fn(&mut Grant)| {
            let mut g = grant();
            f(&mut g);
            g.check(&[]).is_err()
        };
        assert!(missing(|g| g.reference.clear()));
        assert!(missing(|g| g.workflows.clear()), "consumers are required");
        assert!(missing(|g| g.origins.clear()), "origins are required");
        assert!(missing(|g| g.methods.clear()));
        assert!(missing(
            |g| g.header = Some(("X-Key".into(), "no slot".into()))
        ));
        let full = vec![json!({}); MAX_RULES];
        assert!(grant().check(&full).is_err());
    }

    #[test]
    fn a_rule_takes_a_free_name() {
        let first = grant().rule(&[]);
        assert_eq!(first["name"], "role-admin");
        assert_eq!(first["modes"], json!(["broker"]));
        assert_eq!(
            first["principals"],
            json!([{ "kind": "role", "ref": "admin" }])
        );
        assert_eq!(grant().rule(&[first])["name"], "role-admin-2");
    }

    #[test]
    fn the_binding_keeps_what_the_form_does_not_show() {
        let current = json!({
            "allowed_hosts": ["old.example.org"],
            "methods": ["GET"],
            "placement": { "kind": "header", "name": "Authorization", "template": "Bearer {value}", "extra": 1 },
            "timeout": 5
        });
        let next = grant().usage(Some(&current)).expect("a change");
        assert_eq!(next["allowed_hosts"], json!(["api.example.org"]));
        assert_eq!(next["timeout"], 5);
        assert_eq!(next["placement"]["extra"], 1);

        // The same hosts, methods and header: nothing to write.
        assert_eq!(grant().usage(Some(&next)), None);

        // A placement that isn't a header stays as it is.
        let other = json!({ "allowed_hosts": [], "methods": ["GET"], "placement": { "kind": "query", "name": "key" } });
        let kept = Grant {
            header: None,
            ..grant()
        }
        .usage(Some(&other))
        .unwrap();
        assert_eq!(kept["placement"], other["placement"]);

        // No hosts removes the binding, or leaves none.
        let none = Grant {
            hosts: Vec::new(),
            ..grant()
        };
        assert_eq!(none.usage(Some(&current)), Some(Value::Null));
        assert_eq!(none.usage(None), None);
    }

    #[test]
    fn reads_a_stored_rule_in_words() {
        let rule = Rule::parse(&json!({
            "name": "billing", "principals": [{ "kind": "member", "ref": "3e8a61f2c4d07b954e1a2b3c4d5e6f70" }],
            "consumers": ["stripe.*"], "modes": ["broker"], "origins": ["manual", "schedule"],
            "destinations": [], "limits": { "per_hour": 200 }
        }));
        assert_eq!(rule.who(), "Member 3e8a61f2");
        assert_eq!(rule.through(&[]), "Any stripe workflow");
        assert_eq!(
            rule.conditions(),
            "The value is never revealed · Runs: Manual, Schedule · per_hour 200"
        );
        assert_eq!(principal_words("role", "admin"), "role admin");
        assert_eq!(principal_words("api_token", "ci"), "API token ci");
    }

    #[test]
    fn removing_a_rule_keeps_the_others_whole() {
        let a = json!({ "name": "a", "note": "unknown field" });
        let b = json!({ "name": "b" });
        assert_eq!(without(&[a.clone(), b.clone()], &b), vec![a]);
    }

    #[test]
    fn says_the_vaults_reasons_plainly() {
        assert_eq!(reason_words("rule: no_rules"), "No rule lets anyone use it");
        assert_eq!(reason_words("1 rules"), "1 rule");
        assert_eq!(reason_words("admin"), "");
        assert_eq!(reason_words("rule role-admin"), "rule role-admin");
    }

    #[test]
    fn splits_lists_and_trims_addresses_to_hosts() {
        assert_eq!(split_list(" a.io, b.io\nA a.io,"), ["a.io", "b.io", "A"]);
        assert_eq!(
            host_only("https://API.example.org/v1?x=1"),
            "api.example.org"
        );
        assert_eq!(host_only("api.example.org."), "api.example.org");
    }

    #[test]
    fn offers_the_principals_the_history_names() {
        let detail = SecretDetail {
            versions: vec![super::super::client::VersionInfo {
                version: 2,
                state: "active".into(),
                created_at: String::new(),
                created_by: "member:0000f0f2".into(),
            }],
            ..Default::default()
        };
        let event = |kind: &str, id: &str, outcome: &str| AuditEvent {
            principal_kind: kind.into(),
            principal_ref: id.into(),
            outcome: outcome.into(),
            ..Default::default()
        };
        let known = known_principals(
            &detail,
            &[
                event("member", "0000f0f2", "allowed"),
                event("agent", "0b9f2d11", "denied"),
                event("system", "x", "allowed"),
            ],
        );
        let shown: Vec<_> = known
            .iter()
            .map(|k| (k.kind, k.reference.as_str(), k.seen.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                (PrincipalKind::Member, "0000f0f2", "wrote v2"),
                (PrincipalKind::Agent, "0b9f2d11", "was refused"),
            ]
        );
    }
}
