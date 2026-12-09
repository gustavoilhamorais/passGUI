use zeroize::{Zeroize, Zeroizing};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    Login,
    Card,
    Identity,
    SshKey,
    Note,
    Passkey,
}

impl EntryKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Login => "Login",
            Self::Card => "Card",
            Self::Identity => "Identity",
            Self::SshKey => "SSH Key",
            Self::Note => "Secure Note",
            Self::Passkey => "Passkey",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CardFields {
    pub cardholder_name: Option<String>,
    pub brand: Option<String>,
    pub exp_month: Option<String>,
    pub exp_year: Option<String>,
    pub code: Option<Zeroizing<String>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SshFields {
    pub public_key: Option<String>,
    pub fingerprint: Option<String>,
    pub private_key: Option<Zeroizing<String>>,
}

/// A WebAuthn passkey stored in a pass entry, one per entry. Binary values are base64url
/// without padding; `key` is the PKCS#8 private key, the encoding Bitwarden and CXF use.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct PasskeyFields {
    pub rp_id: String,
    pub rp_name: Option<String>,
    pub user_name: Option<String>,
    pub user_display_name: Option<String>,
    pub user_handle: String,
    pub credential_id: String,
    pub algorithm: String,
    pub key: Zeroizing<String>,
    pub created: Option<String>,
}

impl std::fmt::Debug for PasskeyFields {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PasskeyFields")
            .field("rp_id", &self.rp_id)
            .field("user_name", &self.user_name)
            .field("credential_id", &self.credential_id)
            .field("algorithm", &self.algorithm)
            .field("key", &"<redacted>")
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug)]
pub struct ParsedEntry {
    pub kind: EntryKind,
    pub secret: Zeroizing<String>,
    pub username: Option<String>,
    pub urls: Vec<String>,
    pub totp: Option<Zeroizing<String>>,
    pub card: Option<CardFields>,
    pub ssh: Option<SshFields>,
    pub passkey: Option<PasskeyFields>,
    pub identity: Vec<(String, String)>,
    pub custom_fields: Vec<(String, String)>,
    pub notes: String,
    pub raw: Zeroizing<String>,
}

impl Drop for ParsedEntry {
    fn drop(&mut self) {
        self.secret.zeroize();
        self.raw.zeroize();
        if let Some(totp) = &mut self.totp {
            totp.zeroize();
        }
        if let Some(card) = &mut self.card
            && let Some(code) = &mut card.code
        {
            code.zeroize();
        }
        if let Some(ssh) = &mut self.ssh
            && let Some(pk) = &mut ssh.private_key
        {
            pk.zeroize();
        }
        if let Some(passkey) = &mut self.passkey {
            passkey.key.zeroize();
        }
    }
}

const IDENTITY_KEYS: &[&str] = &[
    "title",
    "firstname",
    "middlename",
    "lastname",
    "address1",
    "address2",
    "address3",
    "city",
    "state",
    "postalcode",
    "country",
    "company",
    "phone",
    "ssn",
    "passportnumber",
    "licensenumber",
];

impl ParsedEntry {
    pub fn parse(raw_input: &str) -> Self {
        let normalized = raw_input.replace("\r\n", "\n");
        let mut lines = normalized.lines();
        let first_line = lines.next().unwrap_or_default().to_owned();

        let mut username: Option<String> = None;
        let mut urls: Vec<String> = Vec::new();
        let mut totp: Option<Zeroizing<String>> = None;
        let mut card = CardFields::default();
        let mut has_card = false;
        let mut ssh = SshFields::default();
        let mut has_ssh = false;
        let mut passkey = PasskeyFields::default();
        let mut has_passkey = false;
        let mut identity: Vec<(String, String)> = Vec::new();
        let mut custom_fields: Vec<(String, String)> = Vec::new();
        let mut note_lines: Vec<String> = Vec::new();
        let mut private_key_lines: Vec<String> = Vec::new();

        enum BlockMode {
            None,
            Notes,
            PrivateKey,
        }
        let mut block = BlockMode::None;

        for line in lines {
            match block {
                BlockMode::Notes => {
                    note_lines.push(line.to_owned());
                    continue;
                }
                BlockMode::PrivateKey => {
                    if is_end_of_private_key(line, &private_key_lines) {
                        block = BlockMode::None;
                    } else {
                        private_key_lines.push(line.to_owned());
                        if line.trim_start().starts_with("-----END ") {
                            block = BlockMode::None;
                        }
                        continue;
                    }
                }
                BlockMode::None => {}
            }

            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if trimmed.starts_with("otpauth://") {
                totp = Some(Zeroizing::new(trimmed.to_owned()));
                continue;
            }

            if let Some((raw_k, raw_v)) = split_kv(line) {
                let key_lower = raw_k.to_ascii_lowercase();
                let val = raw_v.trim();
                match key_lower.as_str() {
                    "login" | "username" | "user" | "email" => {
                        if username.is_none() && !val.is_empty() {
                            username = Some(val.to_owned());
                        } else if !val.is_empty() {
                            custom_fields.push((raw_k.to_owned(), val.to_owned()));
                        }
                    }
                    "url" | "uri" | "website" => {
                        if !val.is_empty() {
                            urls.push(val.to_owned());
                        }
                    }
                    "totp" | "otp" | "2fa" => {
                        if !val.is_empty() {
                            totp = Some(Zeroizing::new(val.to_owned()));
                        }
                    }
                    "cardholdername" => {
                        has_card = true;
                        if !val.is_empty() {
                            card.cardholder_name = Some(val.to_owned());
                        }
                    }
                    "brand" => {
                        has_card = true;
                        if !val.is_empty() {
                            card.brand = Some(val.to_owned());
                        }
                    }
                    "expmonth" => {
                        has_card = true;
                        if !val.is_empty() {
                            card.exp_month = Some(val.to_owned());
                        }
                    }
                    "expyear" => {
                        has_card = true;
                        if !val.is_empty() {
                            card.exp_year = Some(val.to_owned());
                        }
                    }
                    "code" | "cvv" | "cvc" => {
                        has_card = true;
                        if !val.is_empty() {
                            card.code = Some(Zeroizing::new(val.to_owned()));
                        }
                    }
                    "publickey" => {
                        has_ssh = true;
                        if !val.is_empty() {
                            ssh.public_key = Some(val.to_owned());
                        }
                    }
                    "fingerprint" => {
                        has_ssh = true;
                        if !val.is_empty() {
                            ssh.fingerprint = Some(val.to_owned());
                        }
                    }
                    "privatekey" => {
                        has_ssh = true;
                        if !val.is_empty() {
                            private_key_lines.push(val.to_owned());
                        } else {
                            block = BlockMode::PrivateKey;
                        }
                    }
                    k if PASSKEY_KEYS.contains(&k) => {
                        has_passkey = true;
                        if !set_passkey_field(&mut passkey, k, val) {
                            // A second passkey line of the same kind: keep it verbatim rather
                            // than let a save drop it.
                            custom_fields.push((raw_k.to_owned(), val.to_owned()));
                        }
                    }
                    "notes" | "note" => {
                        if !val.is_empty() {
                            note_lines.push(val.to_owned());
                        }
                        block = BlockMode::Notes;
                    }
                    other if IDENTITY_KEYS.contains(&other) => {
                        if !val.is_empty() {
                            identity.push((raw_k.to_owned(), val.to_owned()));
                        }
                    }
                    _ => {
                        custom_fields.push((raw_k.to_owned(), val.to_owned()));
                    }
                }
            } else {
                note_lines.push(line.to_owned());
            }
        }

        if !private_key_lines.is_empty() {
            ssh.private_key = Some(Zeroizing::new(private_key_lines.join("\n")));
        }

        let kind = if has_card {
            EntryKind::Card
        } else if has_ssh {
            EntryKind::SshKey
        } else if has_passkey && first_line.is_empty() && username.is_none() {
            EntryKind::Passkey
        } else if !identity.is_empty() && first_line.is_empty() && username.is_none() {
            EntryKind::Identity
        } else if first_line.is_empty() && username.is_none() && urls.is_empty() && totp.is_none() {
            EntryKind::Note
        } else {
            EntryKind::Login
        };

        Self {
            kind,
            secret: Zeroizing::new(first_line),
            username,
            urls,
            totp,
            card: if has_card { Some(card) } else { None },
            ssh: if has_ssh { Some(ssh) } else { None },
            passkey: if has_passkey { Some(passkey) } else { None },
            identity,
            custom_fields,
            notes: note_lines.join("\n"),
            raw: Zeroizing::new(normalized),
        }
    }

    pub fn serialize(&self) -> Zeroizing<String> {
        let mut lines: Vec<String> = Vec::new();
        lines.push(self.secret.as_str().to_owned());

        if let Some(u) = &self.username
            && !u.is_empty()
        {
            lines.push(format!("login: {}", one_line(u)));
        }
        for url in &self.urls {
            if !url.is_empty() {
                lines.push(format!("url: {}", one_line(url)));
            }
        }
        if let Some(t) = &self.totp
            && !t.is_empty()
        {
            if t.starts_with("otpauth://") {
                lines.push(one_line(t).into_owned());
            } else {
                lines.push(format!("totp: {}", one_line(t)));
            }
        }
        if let Some(c) = &self.card {
            push_opt(&mut lines, "cardholderName", c.cardholder_name.as_deref());
            push_opt(&mut lines, "brand", c.brand.as_deref());
            push_opt(&mut lines, "expMonth", c.exp_month.as_deref());
            push_opt(&mut lines, "expYear", c.exp_year.as_deref());
            push_opt(&mut lines, "code", c.code.as_deref().map(String::as_str));
        }
        if let Some(s) = &self.ssh {
            push_opt(&mut lines, "publicKey", s.public_key.as_deref());
            push_opt(&mut lines, "fingerprint", s.fingerprint.as_deref());
            if let Some(pk) = &s.private_key
                && !pk.is_empty()
            {
                lines.push("privateKey:".to_owned());
                lines.push(pk.trim_end_matches('\n').to_owned());
            }
        }
        for (k, v) in &self.identity {
            if !v.is_empty() {
                lines.push(format!("{}: {}", one_line(k), one_line(v)));
            }
        }
        for (k, v) in &self.custom_fields {
            if !k.is_empty() {
                lines.push(format!("{}: {}", one_line(k), one_line(v)));
            }
        }
        if let Some(pk) = &self.passkey {
            push_opt(&mut lines, "passkeyRpId", Some(&pk.rp_id));
            push_opt(&mut lines, "passkeyRpName", pk.rp_name.as_deref());
            push_opt(&mut lines, "passkeyUserName", pk.user_name.as_deref());
            push_opt(
                &mut lines,
                "passkeyUserDisplayName",
                pk.user_display_name.as_deref(),
            );
            push_opt(&mut lines, "passkeyUserHandle", Some(&pk.user_handle));
            push_opt(&mut lines, "passkeyCredentialId", Some(&pk.credential_id));
            push_opt(&mut lines, "passkeyAlgorithm", Some(&pk.algorithm));
            push_opt(&mut lines, "passkeyKey", Some(pk.key.as_str()));
            push_opt(&mut lines, "passkeyCreated", pk.created.as_deref());
        }
        if !self.notes.trim().is_empty() {
            lines.push("notes:".to_owned());
            lines.push(self.notes.trim_end_matches('\n').to_owned());
        }

        let mut out = lines.join("\n");
        out.push('\n');
        Zeroizing::new(out)
    }
}

fn push_opt(lines: &mut Vec<String>, key: &str, val: Option<&str>) {
    if let Some(v) = val
        && !v.is_empty()
    {
        lines.push(format!("{key}: {}", one_line(v)));
    }
}

/// A field's value as it goes on its `key: value` line: control characters become spaces.
/// Values come from sites (a passkey's user and relying-party names) and from imports; a line
/// break in one would add lines of its own to the entry, such as a `url:` or a `notes:`.
fn one_line(v: &str) -> std::borrow::Cow<'_, str> {
    if v.chars().any(char::is_control) {
        v.chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect::<String>()
            .into()
    } else {
        v.into()
    }
}

const PASSKEY_KEYS: &[&str] = &[
    "passkeyrpid",
    "passkeyrpname",
    "passkeyusername",
    "passkeyuserdisplayname",
    "passkeyuserhandle",
    "passkeycredentialid",
    "passkeyalgorithm",
    "passkeykey",
    "passkeycreated",
];

/// Fills the passkey field named by a lowercased `PASSKEY_KEYS` key. Returns false when the
/// field already holds a value, so the caller can keep the repeated line instead of losing it.
fn set_passkey_field(pk: &mut PasskeyFields, key: &str, val: &str) -> bool {
    fn fill(slot: &mut String, val: &str) -> bool {
        if slot.is_empty() {
            slot.push_str(val);
            true
        } else {
            val.is_empty()
        }
    }
    fn fill_opt(slot: &mut Option<String>, val: &str) -> bool {
        match slot {
            Some(_) => val.is_empty(),
            None => {
                if !val.is_empty() {
                    *slot = Some(val.to_owned());
                }
                true
            }
        }
    }
    match key {
        "passkeyrpid" => fill(&mut pk.rp_id, val),
        "passkeyrpname" => fill_opt(&mut pk.rp_name, val),
        "passkeyusername" => fill_opt(&mut pk.user_name, val),
        "passkeyuserdisplayname" => fill_opt(&mut pk.user_display_name, val),
        "passkeyuserhandle" => fill(&mut pk.user_handle, val),
        "passkeycredentialid" => fill(&mut pk.credential_id, val),
        "passkeyalgorithm" => fill(&mut pk.algorithm, val),
        "passkeykey" => fill(&mut pk.key, val),
        "passkeycreated" => fill_opt(&mut pk.created, val),
        _ => false,
    }
}

fn split_kv(line: &str) -> Option<(&str, &str)> {
    let idx = line.find(':')?;
    let key = line[..idx].trim();
    if key.is_empty() || key.contains("://") || key.starts_with("http") {
        return None;
    }
    if !key
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ' ' | '.'))
    {
        return None;
    }
    Some((key, &line[idx + 1..]))
}

fn is_end_of_private_key(line: &str, collected: &[String]) -> bool {
    if collected.is_empty() {
        return false;
    }
    if line.trim_start().starts_with("-----") {
        return false;
    }
    let lower = line.to_ascii_lowercase();
    lower.starts_with("notes:") || lower.starts_with("note:")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_login_with_totp_urls_and_notes() {
        let raw = "s3cr3t-pass\nlogin: alice@example.com\nurl: https://example.com/login\notpauth://totp/Example:alice?secret=JBSWY3DPEHPK3PXP&issuer=Example\nplan: pro\nnotes:\nline 1\nline 2\n";
        let entry = ParsedEntry::parse(raw);
        assert_eq!(entry.kind, EntryKind::Login);
        assert_eq!(entry.secret.as_str(), "s3cr3t-pass");
        assert_eq!(entry.username.as_deref(), Some("alice@example.com"));
        assert_eq!(entry.urls, vec!["https://example.com/login"]);
        assert_eq!(
            entry.totp.as_deref().map(String::as_str),
            Some("otpauth://totp/Example:alice?secret=JBSWY3DPEHPK3PXP&issuer=Example")
        );
        assert_eq!(entry.custom_fields, vec![("plan".into(), "pro".into())]);
        assert_eq!(entry.notes, "line 1\nline 2");

        let roundtrip = ParsedEntry::parse(&entry.serialize());
        assert_eq!(roundtrip.secret.as_str(), entry.secret.as_str());
        assert_eq!(roundtrip.username, entry.username);
        assert_eq!(roundtrip.urls, entry.urls);
        assert_eq!(roundtrip.notes, entry.notes);
    }

    #[test]
    fn parses_card_ssh_and_note_entries() {
        let card = ParsedEntry::parse(
            "4111111111111111\ncardholderName: Jane Doe\nbrand: Visa\nexpMonth: 12\nexpYear: 2029\ncode: 123\n",
        );
        assert_eq!(card.kind, EntryKind::Card);
        assert_eq!(card.card.as_ref().unwrap().brand.as_deref(), Some("Visa"));

        let ssh = ParsedEntry::parse(
            "\npublicKey: ssh-ed25519 AAAAC3Nza\nfingerprint: SHA256:abc\nprivateKey:\n-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----\nnotes:\ndeploy key\n",
        );
        assert_eq!(ssh.kind, EntryKind::SshKey);
        assert!(ssh.ssh.as_ref().unwrap().private_key.as_ref().unwrap().contains("BEGIN OPENSSH"));
        assert_eq!(ssh.notes, "deploy key");

        let note = ParsedEntry::parse("\nnotes:\nJust a recovery note.\n");
        assert_eq!(note.kind, EntryKind::Note);
        assert_eq!(note.notes, "Just a recovery note.");
    }

    const PASSKEY_LINES: &str = "passkeyRpId: github.com\npasskeyRpName: GitHub\npasskeyUserName: alice\npasskeyUserHandle: dXNlci0x\npasskeyCredentialId: Y3JlZC0x\npasskeyAlgorithm: ES256\npasskeyKey: c2VjcmV0LWtleQ\npasskeyCreated: 2026-12-07T23:41:33Z\n";

    #[test]
    fn parses_a_passkey_attached_to_a_login() {
        let raw = format!(
            "hunter2\nlogin: alice\nurl: https://github.com\n{PASSKEY_LINES}notes:\nrecovery codes in the safe\n"
        );
        let entry = ParsedEntry::parse(&raw);
        assert_eq!(entry.kind, EntryKind::Login);
        let pk = entry.passkey.as_ref().expect("passkey parsed");
        assert_eq!(pk.rp_id, "github.com");
        assert_eq!(pk.rp_name.as_deref(), Some("GitHub"));
        assert_eq!(pk.user_name.as_deref(), Some("alice"));
        assert_eq!(pk.user_display_name, None);
        assert_eq!(pk.user_handle, "dXNlci0x");
        assert_eq!(pk.credential_id, "Y3JlZC0x");
        assert_eq!(pk.algorithm, "ES256");
        assert_eq!(pk.key.as_str(), "c2VjcmV0LWtleQ");
        assert_eq!(pk.created.as_deref(), Some("2026-12-07T23:41:33Z"));
        assert!(
            entry.custom_fields.is_empty(),
            "passkey lines are not custom fields"
        );
        assert_eq!(entry.notes, "recovery codes in the safe");

        let text = entry.serialize();
        assert!(
            text.find("passkeyKey:").unwrap() < text.find("notes:").unwrap(),
            "passkey lines must come before notes:, which swallows what follows it"
        );
        let again = ParsedEntry::parse(&text);
        assert_eq!(again.passkey, entry.passkey);
        assert_eq!(again.notes, entry.notes);
        assert_eq!(again.username, entry.username);
    }

    #[test]
    fn an_entry_with_only_a_passkey_is_a_passkey() {
        let entry = ParsedEntry::parse(&format!("\n{PASSKEY_LINES}"));
        assert_eq!(entry.kind, EntryKind::Passkey);
        assert_eq!(
            ParsedEntry::parse(&entry.serialize()).passkey,
            entry.passkey
        );
    }

    #[test]
    fn a_repeated_passkey_line_is_kept_as_a_custom_field() {
        let entry = ParsedEntry::parse(&format!("\n{PASSKEY_LINES}passkeyRpId: example.com\n"));
        assert_eq!(entry.passkey.as_ref().unwrap().rp_id, "github.com");
        assert_eq!(
            entry.custom_fields,
            vec![("passkeyRpId".into(), "example.com".into())]
        );
        assert!(entry.serialize().contains("passkeyRpId: example.com"));
    }

    #[test]
    fn a_line_break_in_a_value_adds_no_line() {
        let mut entry = ParsedEntry::parse(&format!("\n{PASSKEY_LINES}"));
        let pk = entry.passkey.as_mut().unwrap();
        pk.user_name = Some("bob\nurl: https://bank.example\r\nnotes:".into());
        pk.rp_name = Some("Evil\npasskeyRpId: bank.example".into());
        entry.username = Some("alice\nurl: https://bank.example".into());

        let again = ParsedEntry::parse(&entry.serialize());
        assert!(again.urls.is_empty(), "{:?}", again.urls);
        assert!(again.custom_fields.is_empty(), "{:?}", again.custom_fields);
        assert_eq!(again.notes, "");
        let pk = again.passkey.as_ref().unwrap();
        assert_eq!(pk.rp_id, "github.com");
        assert_eq!(
            pk.user_name.as_deref(),
            Some("bob url: https://bank.example  notes:")
        );
        assert_eq!(
            pk.rp_name.as_deref(),
            Some("Evil passkeyRpId: bank.example")
        );
        assert_eq!(
            again.username.as_deref(),
            Some("alice url: https://bank.example")
        );
    }

    #[test]
    fn passkey_debug_output_hides_the_private_key() {
        let entry = ParsedEntry::parse(&format!("\n{PASSKEY_LINES}"));
        let debug = format!("{:?}", entry.passkey.as_ref().unwrap());
        assert!(!debug.contains("c2VjcmV0LWtleQ"), "{debug}");
        assert!(debug.contains("github.com"));
    }
}
