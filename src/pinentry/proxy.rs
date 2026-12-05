//! The Assuan side of `passgui-pinentry`: it sits between gpg-agent and a real pinentry
//! (pinentry-mac), forwards every command, and answers `GETPIN` itself from the Keychain when
//! the user confirms with Touch ID.
//!
//! Saving and answering from the Keychain only happens when gpg-agent allows an external
//! password cache (`OPTION allow-external-password-cache`, which passGUI's "Require passphrase"
//! turns off with `no-allow-external-cache`) and names the key (`SETKEYINFO n/<keygrip>`).

use std::io::{self, BufRead, Write};
use zeroize::Zeroizing;

/// Where saved passphrases live and how the user confirms reading one.
pub trait Store {
    /// Whether a passphrase is saved for `keygrip` (no prompt).
    fn has(&self, keygrip: &str) -> bool;
    /// Asks the user to confirm (Touch ID), then returns the saved passphrase.
    fn unlock(&self, keygrip: &str, reason: &str) -> Option<Zeroizing<String>>;
    fn save(&self, keygrip: &str, passphrase: &str);
    fn forget(&self, keygrip: &str);
}

/// The real pinentry behind this one.
pub trait Backend {
    /// Sends one command line and returns its response lines, up to and including the final
    /// `OK` or `ERR` line.
    fn call(&mut self, line: &str) -> io::Result<Vec<String>>;
}

#[derive(Default)]
struct Session {
    external_cache: bool,
    keyinfo: Option<String>,
    description: Option<String>,
    retry: bool,
}

/// The final line of a successful Assuan response.
const OK: &str = "OK";

/// Runs one gpg-agent connection: reads commands from `input`, answers on `output`.
pub fn serve(
    input: &mut dyn BufRead,
    output: &mut dyn Write,
    backend: &mut dyn Backend,
    store: &dyn Store,
) -> io::Result<()> {
    writeln!(output, "OK Pleased to meet you")?;
    output.flush()?;
    let mut session = Session::default();
    let mut line = String::new();
    loop {
        line.clear();
        if input.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let cmd = line.trim_end_matches(['\r', '\n']);
        let (verb, arg) = cmd.split_once(' ').unwrap_or((cmd, ""));
        let verb = verb.to_ascii_uppercase();
        let replies = match verb.as_str() {
            "OPTION" if is_external_cache_option(arg) => {
                session.external_cache = true;
                vec![OK.to_owned()]
            }
            "GETPIN" => getpin(cmd, &mut session, backend, store)?,
            _ => {
                match verb.as_str() {
                    "SETKEYINFO" => session.keyinfo = Some(arg.trim().to_owned()),
                    "SETDESC" => session.description = Some(unescape(arg).to_string()),
                    "SETERROR" => session.retry = true,
                    "RESET" => {
                        session.keyinfo = None;
                        session.description = None;
                        session.retry = false;
                    }
                    _ => {}
                }
                backend.call(cmd)?
            }
        };
        for r in &replies {
            writeln!(output, "{r}")?;
        }
        output.flush()?;
        if verb == "BYE" {
            return Ok(());
        }
    }
}

fn is_external_cache_option(arg: &str) -> bool {
    let name = arg.split(['=', ' ']).next().unwrap_or("");
    name.trim_start_matches("--")
        .eq_ignore_ascii_case("allow-external-password-cache")
}

fn getpin(
    cmd: &str,
    session: &mut Session,
    backend: &mut dyn Backend,
    store: &dyn Store,
) -> io::Result<Vec<String>> {
    let retry = std::mem::take(&mut session.retry);
    let grip = session
        .external_cache
        .then(|| session.keyinfo.as_deref().and_then(keygrip_of_keyinfo))
        .flatten()
        .map(str::to_owned);

    if let Some(grip) = &grip {
        if retry {
            // gpg-agent asks again after a bad passphrase: the saved one (if it was ours) is
            // stale, so drop it and let the user type the new one.
            store.forget(grip);
        } else if store.has(grip) {
            let reason = touch_id_reason(session.description.as_deref());
            if let Some(pin) = store.unlock(grip, &reason) {
                return Ok(vec![format!("D {}", escape(&pin)), OK.to_owned()]);
            }
        }
    }

    let replies = backend.call(cmd)?;
    if let Some(grip) = &grip
        && replies.last().is_some_and(|l| l == OK)
        && let Some(data) = replies.iter().find_map(|l| l.strip_prefix("D "))
    {
        let pin = unescape(data);
        if !pin.is_empty() {
            store.save(grip, &pin);
        }
    }
    Ok(replies)
}

/// See `keychain::keygrip_of_keyinfo`; repeated here so the protocol has no platform code.
fn keygrip_of_keyinfo(keyinfo: &str) -> Option<&str> {
    let grip = keyinfo
        .strip_prefix("n/")
        .or_else(|| keyinfo.strip_prefix("s/"))
        .unwrap_or(keyinfo);
    let valid = !grip.is_empty() && grip.bytes().all(|b| b.is_ascii_hexdigit());
    valid.then_some(grip)
}

/// What the Touch ID sheet says after "passgui-pinentry is trying to …": the key's user ID
/// from gpg-agent's description (its first quoted part) when there is one.
pub fn touch_id_reason(description: Option<&str>) -> String {
    let uid = description.and_then(|d| {
        let start = d.find('"')? + 1;
        let len = d[start..].find('"')?;
        Some(&d[start..start + len]).filter(|s| !s.is_empty())
    });
    match uid {
        Some(uid) => format!("unlock the GnuPG key of {uid}"),
        None => "unlock your GnuPG key".to_owned(),
    }
}

/// Assuan percent-escaping for a `D` line: `%`, CR and LF.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '%' => out.push_str("%25"),
            '\r' => out.push_str("%0D"),
            '\n' => out.push_str("%0A"),
            c => out.push(c),
        }
    }
    out
}

/// Undoes Assuan percent-escaping (`%XX`, any byte).
pub fn unescape(s: &str) -> Zeroizing<String> {
    let bytes = s.as_bytes();
    let mut out = Zeroizing::new(Vec::with_capacity(bytes.len()));
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push(hi << 4 | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Zeroizing::new(String::from_utf8_lossy(&out).into_owned())
}

fn hex(b: u8) -> Option<u8> {
    (b as char).to_digit(16).map(|d| d as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::io::Cursor;

    const GRIP: &str = "0123456789ABCDEF0123456789ABCDEF01234567";

    #[derive(Default)]
    struct FakeStore {
        items: RefCell<HashMap<String, String>>,
        approve: bool,
        prompts: RefCell<Vec<String>>,
    }

    impl Store for FakeStore {
        fn has(&self, keygrip: &str) -> bool {
            self.items.borrow().contains_key(keygrip)
        }
        fn unlock(&self, keygrip: &str, reason: &str) -> Option<Zeroizing<String>> {
            self.prompts.borrow_mut().push(reason.to_owned());
            self.approve
                .then(|| {
                    self.items
                        .borrow()
                        .get(keygrip)
                        .cloned()
                        .map(Zeroizing::new)
                })
                .flatten()
        }
        fn save(&self, keygrip: &str, passphrase: &str) {
            self.items
                .borrow_mut()
                .insert(keygrip.to_owned(), passphrase.to_owned());
        }
        fn forget(&self, keygrip: &str) {
            self.items.borrow_mut().remove(keygrip);
        }
    }

    /// pinentry-mac stand-in: OKs everything, types `typed` at GETPIN.
    struct FakePinentry {
        typed: &'static str,
        seen: Vec<String>,
    }

    impl Backend for FakePinentry {
        fn call(&mut self, line: &str) -> io::Result<Vec<String>> {
            self.seen.push(line.to_owned());
            Ok(if line == "GETPIN" {
                vec![format!("D {}", escape(self.typed)), OK.to_owned()]
            } else {
                vec![OK.to_owned()]
            })
        }
    }

    fn run(script: &str, backend: &mut FakePinentry, store: &FakeStore) -> String {
        let mut out = Vec::new();
        serve(
            &mut Cursor::new(script.to_owned()),
            &mut out,
            backend,
            store,
        )
        .unwrap();
        String::from_utf8(out).unwrap()
    }

    fn agent_script(extra_before_getpin: &str) -> String {
        format!(
            "OPTION allow-external-password-cache\nSETKEYINFO n/{GRIP}\n\
             SETDESC Please enter the passphrase for%0A\"Alice <alice@example.org>\"%0A\n\
             {extra_before_getpin}GETPIN\nBYE\n"
        )
    }

    #[test]
    fn first_use_asks_pinentry_mac_and_saves() {
        let store = FakeStore::default();
        let mut pe = FakePinentry {
            typed: "s3cr%t",
            seen: vec![],
        };
        let out = run(&agent_script(""), &mut pe, &store);
        assert!(out.contains("D s3cr%25t\nOK\n"), "{out}");
        assert_eq!(
            store.items.borrow().get(GRIP).map(String::as_str),
            Some("s3cr%t")
        );
        assert!(pe.seen.contains(&"GETPIN".to_owned()));
        assert!(
            !pe.seen
                .iter()
                .any(|l| l.starts_with("OPTION allow-external")),
            "pinentry-mac must not offer its own Keychain checkbox"
        );
    }

    #[test]
    fn saved_passphrase_answers_after_touch_id() {
        let store = FakeStore {
            approve: true,
            ..Default::default()
        };
        store.save(GRIP, "s3cret");
        let mut pe = FakePinentry {
            typed: "unused",
            seen: vec![],
        };
        let out = run(&agent_script(""), &mut pe, &store);
        assert!(out.contains("D s3cret\nOK\n"), "{out}");
        assert!(
            !pe.seen.contains(&"GETPIN".to_owned()),
            "pinentry-mac was asked"
        );
        assert_eq!(
            store.prompts.borrow().as_slice(),
            ["unlock the GnuPG key of Alice <alice@example.org>"]
        );
    }

    #[test]
    fn declined_touch_id_falls_back_to_typing() {
        let store = FakeStore::default();
        store.save(GRIP, "s3cret");
        let mut pe = FakePinentry {
            typed: "typed",
            seen: vec![],
        };
        let out = run(&agent_script(""), &mut pe, &store);
        assert!(out.contains("D typed\nOK\n"), "{out}");
        assert!(pe.seen.contains(&"GETPIN".to_owned()));
    }

    #[test]
    fn bad_passphrase_retry_forgets_the_saved_one() {
        let store = FakeStore {
            approve: true,
            ..Default::default()
        };
        store.save(GRIP, "old");
        let mut pe = FakePinentry {
            typed: "new",
            seen: vec![],
        };
        let out = run(
            &agent_script("SETERROR Bad Passphrase (try 2 of 3)\n"),
            &mut pe,
            &store,
        );
        assert!(out.contains("D new\nOK\n"), "{out}");
        assert!(
            store.prompts.borrow().is_empty(),
            "Touch ID asked for a stale passphrase"
        );
        assert_eq!(
            store.items.borrow().get(GRIP).map(String::as_str),
            Some("new")
        );
    }

    #[test]
    fn no_external_cache_means_no_keychain() {
        let store = FakeStore {
            approve: true,
            ..Default::default()
        };
        store.save(GRIP, "s3cret");
        let mut pe = FakePinentry {
            typed: "typed",
            seen: vec![],
        };
        let script = format!("SETKEYINFO n/{GRIP}\nGETPIN\nBYE\n");
        let out = run(&script, &mut pe, &store);
        assert!(out.contains("D typed\nOK\n"), "{out}");
        assert!(store.prompts.borrow().is_empty());
        assert_eq!(
            store.items.borrow().get(GRIP).map(String::as_str),
            Some("s3cret")
        );
    }

    #[test]
    fn escape_round_trips() {
        let s = "a%b\nc\rd";
        assert_eq!(unescape(&escape(s)).as_str(), s);
        assert_eq!(unescape("100%").as_str(), "100%");
    }

    #[test]
    fn reason_without_user_id() {
        assert_eq!(touch_id_reason(None), "unlock your GnuPG key");
        assert_eq!(touch_id_reason(Some("no quotes")), "unlock your GnuPG key");
    }
}
