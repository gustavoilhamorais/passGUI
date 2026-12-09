//! Passkeys in and out of passGUI, as files: Bitwarden's unencrypted JSON export
//! (`items[].login.fido2Credentials[]`), KeePassXC's `.passkey` files, and the FIDO Credential
//! Exchange Format (CXF 1.0). Reading checks every key by parsing it; writing produces
//! unencrypted files, which the caller saves with mode 0600 after warning the user.
//!
//! Field formats, as checked against each project's source or spec:
//! - Bitwarden: `credentialId` is a GUID, or `b64.` followed by base64url; `keyValue` is
//!   base64url PKCS#8 (ECDSA P-256); `userHandle` is base64url; `counter` is a decimal string.
//! - KeePassXC: `{relyingParty, url, username, credentialId, userHandle, privateKey}`, all
//!   required; `privateKey` is a PKCS#8 PEM; the IDs are base64url.
//! - CXF 1.0: `{version: {major, minor}, exporterRpId, exporterDisplayName, timestamp,
//!   accounts: [{id, username, email, collections, items: [{id, title, creationAt?, scope?,
//!   credentials: [{type: "passkey", credentialId, rpId, username, userDisplayName,
//!   userHandle, key}]}]}]}`; binary values are base64url, `key` is PKCS#8 DER, times are
//!   Unix seconds.

use super::keys::PrivateKey;
use super::origin::is_rp_id;
use super::{b64, parse_timestamp, timestamp, unb64};
use crate::pass_format::PasskeyFields;
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

/// The CXF `exporterRpId`: passGUI has no website, so its application ID stands in.
pub const CXF_EXPORTER_ID: &str = "io.github.passgui";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Bitwarden,
    KeePassXc,
    Cxf,
}

impl Format {
    pub fn name(self) -> &'static str {
        match self {
            Self::Bitwarden => "Bitwarden",
            Self::KeePassXc => "KeePassXC",
            Self::Cxf => "CXF",
        }
    }
}

/// A passkey read from an import file.
#[derive(Clone, Debug)]
pub struct Found {
    pub passkey: PasskeyFields,
    /// The source login's URL, to put on a new entry.
    pub url: Option<String>,
    /// The source item's name.
    pub title: Option<String>,
    /// Why the site might refuse the passkey after the move.
    pub warning: Option<String>,
}

/// Something in the file that isn't imported, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skipped {
    pub what: String,
    pub why: String,
}

#[derive(Debug)]
pub struct ImportFile {
    pub format: Format,
    pub found: Vec<Found>,
    pub skipped: Vec<Skipped>,
}

/// Reads a Bitwarden, KeePassXC or CXF export.
pub fn read(bytes: &[u8]) -> Result<ImportFile, String> {
    const UNKNOWN: &str = "passGUI reads Bitwarden JSON exports, KeePassXC .passkey files and CXF files; this is none of them.";
    let doc: Value = serde_json::from_slice(bytes).map_err(|_| UNKNOWN.to_owned())?;
    if doc.get("relyingParty").is_some() && doc.get("privateKey").is_some() {
        return Ok(read_keepassxc(&doc));
    }
    if doc.get("accounts").is_some() && doc.get("exporterRpId").is_some() {
        return read_cxf(&doc);
    }
    if doc.get("items").is_some() || doc.get("encrypted").is_some() {
        if doc.get("encrypted").and_then(Value::as_bool) == Some(true) {
            return Err(
                "This Bitwarden export is encrypted. Export again choosing the plain .json format."
                    .into(),
            );
        }
        return Ok(read_bitwarden(&doc));
    }
    Err(UNKNOWN.into())
}

fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn owned(v: &Value, key: &str) -> Option<String> {
    text(v, key).map(str::to_owned)
}

/// base64url or standard base64, padded or not.
fn any_b64(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    unb64(s)
        .or_else(|| STANDARD.decode(s).ok())
        .or_else(|| STANDARD_NO_PAD.decode(s).ok())
}

/// The fields every format shares, checked: the key parses (and so has a known algorithm), the
/// IDs decode, the rpId can be one.
struct Raw<'a> {
    rp_id: Option<&'a str>,
    rp_name: Option<String>,
    user_name: Option<String>,
    user_display_name: Option<String>,
    user_handle: Option<&'a str>,
    credential_id: Option<Vec<u8>>,
    key_der: Option<Zeroizing<Vec<u8>>>,
    created: Option<String>,
}

fn passkey_from(raw: Raw<'_>) -> Result<PasskeyFields, String> {
    let rp_id = raw
        .rp_id
        .ok_or("it has no relying party (rpId)")?
        .to_ascii_lowercase();
    if !is_rp_id(&rp_id) {
        return Err(format!("\"{rp_id}\" isn't a website name"));
    }
    let credential_id = raw
        .credential_id
        .filter(|id| !id.is_empty())
        .ok_or("its credential ID is missing or unreadable")?;
    let user_handle = raw
        .user_handle
        .and_then(any_b64)
        .filter(|h| (1..=64).contains(&h.len()))
        .ok_or("its user handle is missing or unreadable")?;
    let der = raw
        .key_der
        .ok_or("its private key is missing or unreadable")?;
    let key = PrivateKey::from_pkcs8(&der)
        .map_err(|_| "its key isn't ES256 or Ed25519, the kinds passGUI supports".to_owned())?;
    Ok(PasskeyFields {
        rp_id,
        rp_name: raw.rp_name,
        user_name: raw.user_name,
        user_display_name: raw.user_display_name,
        user_handle: b64(&user_handle),
        credential_id: b64(&credential_id),
        algorithm: key.algorithm().name().to_owned(),
        key: Zeroizing::new(b64(&key.to_pkcs8())),
        created: raw.created,
    })
}

fn describe(rp: Option<&str>, user: Option<&str>) -> String {
    match (rp, user) {
        (Some(rp), Some(user)) => format!("{user} on {rp}"),
        (Some(rp), None) => rp.to_owned(),
        (None, Some(user)) => user.to_owned(),
        (None, None) => "A passkey".to_owned(),
    }
}

// --- Bitwarden ---------------------------------------------------------------------------------

/// A GUID (`8-4-4-4-12` hex, its bytes in reading order), or `b64.` and base64url.
fn bitwarden_credential_id(id: &str) -> Option<Vec<u8>> {
    if let Some(rest) = id.strip_prefix("b64.") {
        return unb64(rest);
    }
    let hex: String = id.chars().filter(|c| *c != '-').collect();
    let groups: Vec<usize> = id.split('-').map(str::len).collect();
    if groups != [8, 4, 4, 4, 12] || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    (0..16)
        .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok())
        .collect()
}

fn read_bitwarden(doc: &Value) -> ImportFile {
    let mut file = ImportFile {
        format: Format::Bitwarden,
        found: Vec::new(),
        skipped: Vec::new(),
    };
    let items = doc
        .get("items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for item in &items {
        let Some(login) = item.get("login") else {
            continue;
        };
        let creds = login.get("fido2Credentials").and_then(Value::as_array);
        for cred in creds.into_iter().flatten() {
            let rp = text(cred, "rpId");
            let user = text(cred, "userName").or_else(|| text(login, "username"));
            let raw = Raw {
                rp_id: rp,
                rp_name: owned(cred, "rpName"),
                user_name: user.map(str::to_owned),
                user_display_name: owned(cred, "userDisplayName"),
                user_handle: text(cred, "userHandle"),
                credential_id: text(cred, "credentialId").and_then(bitwarden_credential_id),
                key_der: text(cred, "keyValue").and_then(any_b64).map(Zeroizing::new),
                created: text(cred, "creationDate")
                    .and_then(parse_timestamp)
                    .map(timestamp),
            };
            match passkey_from(raw) {
                Ok(passkey) => {
                    let counter = text(cred, "counter")
                        .and_then(|c| c.parse::<u64>().ok())
                        .unwrap_or(0);
                    file.found.push(Found {
                        passkey,
                        url: login
                            .get("uris")
                            .and_then(Value::as_array)
                            .and_then(|u| u.iter().find_map(|u| owned(u, "uri"))),
                        title: owned(item, "name"),
                        warning: (counter > 0).then(|| {
                            "Bitwarden counted its uses; the site may refuse passGUI's, which aren't counted.".to_owned()
                        }),
                    });
                }
                Err(why) => file.skipped.push(Skipped {
                    what: describe(rp, user),
                    why,
                }),
            }
        }
    }
    file
}

// --- KeePassXC ---------------------------------------------------------------------------------

/// The DER inside a `-----BEGIN PRIVATE KEY-----` PEM.
fn pem_der(pem: &str) -> Option<Zeroizing<Vec<u8>>> {
    let body = pem.trim().strip_prefix("-----BEGIN PRIVATE KEY-----")?;
    let body = body.trim_end().strip_suffix("-----END PRIVATE KEY-----")?;
    let b64: Zeroizing<String> =
        Zeroizing::new(body.chars().filter(|c| !c.is_whitespace()).collect());
    STANDARD.decode(b64.as_bytes()).ok().map(Zeroizing::new)
}

fn read_keepassxc(doc: &Value) -> ImportFile {
    let rp = text(doc, "relyingParty");
    let user = text(doc, "username");
    let raw = Raw {
        rp_id: rp,
        rp_name: None,
        user_name: user.map(str::to_owned),
        user_display_name: None,
        user_handle: text(doc, "userHandle"),
        credential_id: text(doc, "credentialId").and_then(any_b64),
        key_der: text(doc, "privateKey").and_then(pem_der),
        created: None,
    };
    let mut file = ImportFile {
        format: Format::KeePassXc,
        found: Vec::new(),
        skipped: Vec::new(),
    };
    match passkey_from(raw) {
        Ok(passkey) => file.found.push(Found {
            passkey,
            url: owned(doc, "url"),
            title: None,
            warning: None,
        }),
        Err(why) => file.skipped.push(Skipped {
            what: describe(rp, user),
            why,
        }),
    }
    file
}

// --- CXF ---------------------------------------------------------------------------------------

fn read_cxf(doc: &Value) -> Result<ImportFile, String> {
    let major = doc.pointer("/version/major").and_then(Value::as_u64);
    if major != Some(1) {
        return Err(format!(
            "This CXF file is version {}; passGUI reads version 1.",
            major.map_or_else(|| "?".to_owned(), |m| m.to_string())
        ));
    }
    let mut file = ImportFile {
        format: Format::Cxf,
        found: Vec::new(),
        skipped: Vec::new(),
    };
    let accounts = doc
        .get("accounts")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for item in accounts
        .iter()
        .filter_map(|a| a.get("items").and_then(Value::as_array))
        .flatten()
    {
        let url = item
            .pointer("/scope/urls")
            .and_then(Value::as_array)
            .and_then(|u| u.iter().find_map(|u| u.as_str().map(str::to_owned)));
        let created = item
            .get("creationAt")
            .and_then(Value::as_u64)
            .map(timestamp);
        let creds = item.get("credentials").and_then(Value::as_array);
        for cred in creds
            .into_iter()
            .flatten()
            .filter(|c| text(c, "type") == Some("passkey"))
        {
            let rp = text(cred, "rpId");
            let user = text(cred, "username");
            let raw = Raw {
                rp_id: rp,
                rp_name: None,
                user_name: user.map(str::to_owned),
                user_display_name: owned(cred, "userDisplayName"),
                user_handle: text(cred, "userHandle"),
                credential_id: text(cred, "credentialId").and_then(any_b64),
                key_der: text(cred, "key").and_then(any_b64).map(Zeroizing::new),
                created: created.clone(),
            };
            match passkey_from(raw) {
                Ok(passkey) => file.found.push(Found {
                    passkey,
                    url: url.clone(),
                    title: owned(item, "title"),
                    warning: None,
                }),
                Err(why) => file.skipped.push(Skipped {
                    what: describe(rp, user),
                    why,
                }),
            }
        }
    }
    Ok(file)
}

/// A stable, opaque CXF identifier for `seed`.
fn cxf_id(seed: &str) -> String {
    b64(&Sha256::digest(seed.as_bytes())[..16])
}

/// A CXF 1.0 file with one account holding one item per passkey. `passkeys` pairs each passkey
/// with its entry's name (the item's title); `account_seed` keeps the account's ID stable
/// between exports of the same store.
pub fn write_cxf(
    passkeys: &[(String, &PasskeyFields)],
    account_seed: &str,
    now_unix: u64,
) -> Zeroizing<String> {
    let items: Vec<Value> = passkeys
        .iter()
        .map(|(title, p)| {
            let mut item = Map::new();
            item.insert(
                "id".into(),
                json!(cxf_id(&format!("passkey:{}", p.credential_id))),
            );
            if let Some(created) = p.created.as_deref().and_then(parse_timestamp) {
                item.insert("creationAt".into(), json!(created));
            }
            item.insert("title".into(), json!(title));
            let user_name = p.user_name.clone().unwrap_or_default();
            item.insert(
                "credentials".into(),
                json!([{
                    "type": "passkey",
                    "credentialId": p.credential_id,
                    "rpId": p.rp_id,
                    "username": user_name,
                    "userDisplayName": p.user_display_name.clone().unwrap_or(user_name.clone()),
                    "userHandle": p.user_handle,
                    "key": p.key.as_str(),
                }]),
            );
            Value::Object(item)
        })
        .collect();
    let doc = json!({
        "version": { "major": 1, "minor": 0 },
        "exporterRpId": CXF_EXPORTER_ID,
        "exporterDisplayName": "passGUI",
        "timestamp": now_unix,
        "accounts": [{
            "id": cxf_id(&format!("account:{account_seed}")),
            "username": "",
            "email": "",
            "collections": [],
            "items": items,
        }],
    });
    Zeroizing::new(serde_json::to_string_pretty(&doc).expect("a JSON value") + "\n")
}

/// A KeePassXC `.passkey` file for one passkey.
pub fn write_keepassxc(p: &PasskeyFields, url: Option<&str>) -> Result<Zeroizing<String>, String> {
    let der = Zeroizing::new(unb64(&p.key).ok_or("The stored key can't be read.")?);
    let body = Zeroizing::new(STANDARD.encode(der.as_slice()));
    let mut pem = Zeroizing::new(String::from("-----BEGIN PRIVATE KEY-----\n"));
    for line in body.as_bytes().chunks(64) {
        pem.push_str(std::str::from_utf8(line).expect("base64 is ASCII"));
        pem.push('\n');
    }
    pem.push_str("-----END PRIVATE KEY-----\n");
    let doc = json!({
        "relyingParty": p.rp_id,
        "url": url.map_or_else(|| format!("https://{}", p.rp_id), str::to_owned),
        "username": p.user_name.clone().unwrap_or_default(),
        "credentialId": p.credential_id,
        "userHandle": p.user_handle,
        "privateKey": pem.as_str(),
    });
    Ok(Zeroizing::new(
        serde_json::to_string_pretty(&doc).expect("a JSON value") + "\n",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::passkey::keys::Algorithm;
    use crate::passkey::webauthn::{self, NewCredential, Verification};

    fn new_passkey(alg: Algorithm, rp: &str, user: &str) -> PasskeyFields {
        let hash = [7u8; 32];
        webauthn::make_credential(
            &NewCredential {
                rp_id: rp,
                rp_name: None,
                user_handle: user.as_bytes(),
                user_name: Some(user),
                user_display_name: None,
                algorithms: &[alg.cose()],
                client_data_hash: &hash,
                verification: Verification {
                    user_verified: true,
                    backed_up: false,
                },
            },
            timestamp(1_796_686_893),
        )
        .unwrap()
        .passkey
    }

    fn same_key(a: &PasskeyFields, b: &PasskeyFields) -> bool {
        let pub_of = |p: &PasskeyFields| {
            PrivateKey::from_pkcs8(&unb64(&p.key).unwrap())
                .unwrap()
                .public_key_spki()
        };
        pub_of(a) == pub_of(b)
    }

    #[test]
    fn reads_a_bitwarden_export() {
        let p = new_passkey(Algorithm::Es256, "github.com", "alice");
        let guid_id = "b18d2fa6-31a5-4d39-a6a1-ff7d0bb7a3c1";
        let doc = json!({
            "encrypted": false,
            "items": [
                {
                    "type": 1,
                    "name": "GitHub",
                    "login": {
                        "username": "alice",
                        "uris": [{ "match": null, "uri": "https://github.com/login" }],
                        "fido2Credentials": [{
                            "credentialId": guid_id,
                            "keyType": "public-key",
                            "keyAlgorithm": "ECDSA",
                            "keyCurve": "P-256",
                            "keyValue": p.key.as_str(),
                            "rpId": "github.com",
                            "userHandle": p.user_handle,
                            "userName": "alice",
                            "counter": "0",
                            "rpName": "GitHub",
                            "userDisplayName": "Alice",
                            "discoverable": "true",
                            "creationDate": "2026-12-07T23:41:33.123Z"
                        }]
                    }
                },
                {
                    "type": 1,
                    "name": "Example",
                    "login": {
                        "fido2Credentials": [{
                            "credentialId": format!("b64.{}", p.credential_id),
                            "keyValue": p.key.as_str(),
                            "rpId": "example.com",
                            "userHandle": p.user_handle,
                            "counter": "12"
                        }, {
                            "credentialId": "not-a-guid",
                            "keyValue": p.key.as_str(),
                            "rpId": "example.com",
                            "userHandle": p.user_handle,
                            "userName": "bob"
                        }, {
                            "credentialId": guid_id,
                            "keyValue": "AAAA",
                            "rpId": "example.com",
                            "userHandle": p.user_handle
                        }, {
                            "credentialId": guid_id,
                            "keyValue": p.key.as_str(),
                            "rpId": "../../etc",
                            "userHandle": p.user_handle
                        }]
                    }
                },
                { "type": 2, "name": "A note", "secureNote": { "type": 0 } }
            ]
        });
        let file = read(doc.to_string().as_bytes()).unwrap();
        assert_eq!(file.format, Format::Bitwarden);
        assert_eq!(file.found.len(), 2);

        let gh = &file.found[0];
        assert_eq!(gh.passkey.rp_id, "github.com");
        assert_eq!(gh.passkey.rp_name.as_deref(), Some("GitHub"));
        assert_eq!(gh.passkey.user_name.as_deref(), Some("alice"));
        assert_eq!(gh.passkey.user_display_name.as_deref(), Some("Alice"));
        assert_eq!(gh.passkey.algorithm, "ES256");
        assert_eq!(
            unb64(&gh.passkey.credential_id).unwrap(),
            [
                0xb1, 0x8d, 0x2f, 0xa6, 0x31, 0xa5, 0x4d, 0x39, 0xa6, 0xa1, 0xff, 0x7d, 0x0b, 0xb7,
                0xa3, 0xc1
            ]
        );
        assert_eq!(gh.passkey.created.as_deref(), Some("2026-12-07T23:41:33Z"));
        assert_eq!(gh.url.as_deref(), Some("https://github.com/login"));
        assert_eq!(gh.title.as_deref(), Some("GitHub"));
        assert!(gh.warning.is_none());
        assert!(same_key(&gh.passkey, &p));

        let ex = &file.found[1];
        assert_eq!(
            ex.passkey.credential_id, p.credential_id,
            "b64. IDs keep their bytes"
        );
        assert!(ex.warning.is_some(), "a used counter is worth a warning");

        let whys: Vec<&str> = file.skipped.iter().map(|s| s.why.as_str()).collect();
        assert_eq!(file.skipped.len(), 3, "{whys:?}");
        assert!(whys[0].contains("credential ID"));
        assert_eq!(file.skipped[0].what, "bob on example.com");
        assert!(whys[1].contains("key"));
        assert!(whys[2].contains("isn't a website name"));
    }

    #[test]
    fn an_encrypted_bitwarden_export_is_refused() {
        let err =
            read(br#"{"encrypted": true, "passwordProtected": true, "data": "x"}"#).unwrap_err();
        assert!(err.contains("encrypted"));
        assert!(read(b"not json").is_err());
        assert!(read(br#"{"hello": 1}"#).is_err());
    }

    #[test]
    fn keepassxc_files_round_trip() {
        for alg in [Algorithm::Es256, Algorithm::Ed25519] {
            let p = new_passkey(alg, "webauthn.io", "carol");
            let file_text = write_keepassxc(&p, None).unwrap();
            let doc: Value = serde_json::from_str(&file_text).unwrap();
            for key in [
                "relyingParty",
                "url",
                "username",
                "credentialId",
                "userHandle",
                "privateKey",
            ] {
                assert!(doc.get(key).is_some(), "KeePassXC requires {key}");
            }
            assert_eq!(doc["url"], "https://webauthn.io");
            let pem = doc["privateKey"].as_str().unwrap();
            assert!(pem.starts_with("-----BEGIN PRIVATE KEY-----\n"));
            assert!(pem.lines().all(|l| l.len() <= 64), "RFC 7468 line length");

            let file = read(file_text.as_bytes()).unwrap();
            assert_eq!(file.format, Format::KeePassXc);
            let back = &file.found[0].passkey;
            assert_eq!(back.rp_id, "webauthn.io");
            assert_eq!(back.user_name.as_deref(), Some("carol"));
            assert_eq!(back.credential_id, p.credential_id);
            assert_eq!(back.user_handle, p.user_handle);
            assert_eq!(back.algorithm, alg.name());
            assert!(same_key(back, &p));
        }
    }

    #[test]
    fn cxf_files_round_trip_and_follow_the_spec() {
        let a = new_passkey(Algorithm::Es256, "webauthn.io", "dave");
        let b = new_passkey(Algorithm::Ed25519, "example.com", "erin");
        let out = write_cxf(
            &[("dave".to_owned(), &a), ("erin".to_owned(), &b)],
            "/home/u/.password-store",
            1_800_000_000,
        );
        let doc: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(doc["version"], json!({ "major": 1, "minor": 0 }));
        assert_eq!(doc["exporterRpId"], CXF_EXPORTER_ID);
        assert_eq!(doc["timestamp"], 1_800_000_000);
        let account = &doc["accounts"][0];
        for key in ["id", "username", "email", "collections", "items"] {
            assert!(account.get(key).is_some(), "accounts require {key}");
        }
        let item = &account["items"][0];
        assert_eq!(item["creationAt"], 1_796_686_893);
        assert_eq!(item["title"], "dave");
        let cred = &item["credentials"][0];
        for key in [
            "type",
            "credentialId",
            "rpId",
            "username",
            "userDisplayName",
            "userHandle",
            "key",
        ] {
            assert!(cred.get(key).is_some(), "passkeys require {key}");
        }
        assert_eq!(unb64(item["id"].as_str().unwrap()).unwrap().len(), 16);

        // The same passkey keeps its item ID from one export to the next.
        let again = write_cxf(&[("renamed".to_owned(), &a)], "/home/u/.password-store", 1);
        let again: Value = serde_json::from_str(&again).unwrap();
        assert_eq!(again["accounts"][0]["items"][0]["id"], item["id"]);
        assert_eq!(again["accounts"][0]["id"], account["id"]);

        let file = read(out.as_bytes()).unwrap();
        assert_eq!(file.format, Format::Cxf);
        assert!(file.skipped.is_empty());
        assert_eq!(file.found.len(), 2);
        assert!(same_key(&file.found[0].passkey, &a));
        assert!(same_key(&file.found[1].passkey, &b));
        assert_eq!(file.found[1].passkey.algorithm, "Ed25519");
        assert_eq!(file.found[0].passkey.created, a.created);
        assert_eq!(file.found[0].title.as_deref(), Some("dave"));
    }

    #[test]
    fn reads_other_cxf_credentials_past_and_refuses_other_versions() {
        let p = new_passkey(Algorithm::Es256, "webauthn.io", "frank");
        let doc = json!({
            "version": { "major": 1, "minor": 3 },
            "exporterRpId": "exporter.example.com",
            "exporterDisplayName": "Exporter app",
            "timestamp": 1_705_228_800,
            "someFutureField": true,
            "accounts": [{
                "id": "DZSXp7iBQY-Fg-OofakQtQ",
                "username": "jane",
                "email": "jane@example.com",
                "collections": [],
                "items": [{
                    "id": "aXRlbQ",
                    "title": "WebAuthn.io",
                    "scope": { "urls": ["https://webauthn.io/"], "androidApps": [] },
                    "credentials": [
                        { "type": "basic-auth", "username": { "fieldType": "string", "value": "frank" } },
                        { "type": "totp", "secret": "JBSWY3DPEHPK3PXP", "period": 30, "digits": 6, "algorithm": "sha1" },
                        {
                            "type": "passkey",
                            "credentialId": p.credential_id,
                            "rpId": "webauthn.io",
                            "username": "frank",
                            "userDisplayName": "Frank",
                            "userHandle": p.user_handle,
                            "key": p.key.as_str(),
                            "fido2Extensions": { "payments": false }
                        }
                    ]
                }]
            }]
        });
        let file = read(doc.to_string().as_bytes()).unwrap();
        assert_eq!(file.found.len(), 1);
        assert_eq!(file.found[0].url.as_deref(), Some("https://webauthn.io/"));
        assert_eq!(
            file.found[0].passkey.user_display_name.as_deref(),
            Some("Frank")
        );

        let mut v2 = doc;
        v2["version"]["major"] = json!(2);
        assert!(
            read(v2.to_string().as_bytes())
                .unwrap_err()
                .contains("version 2")
        );
    }
}
