//! WebAuthn passkeys: passGUI acts as the authenticator, the browser extension as the client.
//! Keys live in pass entries (`crate::pass_format::PasskeyFields`); this module makes and uses
//! them. Signing happens only on the vault worker thread, right after decryption.

pub mod cbor;
pub mod exchange;
pub mod keys;
pub mod origin;
pub mod webauthn;

use base64::Engine;
use base64::engine::general_purpose::{URL_SAFE_NO_PAD, URL_SAFE_NO_PAD_INDIFFERENT};
use std::fmt;

pub use keys::{Algorithm, PrivateKey};
pub use origin::OriginError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PasskeyError {
    Origin(OriginError),
    /// The site accepts none of the algorithms passGUI makes (ES256, Ed25519).
    UnsupportedAlgorithm,
    /// A stored passkey field is missing or can't be decoded.
    InvalidField(&'static str),
    InvalidKey(String),
}

impl fmt::Display for PasskeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Origin(e) => e.fmt(f),
            Self::UnsupportedAlgorithm => f.write_str(
                "the site accepts none of passGUI's passkey algorithms (ES256, Ed25519)",
            ),
            Self::InvalidField(name) => write!(f, "the entry's {name} is missing or malformed"),
            Self::InvalidKey(why) => write!(f, "the passkey's private key is unusable: {why}"),
        }
    }
}

impl std::error::Error for PasskeyError {}

impl From<OriginError> for PasskeyError {
    fn from(e: OriginError) -> Self {
        Self::Origin(e)
    }
}

/// base64url without padding, as WebAuthn's JSON forms and passGUI's entries use.
pub fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Decodes base64url with or without padding.
pub fn unb64(text: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD_INDIFFERENT.decode(text.trim()).ok()
}

/// `YYYY-MM-DDThh:mm:ssZ` for a Unix time, for `passkeyCreated`.
pub fn timestamp(unix_secs: u64) -> String {
    let days = (unix_secs / 86_400) as i64;
    let secs = unix_secs % 86_400;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        secs / 3_600,
        secs / 60 % 60,
        secs % 60
    )
}

/// The Unix time of a `YYYY-MM-DDThh:mm:ss` timestamp (UTC; fractional seconds and the zone
/// suffix are ignored), as `passkeyCreated` and other managers' exports write it.
pub fn parse_timestamp(text: &str) -> Option<u64> {
    let t = text.trim();
    let num = |range: std::ops::Range<usize>| t.get(range)?.parse::<i64>().ok();
    let bytes = t.as_bytes();
    if bytes.len() < 19 || bytes[4] != b'-' || bytes[7] != b'-' || !matches!(bytes[10], b'T' | b' ')
    {
        return None;
    }
    let (year, month, day) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (hour, minute, second) = (num(11..13)?, num(14..16)?, num(17..19)?);
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    // Days since 1970-01-01 from a civil date (Howard Hinnant's algorithm).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u64::try_from(days * 86_400 + hour * 3_600 + minute * 60 + second).ok()
}

pub fn now_timestamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    timestamp(secs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_parse_back() {
        for t in [0, 951_782_400, 1_796_686_893, 4_102_444_800] {
            assert_eq!(parse_timestamp(&timestamp(t)), Some(t));
        }
        assert_eq!(
            parse_timestamp("2024-01-15T12:34:56.789Z"),
            Some(1_705_322_096)
        );
        assert_eq!(parse_timestamp("2024-01-15 12:34:56"), Some(1_705_322_096));
        assert_eq!(parse_timestamp("2024-13-15T12:34:56Z"), None);
        assert_eq!(parse_timestamp("yesterday"), None);
    }

    #[test]
    fn timestamps() {
        assert_eq!(timestamp(0), "1970-01-01T00:00:00Z");
        assert_eq!(timestamp(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(timestamp(1_796_686_893), "2026-12-07T23:41:33Z");
        assert_eq!(timestamp(4_107_542_399), "2100-02-28T23:59:59Z");
    }

    #[test]
    fn base64url_round_trips_with_or_without_padding() {
        assert_eq!(b64(&[0xfb, 0xff]), "-_8");
        assert_eq!(unb64("-_8"), Some(vec![0xfb, 0xff]));
        assert_eq!(unb64("-_8="), Some(vec![0xfb, 0xff]));
        assert_eq!(unb64("+/8="), None);
    }
}
