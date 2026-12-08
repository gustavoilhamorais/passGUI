//! Passkey key pairs: generation, PKCS#8 storage, COSE public keys and signatures.

use super::{PasskeyError, cbor};
use p256::ecdsa::signature::Signer;
use p256::pkcs8::{DecodePrivateKey, EncodePrivateKey, EncodePublicKey};
use zeroize::Zeroizing;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Algorithm {
    /// ECDSA on P-256 with SHA-256, COSE -7. Every site accepts it.
    Es256,
    /// EdDSA on Ed25519, COSE -8.
    Ed25519,
}

impl Algorithm {
    pub fn cose(self) -> i64 {
        match self {
            Self::Es256 => -7,
            Self::Ed25519 => -8,
        }
    }

    pub fn from_cose(id: i64) -> Option<Self> {
        match id {
            -7 => Some(Self::Es256),
            -8 => Some(Self::Ed25519),
            _ => None,
        }
    }

    /// The name stored in `passkeyAlgorithm`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Es256 => "ES256",
            Self::Ed25519 => "Ed25519",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        let name = name.trim();
        if name.eq_ignore_ascii_case("ES256") {
            Some(Self::Es256)
        } else if name.eq_ignore_ascii_case("Ed25519") || name.eq_ignore_ascii_case("EdDSA") {
            Some(Self::Ed25519)
        } else {
            None
        }
    }

    /// The first algorithm in the site's `pubKeyCredParams` that passGUI can make. An empty list
    /// means the WebAuthn default, which includes ES256.
    pub fn negotiate(site_preference: &[i64]) -> Option<Self> {
        if site_preference.is_empty() {
            return Some(Self::Es256);
        }
        site_preference.iter().find_map(|&id| Self::from_cose(id))
    }
}

pub enum PrivateKey {
    Es256(p256::ecdsa::SigningKey),
    Ed25519(ed25519_dalek::SigningKey),
}

impl PrivateKey {
    pub fn generate(alg: Algorithm) -> Self {
        let mut seed = Zeroizing::new([0u8; 32]);
        loop {
            getrandom::fill(seed.as_mut()).expect("OS CSPRNG unavailable");
            match alg {
                Algorithm::Ed25519 => {
                    return Self::Ed25519(ed25519_dalek::SigningKey::from_bytes(&seed));
                }
                // Rejects 0 and values ≥ the group order, about 2⁻³² of draws.
                Algorithm::Es256 => {
                    if let Ok(key) = p256::ecdsa::SigningKey::from_slice(seed.as_ref()) {
                        return Self::Es256(key);
                    }
                }
            }
        }
    }

    /// Reads a PKCS#8 (DER) private key of either algorithm; the key's OID tells which.
    pub fn from_pkcs8(der: &[u8]) -> Result<Self, PasskeyError> {
        if let Ok(key) = p256::ecdsa::SigningKey::from_pkcs8_der(der) {
            return Ok(Self::Es256(key));
        }
        ed25519_dalek::SigningKey::from_pkcs8_der(der)
            .map(Self::Ed25519)
            .map_err(|e| {
                PasskeyError::InvalidKey(format!("not a P-256 or Ed25519 PKCS#8 key ({e})"))
            })
    }

    pub fn to_pkcs8(&self) -> Zeroizing<Vec<u8>> {
        let doc = match self {
            Self::Es256(k) => k.to_pkcs8_der(),
            Self::Ed25519(k) => k.to_pkcs8_der(),
        };
        doc.expect("encoding a valid key as PKCS#8").to_bytes()
    }

    pub fn algorithm(&self) -> Algorithm {
        match self {
            Self::Es256(_) => Algorithm::Es256,
            Self::Ed25519(_) => Algorithm::Ed25519,
        }
    }

    /// The public key as DER SubjectPublicKeyInfo, what `AuthenticatorAttestationResponse.
    /// getPublicKey()` returns to the page.
    pub fn public_key_spki(&self) -> Vec<u8> {
        let doc = match self {
            Self::Es256(k) => k.verifying_key().to_public_key_der(),
            Self::Ed25519(k) => k.verifying_key().to_public_key_der(),
        };
        doc.expect("encoding a valid public key as SPKI").into_vec()
    }

    /// The public key as a COSE_Key (RFC 9053), in CTAP2 canonical key order.
    pub fn cose_public_key(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(77);
        match self {
            Self::Es256(k) => {
                let point = k.verifying_key().to_sec1_point(false);
                let (x, y) = (
                    point.x().expect("uncompressed"),
                    point.y().expect("uncompressed"),
                );
                cbor::map(&mut out, 5);
                cbor::int(&mut out, 1); // kty
                cbor::int(&mut out, 2); // EC2
                cbor::int(&mut out, 3); // alg
                cbor::int(&mut out, Algorithm::Es256.cose());
                cbor::int(&mut out, -1); // crv
                cbor::int(&mut out, 1); // P-256
                cbor::int(&mut out, -2);
                cbor::bytes(&mut out, x);
                cbor::int(&mut out, -3);
                cbor::bytes(&mut out, y);
            }
            Self::Ed25519(k) => {
                cbor::map(&mut out, 4);
                cbor::int(&mut out, 1); // kty
                cbor::int(&mut out, 1); // OKP
                cbor::int(&mut out, 3); // alg
                cbor::int(&mut out, Algorithm::Ed25519.cose());
                cbor::int(&mut out, -1); // crv
                cbor::int(&mut out, 6); // Ed25519
                cbor::int(&mut out, -2);
                cbor::bytes(&mut out, k.verifying_key().as_bytes());
            }
        }
        out
    }

    /// Signs `message`: an ASN.1 DER signature for ES256, the raw 64 bytes for Ed25519, as
    /// WebAuthn expects for each.
    pub fn sign(&self, message: &[u8]) -> Vec<u8> {
        match self {
            Self::Es256(k) => {
                let sig: p256::ecdsa::DerSignature = k.sign(message);
                sig.as_bytes().to_vec()
            }
            Self::Ed25519(k) => k.sign(message).to_bytes().to_vec(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::signature::Verifier;
    use p256::pkcs8::DecodePublicKey;

    #[test]
    fn negotiates_the_sites_first_supported_algorithm() {
        assert_eq!(
            Algorithm::negotiate(&[-257, -8, -7]),
            Some(Algorithm::Ed25519)
        );
        assert_eq!(Algorithm::negotiate(&[-7, -257]), Some(Algorithm::Es256));
        assert_eq!(Algorithm::negotiate(&[]), Some(Algorithm::Es256));
        assert_eq!(Algorithm::negotiate(&[-257, -35]), None);
        assert_eq!(Algorithm::from_name("eddsa"), Some(Algorithm::Ed25519));
        assert_eq!(
            Algorithm::from_name(Algorithm::Es256.name()),
            Some(Algorithm::Es256)
        );
    }

    #[test]
    fn pkcs8_round_trip_keeps_the_key() {
        for alg in [Algorithm::Es256, Algorithm::Ed25519] {
            let key = PrivateKey::generate(alg);
            let back = PrivateKey::from_pkcs8(&key.to_pkcs8()).unwrap();
            assert_eq!(back.algorithm(), alg);
            assert_eq!(back.public_key_spki(), key.public_key_spki());
        }
        assert!(PrivateKey::from_pkcs8(b"nope").is_err());
    }

    #[test]
    fn es256_signatures_verify_against_the_spki_and_cose_keys() {
        let key = PrivateKey::generate(Algorithm::Es256);
        let sig = p256::ecdsa::DerSignature::from_bytes(&key.sign(b"msg")).unwrap();

        let from_spki =
            p256::ecdsa::VerifyingKey::from_public_key_der(&key.public_key_spki()).unwrap();
        from_spki.verify(b"msg", &sig).unwrap();
        assert!(from_spki.verify(b"other", &sig).is_err());

        let cose = key.cose_public_key();
        assert_eq!(cose.len(), 77);
        assert_eq!(
            cose[..10],
            [0xa5, 0x01, 0x02, 0x03, 0x26, 0x20, 0x01, 0x21, 0x58, 0x20]
        );
        assert_eq!(cose[42..45], [0x22, 0x58, 0x20]);
        let mut sec1 = vec![0x04];
        sec1.extend_from_slice(&cose[10..42]);
        sec1.extend_from_slice(&cose[45..77]);
        let from_cose = p256::ecdsa::VerifyingKey::from_sec1_bytes(&sec1).unwrap();
        from_cose.verify(b"msg", &sig).unwrap();
    }

    #[test]
    fn ed25519_signatures_verify_against_the_spki_and_cose_keys() {
        let key = PrivateKey::generate(Algorithm::Ed25519);
        let raw = key.sign(b"msg");
        assert_eq!(raw.len(), 64);
        let sig = ed25519_dalek::Signature::from_slice(&raw).unwrap();

        let from_spki =
            ed25519_dalek::VerifyingKey::from_public_key_der(&key.public_key_spki()).unwrap();
        from_spki.verify(b"msg", &sig).unwrap();
        assert!(from_spki.verify(b"other", &sig).is_err());

        let cose = key.cose_public_key();
        assert_eq!(
            cose[..9],
            [0xa4, 0x01, 0x01, 0x03, 0x27, 0x20, 0x06, 0x21, 0x58]
        );
        let from_cose =
            ed25519_dalek::VerifyingKey::from_bytes(cose[10..42].try_into().unwrap()).unwrap();
        from_cose.verify(b"msg", &sig).unwrap();
    }
}
