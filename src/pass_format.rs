use zeroize::{Zeroize, Zeroizing};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    Login,
    Card,
    Identity,
    SshKey,
    Note,
}

impl EntryKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Login => "Login",
            Self::Card => "Card",
            Self::Identity => "Identity",
            Self::SshKey => "SSH Key",
            Self::Note => "Secure Note",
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

#[derive(Clone, Debug)]
pub struct ParsedEntry {
    pub kind: EntryKind,
    pub secret: Zeroizing<String>,
    pub username: Option<String>,
    pub urls: Vec<String>,
    pub totp: Option<Zeroizing<String>>,
    pub card: Option<CardFields>,
    pub ssh: Option<SshFields>,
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
            lines.push(format!("login: {u}"));
        }
        for url in &self.urls {
            if !url.is_empty() {
                lines.push(format!("url: {url}"));
            }
        }
        if let Some(t) = &self.totp
            && !t.is_empty()
        {
            if t.starts_with("otpauth://") {
                lines.push(t.as_str().to_owned());
            } else {
                lines.push(format!("totp: {}", t.as_str()));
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
                lines.push(format!("{k}: {v}"));
            }
        }
        for (k, v) in &self.custom_fields {
            if !k.is_empty() {
                lines.push(format!("{k}: {v}"));
            }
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
        lines.push(format!("{key}: {v}"));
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
}
