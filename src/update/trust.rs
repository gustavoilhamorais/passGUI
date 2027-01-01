//! Pinned Ed25519 release verification key and compile-time `update-test` key switch.

use crate::update::package::key_fingerprint;
use ed25519_dalek::{Signature, VerifyingKey};
use std::fmt;

/// Production Ed25519 public key (32 bytes). Only the public half is committed.
pub const RELEASE_KEY: Option<[u8; 32]> = Some([
    0x57, 0x44, 0xb1, 0x64, 0x34, 0x94, 0x0d, 0xc2,
    0x14, 0xb2, 0xd4, 0xa1, 0xad, 0x50, 0xbf, 0x73,
    0x69, 0x6f, 0x60, 0x65, 0x3c, 0x1e, 0x95, 0xd5,
    0x97, 0xdc, 0x3e, 0x92, 0x59, 0xeb, 0x77, 0xd3,
]);

/// Why the updater has no usable verification key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnavailableReason {
    NoKey,
    InvalidKey,
}

impl fmt::Display for UnavailableReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoKey => f.write_str(
                "This build has no update key, so it can't verify updates. Get new versions from \
                 the releases page.",
            ),
            Self::InvalidKey => f.write_str("This build's update key is invalid."),
        }
    }
}

/// A validated Ed25519 public key used to strictly verify release manifests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trust {
    key: VerifyingKey,
}

impl Trust {
    /// Parses and validates a 32-byte Ed25519 public key, refusing malformed or weak keys.
    fn from_bytes(bytes: &[u8; 32]) -> Result<Self, UnavailableReason> {
        let key = VerifyingKey::from_bytes(bytes).map_err(|_| UnavailableReason::InvalidKey)?;
        if key.is_weak() {
            return Err(UnavailableReason::InvalidKey);
        }
        Ok(Self { key })
    }

    /// The build's pinned trust anchor.
    ///
    /// Default builds read only [`RELEASE_KEY`]. `--features update-test` builds read only the
    /// compile-time `PASSGUI_UPDATE_TEST_PUBKEY` hex string and never [`RELEASE_KEY`].
    #[cfg(not(feature = "update-test"))]
    pub fn active() -> Result<Self, UnavailableReason> {
        let bytes = RELEASE_KEY.ok_or(UnavailableReason::NoKey)?;
        Self::from_bytes(&bytes)
    }

    /// The build's pinned trust anchor for `--features update-test` builds.
    #[cfg(feature = "update-test")]
    pub fn active() -> Result<Self, UnavailableReason> {
        let hex = option_env!("PASSGUI_UPDATE_TEST_PUBKEY").ok_or(UnavailableReason::NoKey)?;
        let bytes = decode_hex_32(hex).ok_or(UnavailableReason::InvalidKey)?;
        Self::from_bytes(&bytes)
    }

    /// Constructs a `Trust` from arbitrary key bytes; available only with `--features update-test`.
    #[cfg(feature = "update-test")]
    pub fn test(bytes: [u8; 32]) -> Result<Self, UnavailableReason> {
        Self::from_bytes(&bytes)
    }

    /// Unit-test helper inside this crate only; default non-test builds cannot construct a `Trust`
    /// from anything other than [`RELEASE_KEY`].
    #[cfg(test)]
    pub(crate) fn for_unit_test(bytes: [u8; 32]) -> Result<Self, UnavailableReason> {
        Self::from_bytes(&bytes)
    }

    /// First 8 bytes of SHA-256 of the public key, lowercase hex (16 chars).
    pub fn fingerprint(&self) -> String {
        key_fingerprint(self.key.as_bytes())
    }

    /// Raw 32-byte public key.
    pub fn as_bytes(&self) -> &[u8; 32] {
        self.key.as_bytes()
    }

    /// Strict Ed25519 verification (`verify_strict`) over exact raw manifest bytes.
    pub fn verify_strict(&self, manifest_bytes: &[u8], sig_bytes: &[u8]) -> bool {
        let Ok(sig) = Signature::from_slice(sig_bytes) else {
            return false;
        };
        self.key.verify_strict(manifest_bytes, &sig).is_ok()
    }
}

#[cfg(any(test, feature = "update-test"))]
pub fn decode_hex_32(hex: &str) -> Option<[u8; 32]> {
    let hex = hex.trim();
    if hex.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    #[test]
    fn release_key_if_set_decodes_and_is_not_weak() {
        if let Some(bytes) = RELEASE_KEY {
            let trust = Trust::from_bytes(&bytes).expect("RELEASE_KEY must decode and not be weak");
            assert_eq!(trust.fingerprint().len(), 16);
        }
    }

    #[test]
    fn rejects_weak_or_malformed_keys() {
        // The identity point (all-zero encoding except low bits / torsion points) is weak.
        let mut identity = [0u8; 32];
        identity[0] = 1;
        assert_eq!(
            Trust::for_unit_test(identity),
            Err(UnavailableReason::InvalidKey)
        );
        // All-zero bytes decode to a low-order point (weak).
        assert_eq!(
            Trust::for_unit_test([0u8; 32]),
            Err(UnavailableReason::InvalidKey)
        );
    }

    #[test]
    fn verifies_valid_signature_and_rejects_bad_lengths_or_wrong_key() {
        let mut seed = [0u8; 32];
        getrandom::fill(&mut seed).unwrap();
        let sk = SigningKey::from_bytes(&seed);
        let trust = Trust::for_unit_test(sk.verifying_key().to_bytes()).unwrap();

        let msg = b"hello signed manifest";
        let sig = sk.sign(msg);
        assert!(trust.verify_strict(msg, &sig.to_bytes()));
        assert!(!trust.verify_strict(b"hello signed manifesT", &sig.to_bytes()));
        assert!(!trust.verify_strict(msg, &sig.to_bytes()[..63]));
        let mut long = sig.to_bytes().to_vec();
        long.push(0);
        assert!(!trust.verify_strict(msg, &long));
    }
}
