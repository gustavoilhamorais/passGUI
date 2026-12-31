//! The workflows a rule can name, by name. A rule stores a workflow type, a glob or a saved
//! workflow's ORN; people pick from names and short descriptions instead: the actions that read
//! or send a secret, the organization's saved workflows that do (`data.composition.list`), and
//! whatever else the secret's rules and history already name.

use super::access::{Rule, short_id};
use super::client::AuditEvent;

/// `(workflow type, name, what it does with the secret)`.
pub const ACTIONS: [(&str, &str, &str); 4] = [
    (
        "vault.http.request",
        "HTTP request",
        "Calls an API without revealing the secret. Set its hosts.",
    ),
    (
        "apphost.process.apply",
        "Deploy an app",
        "Runs an app with the secret in its environment.",
    ),
    (
        "apphost.job.run",
        "Run a job",
        "Runs a job with the secret in its environment.",
    ),
    (
        "apphost.process.restore",
        "Roll back an app",
        "Brings back an earlier deploy and its secrets.",
    ),
];

/// One of the organization's saved workflows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SavedWorkflow {
    /// `orn:orkestia:composition:<org>:lineage/<id>`: what a rule names.
    pub orn: String,
    pub name: String,
    pub about: String,
    pub step_types: Vec<String>,
}

impl SavedWorkflow {
    /// One of its steps reads or sends a secret.
    pub fn uses_secrets(&self) -> bool {
        self.step_types
            .iter()
            .any(|step| ACTIONS.iter().any(|(kind, ..)| kind == step))
    }

    /// `consumer` names it: its ORN, pinned to a version or not, or the type its runs have.
    fn is(&self, consumer: &str) -> bool {
        same_lineage(&self.orn, consumer)
    }
}

/// The lineage a saved workflow's ORN or run type (`virtual.<id>@<version>`) is of.
pub fn lineage(consumer: &str) -> Option<&str> {
    let id = if consumer.starts_with("orn:orkestia:composition:") {
        consumer.split_once(":lineage/")?.1
    } else {
        consumer.strip_prefix("virtual.")?
    };
    Some(id.split_once('@').map_or(id, |(id, _)| id))
}

fn same_lineage(a: &str, b: &str) -> bool {
    lineage(a).is_some_and(|id| lineage(b) == Some(id))
}

/// A rule's consumer in words: an action's or a saved workflow's name, or what a glob covers.
/// A type passGUI has no name for stays as it is.
pub fn name_of(consumer: &str, saved: &[SavedWorkflow]) -> String {
    if let Some((_, name, _)) = ACTIONS.iter().find(|(kind, ..)| *kind == consumer) {
        return (*name).to_owned();
    }
    if let Some(w) = saved.iter().find(|w| w.is(consumer)) {
        return w.name.clone();
    }
    if consumer == "*" || consumer == "**" {
        return "Any workflow".to_owned();
    }
    if let Some(namespace) = consumer.strip_suffix(".*") {
        return format!("Any {namespace} workflow");
    }
    match lineage(consumer) {
        Some(id) => format!("A saved workflow ({})", short_id(id)),
        None => consumer.to_owned(),
    }
}

/// [`name_of`] each, joined with `between`.
pub fn names(consumers: &[String], saved: &[SavedWorkflow], between: &str) -> String {
    consumers
        .iter()
        .map(|c| name_of(c, saved))
        .collect::<Vec<_>>()
        .join(between)
}

/// Where a choice comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Action,
    Saved,
    /// The secret's rules or history name it, and it isn't one of the others.
    Secret,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    /// What the rule will name.
    pub consumer: String,
    pub name: String,
    pub about: String,
    pub source: Source,
}

/// What the "Allow use" form offers.
pub fn choices(saved: &[SavedWorkflow], rules: &[Rule], activity: &[AuditEvent]) -> Vec<Choice> {
    let mut out: Vec<Choice> = ACTIONS
        .iter()
        .map(|(kind, name, about)| Choice {
            consumer: (*kind).to_owned(),
            name: (*name).to_owned(),
            about: (*about).to_owned(),
            source: Source::Action,
        })
        .collect();
    out.extend(saved.iter().filter(|w| w.uses_secrets()).map(|w| Choice {
        consumer: w.orn.clone(),
        name: w.name.clone(),
        about: w.about.clone(),
        source: Source::Saved,
    }));
    let ruled = rules
        .iter()
        .flat_map(|r| &r.consumers)
        .map(|c| (c.as_str(), "Another rule of this secret allows it."));
    let seen = activity
        .iter()
        // The vault's own runs, which write and list, aren't users of the value.
        .filter(|e| {
            !e.workflow_type.is_empty()
                && !e.workflow_type.starts_with("vault.secret.")
                && !e.workflow_type.starts_with("vault.audit.")
        })
        .map(|e| {
            let about = if e.outcome == "denied" {
                "It was refused this secret."
            } else {
                "It has used this secret."
            };
            (e.workflow_type.as_str(), about)
        });
    for (consumer, about) in ruled.chain(seen) {
        if out
            .iter()
            .any(|c| c.consumer == consumer || same_lineage(&c.consumer, consumer))
        {
            continue;
        }
        // A saved workflow is named by its ORN, not by the run type the history has.
        let known = saved.iter().find(|w| w.is(consumer));
        out.push(Choice {
            consumer: known.map_or(consumer, |w| &w.orn).to_owned(),
            name: name_of(consumer, saved),
            about: known.map_or(about, |w| &w.about).to_owned(),
            source: Source::Secret,
        });
    }
    out
}

/// The first sentence of a description: the short form of a long one.
pub fn first_sentence(text: &str) -> &str {
    let line = text.trim().lines().next().unwrap_or_default();
    for (i, c) in line.char_indices() {
        if !matches!(c, '.' | '!' | '?') {
            continue;
        }
        let rest = &line[i + c.len_utf8()..];
        // "e.g. a token" goes on: a sentence's next one starts with a capital.
        if rest.starts_with(char::is_whitespace)
            && rest.trim_start().starts_with(char::is_uppercase)
        {
            return &line[..i + c.len_utf8()];
        }
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORN: &str = "orn:orkestia:composition:0f1e:lineage/aaaabbbbccccddddeeeeffff00001111";

    fn saved(steps: &[&str]) -> SavedWorkflow {
        SavedWorkflow {
            orn: ORN.into(),
            name: "Nightly invoices".into(),
            about: "Charges invoices. Retries once.".into(),
            step_types: steps.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    #[test]
    fn every_consumer_has_words() {
        let list = [saved(&[])];
        assert_eq!(name_of("vault.http.request", &list), "HTTP request");
        assert_eq!(name_of(ORN, &list), "Nightly invoices");
        assert_eq!(name_of(&format!("{ORN}@3"), &list), "Nightly invoices");
        assert_eq!(
            name_of("virtual.aaaabbbbccccddddeeeeffff00001111@3", &list),
            "Nightly invoices"
        );
        assert_eq!(name_of("stripe.*", &list), "Any stripe workflow");
        assert_eq!(name_of("*", &list), "Any workflow");
        assert_eq!(name_of(ORN, &[]), "A saved workflow (aaaabbbb)");
        assert_eq!(name_of("github.repos.get", &[]), "github.repos.get");
    }

    #[test]
    fn offers_saved_workflows_that_touch_secrets_and_what_the_secret_names() {
        let rule = Rule {
            consumers: vec!["stripe.*".into(), "vault.http.request".into()],
            ..Default::default()
        };
        let event = |workflow: &str, outcome: &str| AuditEvent {
            workflow_type: workflow.into(),
            outcome: outcome.into(),
            ..Default::default()
        };
        let events = [
            event("vault.secret.write", "allowed"),
            event("runner.computer.launch", "denied"),
        ];
        let list = [saved(&["control.time.now", "vault.http.request"])];
        let offered = choices(&list, std::slice::from_ref(&rule), &events);
        let shown: Vec<_> = offered
            .iter()
            .skip(ACTIONS.len())
            .map(|c| (c.consumer.as_str(), c.name.as_str(), c.source))
            .collect();
        assert_eq!(
            shown,
            [
                (ORN, "Nightly invoices", Source::Saved),
                ("stripe.*", "Any stripe workflow", Source::Secret),
                (
                    "runner.computer.launch",
                    "runner.computer.launch",
                    Source::Secret
                ),
            ]
        );
        // One with no step for secrets isn't offered.
        assert_eq!(
            choices(&[saved(&["email.message.send"])], &[], &[]).len(),
            ACTIONS.len()
        );
    }

    #[test]
    fn the_short_form_is_the_first_sentence() {
        assert_eq!(
            first_sentence("Charges invoices. Retries once."),
            "Charges invoices."
        );
        assert_eq!(
            first_sentence("Posts e.g. notes to GitHub. Then stops."),
            "Posts e.g. notes to GitHub."
        );
        assert_eq!(
            first_sentence("Lê registros (só leitura): tudo"),
            "Lê registros (só leitura): tudo"
        );
        assert_eq!(first_sentence("First line\nsecond"), "First line");
    }
}
