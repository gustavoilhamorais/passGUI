//! Which origins may use which passkeys. The browser extension reports the page's origin, as
//! the browser told it, and the `clientDataJSON` it built; these checks run again here, so
//! passGUI never signs for an rpId that the origin doesn't own (WebAuthn §5.1.3–5.1.4).

use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OriginError {
    Malformed(String),
    /// `http:` anywhere but localhost.
    Insecure,
    IpAddress,
    /// The rpId is neither the origin's host nor a parent domain of it.
    RpIdMismatch,
    /// The rpId is a public suffix (`co.uk`, `github.io`), which no site owns.
    PublicSuffix,
    ClientData(String),
}

impl fmt::Display for OriginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed(o) => write!(f, "not a web origin: {o}"),
            Self::Insecure => f.write_str("passkeys need an https page"),
            Self::IpAddress => f.write_str("passkeys can't be used on an IP address"),
            Self::RpIdMismatch => f.write_str("the site asked for another site's passkey"),
            Self::PublicSuffix => f.write_str("the site asked for a passkey for a public suffix"),
            Self::ClientData(why) => write!(f, "invalid client data: {why}"),
        }
    }
}

impl std::error::Error for OriginError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebOrigin {
    pub scheme: String,
    pub host: String,
    pub port: Option<u16>,
}

/// Parses a serialized origin (`https://host[:port]`, no path), as `location.origin` gives it.
pub fn parse_origin(origin: &str) -> Result<WebOrigin, OriginError> {
    let bad = || OriginError::Malformed(origin.to_owned());
    let (scheme, rest) = origin.split_once("://").ok_or_else(bad)?;
    if scheme != "https" && scheme != "http" {
        return Err(bad());
    }
    if rest.starts_with('[') {
        return Err(OriginError::IpAddress);
    }
    if rest.is_empty() || rest.contains(['/', '?', '#', '@', '\\']) {
        return Err(bad());
    }
    let (host, port) = match rest.rsplit_once(':') {
        Some((h, p)) => (h, Some(p.parse::<u16>().map_err(|_| bad())?)),
        None => (rest, None),
    };
    if !is_dns_name(host) {
        return Err(bad());
    }
    if host
        .rsplit('.')
        .next()
        .is_some_and(|l| l.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(OriginError::IpAddress);
    }
    if scheme == "http" && !is_localhost(host) {
        return Err(OriginError::Insecure);
    }
    Ok(WebOrigin {
        scheme: scheme.to_owned(),
        host: host.to_owned(),
        port,
    })
}

/// The rpId a request may use from `origin`: the one the site asked for (`rp.id` or `rpId`), or
/// the origin's host when it didn't ask.
pub fn effective_rp_id(origin: &str, requested: Option<&str>) -> Result<String, OriginError> {
    let o = parse_origin(origin)?;
    let rp_id = match requested {
        Some(r) => r.to_owned(),
        None => o.host.clone(),
    };
    if !is_dns_name(&rp_id) {
        return Err(OriginError::RpIdMismatch);
    }
    if rp_id != o.host && !o.host.ends_with(&format!(".{rp_id}")) {
        return Err(OriginError::RpIdMismatch);
    }
    if !is_localhost(&rp_id) && psl::domain_str(&rp_id).is_none() {
        return Err(OriginError::PublicSuffix);
    }
    Ok(rp_id)
}

/// The registrable domain ("eTLD+1") of a host: `login.github.com` → `github.com`. Every
/// `*.localhost` is the one site `localhost`, as development servers are.
pub fn registrable_domain(host: &str) -> Option<&str> {
    if is_localhost(host) {
        return Some("localhost");
    }
    psl::domain_str(host)
}

#[derive(Deserialize)]
struct ClientData {
    #[serde(rename = "type")]
    kind: String,
    challenge: String,
    origin: String,
    #[serde(rename = "crossOrigin", default)]
    cross_origin: Option<bool>,
}

/// Checks the `clientDataJSON` the extension built against the request it came with and returns
/// its SHA-256, the hash the authenticator signs over. `kind` is `webauthn.create` or
/// `webauthn.get`.
pub fn check_client_data(json: &[u8], kind: &str, origin: &str) -> Result<[u8; 32], OriginError> {
    let bad = |why: &str| OriginError::ClientData(why.to_owned());
    let data: ClientData = serde_json::from_slice(json).map_err(|e| bad(&e.to_string()))?;
    if data.kind != kind {
        return Err(bad("wrong type"));
    }
    if data.origin != origin {
        return Err(bad("origin doesn't match the request"));
    }
    if data.challenge.is_empty()
        || !data
            .challenge
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(bad("challenge isn't base64url"));
    }
    if data.cross_origin == Some(true) {
        return Err(bad("cross-origin requests aren't supported"));
    }
    Ok(Sha256::digest(json).into())
}

/// A name that can be a WebAuthn rpId: a lowercase DNS name, not an IP address. Imported
/// passkeys must have one, since it also names their folder in the store.
pub fn is_rp_id(name: &str) -> bool {
    is_dns_name(name) && name.parse::<std::net::IpAddr>().is_err()
}

fn is_localhost(host: &str) -> bool {
    host == "localhost" || host.ends_with(".localhost")
}

/// Lowercase ASCII hostnames only: origins arrive already punycoded and lowercased.
fn is_dns_name(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rp_ids_an_origin_may_use() {
        use OriginError::*;
        let cases: &[(&str, Option<&str>, Result<&str, OriginError>)] = &[
            ("https://github.com", None, Ok("github.com")),
            ("https://github.com", Some("github.com"), Ok("github.com")),
            (
                "https://login.github.com",
                Some("github.com"),
                Ok("github.com"),
            ),
            (
                "https://login.github.com:8443",
                None,
                Ok("login.github.com"),
            ),
            (
                "https://github.com",
                Some("login.github.com"),
                Err(RpIdMismatch),
            ),
            (
                "https://evilgithub.com",
                Some("github.com"),
                Err(RpIdMismatch),
            ),
            ("https://github.com", Some("gitlab.com"), Err(RpIdMismatch)),
            ("https://github.com", Some("GitHub.com"), Err(RpIdMismatch)),
            ("https://example.co.uk", Some("co.uk"), Err(PublicSuffix)),
            (
                "https://alice.github.io",
                Some("github.io"),
                Err(PublicSuffix),
            ),
            ("https://alice.github.io", None, Ok("alice.github.io")),
            ("https://com", None, Err(PublicSuffix)),
            ("http://github.com", None, Err(Insecure)),
            ("http://localhost:8080", None, Ok("localhost")),
            ("http://app.localhost", Some("localhost"), Ok("localhost")),
            ("https://127.0.0.1", None, Err(IpAddress)),
            ("https://[::1]", None, Err(IpAddress)),
        ];
        for (origin, rp, want) in cases {
            let got = effective_rp_id(origin, *rp);
            assert_eq!(
                got.as_deref().map_err(Clone::clone),
                want.clone(),
                "{origin} {rp:?}"
            );
        }
    }

    #[test]
    fn malformed_origins_are_rejected() {
        for o in [
            "github.com",
            "ftp://github.com",
            "https://",
            "https://github.com/",
            "https://github.com/login",
            "https://user@github.com",
            "https://github.com:99999",
            "https://GitHub.com",
            "https://-bad.com",
            "https://a..b.com",
        ] {
            assert!(
                matches!(parse_origin(o), Err(OriginError::Malformed(_))),
                "{o}: {:?}",
                parse_origin(o)
            );
        }
    }

    #[test]
    fn registrable_domains() {
        assert_eq!(registrable_domain("login.github.com"), Some("github.com"));
        assert_eq!(
            registrable_domain("shop.example.co.uk"),
            Some("example.co.uk")
        );
        assert_eq!(
            registrable_domain("alice.github.io"),
            Some("alice.github.io")
        );
        assert_eq!(registrable_domain("co.uk"), None);
        assert_eq!(registrable_domain("localhost"), Some("localhost"));
        assert_eq!(registrable_domain("app.localhost"), Some("localhost"));
    }

    #[test]
    fn client_data_must_match_the_request() {
        let origin = "https://github.com";
        let good = br#"{"type":"webauthn.get","challenge":"q83v-_","origin":"https://github.com","crossOrigin":false}"#;
        let hash = check_client_data(good, "webauthn.get", origin).unwrap();
        assert_eq!(hash, <[u8; 32]>::from(Sha256::digest(good)));

        for (json, kind) in [
            (&good[..], "webauthn.create"),
            (br#"{"type":"webauthn.get","challenge":"q83v","origin":"https://evil.com"}"#, "webauthn.get"),
            (br#"{"type":"webauthn.get","challenge":"","origin":"https://github.com"}"#, "webauthn.get"),
            (br#"{"type":"webauthn.get","challenge":"a+b/","origin":"https://github.com"}"#, "webauthn.get"),
            (br#"{"type":"webauthn.get","challenge":"q83v","origin":"https://github.com","crossOrigin":true}"#, "webauthn.get"),
            (b"not json", "webauthn.get"),
        ] {
            assert!(
                check_client_data(json, kind, origin).is_err(),
                "{}",
                String::from_utf8_lossy(json)
            );
        }
    }
}
