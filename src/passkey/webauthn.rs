//! The authenticator half of WebAuthn: `authenticatorMakeCredential` and
//! `authenticatorGetAssertion` (CTAP 2.1 §6.1–6.2), minus the transport. The extension builds
//! `clientDataJSON` and the page-facing objects; this builds and signs `authenticatorData`.

use super::{Algorithm, PasskeyError, PrivateKey, b64, cbor, unb64};
use crate::pass_format::PasskeyFields;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

/// passGUI's authenticator model (a random UUID, 4bcf29a6-0aa3-4bdd-87a7-978c71f07bdf). Sites use
/// it to name the passkey's provider; with `none` attestation nothing vouches for it.
pub const AAGUID: [u8; 16] = [
    0x4b, 0xcf, 0x29, 0xa6, 0x0a, 0xa3, 0x4b, 0xdd, 0x87, 0xa7, 0x97, 0x8c, 0x71, 0xf0, 0x7b, 0xdf,
];

const FLAG_UP: u8 = 0x01;
const FLAG_UV: u8 = 0x04;
const FLAG_BE: u8 = 0x08;
const FLAG_BS: u8 = 0x10;
const FLAG_AT: u8 = 0x40;

/// What the approval established, reported to the site in the flags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Verification {
    /// The user verified themselves (an unlocked vault and approval, or Touch ID). User presence
    /// is always reported: nothing is signed without an approval.
    pub user_verified: bool,
    /// The store syncs somewhere (a git remote), so the passkey is backed up.
    pub backed_up: bool,
}

impl Verification {
    fn flags(self) -> u8 {
        // Backup-eligible always: a pass store can be synced at any time, and the flag can't
        // change over the credential's life.
        let mut f = FLAG_UP | FLAG_BE;
        if self.user_verified {
            f |= FLAG_UV;
        }
        if self.backed_up {
            f |= FLAG_BS;
        }
        f
    }
}

/// `authenticatorData` (WebAuthn §6.1): rpIdHash, flags, a signature counter of 0, and on
/// registration the attested credential data. The counter stays 0, as synced passkeys report,
/// so signing in never rewrites the entry or makes a git commit.
pub fn authenticator_data(rp_id: &str, flags: u8, attested: Option<(&[u8], &[u8])>) -> Vec<u8> {
    let mut out = Sha256::digest(rp_id.as_bytes()).to_vec();
    out.push(flags);
    out.extend(0u32.to_be_bytes());
    if let Some((credential_id, cose_key)) = attested {
        out.extend(AAGUID);
        out.extend((credential_id.len() as u16).to_be_bytes());
        out.extend(credential_id);
        out.extend(cose_key);
    }
    out
}

/// A registration request that has passed the origin checks.
#[derive(Clone, Copy, Debug)]
pub struct NewCredential<'a> {
    pub rp_id: &'a str,
    pub rp_name: Option<&'a str>,
    pub user_handle: &'a [u8],
    pub user_name: Option<&'a str>,
    pub user_display_name: Option<&'a str>,
    /// `pubKeyCredParams` algorithms, in the site's order of preference.
    pub algorithms: &'a [i64],
    pub client_data_hash: &'a [u8; 32],
    pub verification: Verification,
}

pub struct Registration {
    /// What to store in the entry.
    pub passkey: PasskeyFields,
    pub credential_id: Vec<u8>,
    pub algorithm: Algorithm,
    pub authenticator_data: Vec<u8>,
    pub attestation_object: Vec<u8>,
    pub public_key_spki: Vec<u8>,
}

/// Makes a new discoverable passkey with `none` attestation. `created` is stored as
/// `passkeyCreated`.
pub fn make_credential(req: &NewCredential, created: String) -> Result<Registration, PasskeyError> {
    if req.user_handle.is_empty() || req.user_handle.len() > 64 {
        return Err(PasskeyError::InvalidField("user handle"));
    }
    let algorithm =
        Algorithm::negotiate(req.algorithms).ok_or(PasskeyError::UnsupportedAlgorithm)?;
    let key = PrivateKey::generate(algorithm);
    let mut credential_id = vec![0u8; 16];
    getrandom::fill(&mut credential_id).expect("OS CSPRNG unavailable");

    let authenticator_data = authenticator_data(
        req.rp_id,
        req.verification.flags() | FLAG_AT,
        Some((&credential_id, &key.cose_public_key())),
    );
    let mut attestation_object = Vec::with_capacity(authenticator_data.len() + 32);
    cbor::map(&mut attestation_object, 3);
    cbor::text(&mut attestation_object, "fmt");
    cbor::text(&mut attestation_object, "none");
    cbor::text(&mut attestation_object, "attStmt");
    cbor::map(&mut attestation_object, 0);
    cbor::text(&mut attestation_object, "authData");
    cbor::bytes(&mut attestation_object, &authenticator_data);

    let non_empty = |s: Option<&str>| {
        s.map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let passkey = PasskeyFields {
        rp_id: req.rp_id.to_owned(),
        rp_name: non_empty(req.rp_name),
        user_name: non_empty(req.user_name),
        user_display_name: non_empty(req.user_display_name),
        user_handle: b64(req.user_handle),
        credential_id: b64(&credential_id),
        algorithm: algorithm.name().to_owned(),
        key: Zeroizing::new(b64(&key.to_pkcs8())),
        created: Some(created),
    };
    Ok(Registration {
        passkey,
        credential_id,
        algorithm,
        authenticator_data,
        attestation_object,
        public_key_spki: key.public_key_spki(),
    })
}

pub struct Assertion {
    pub credential_id: Vec<u8>,
    pub authenticator_data: Vec<u8>,
    pub signature: Vec<u8>,
    pub user_handle: Vec<u8>,
}

/// Signs a sign-in with a stored passkey. `rp_id` is the checked rpId of the request; a passkey
/// made for another rpId is refused.
pub fn get_assertion(
    passkey: &PasskeyFields,
    rp_id: &str,
    client_data_hash: &[u8; 32],
    verification: Verification,
) -> Result<Assertion, PasskeyError> {
    if passkey.rp_id != rp_id {
        return Err(super::OriginError::RpIdMismatch.into());
    }
    let credential_id = unb64(&passkey.credential_id)
        .filter(|c| !c.is_empty())
        .ok_or(PasskeyError::InvalidField("passkeyCredentialId"))?;
    let user_handle =
        unb64(&passkey.user_handle).ok_or(PasskeyError::InvalidField("passkeyUserHandle"))?;
    let der = Zeroizing::new(unb64(&passkey.key).ok_or(PasskeyError::InvalidField("passkeyKey"))?);
    let key = PrivateKey::from_pkcs8(&der)?;
    if !passkey.algorithm.is_empty()
        && Algorithm::from_name(&passkey.algorithm) != Some(key.algorithm())
    {
        return Err(PasskeyError::InvalidField("passkeyAlgorithm"));
    }

    let authenticator_data = authenticator_data(rp_id, verification.flags(), None);
    let mut signed = authenticator_data.clone();
    signed.extend_from_slice(client_data_hash);
    Ok(Assertion {
        credential_id,
        signature: key.sign(&signed),
        authenticator_data,
        user_handle,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::signature::Verifier;
    use p256::pkcs8::DecodePublicKey;

    const VERIFIED: Verification = Verification {
        user_verified: true,
        backed_up: false,
    };

    fn request<'a>(algorithms: &'a [i64], hash: &'a [u8; 32]) -> NewCredential<'a> {
        NewCredential {
            rp_id: "webauthn.io",
            rp_name: Some("WebAuthn.io"),
            user_handle: b"user-1",
            user_name: Some("alice"),
            user_display_name: Some(" "),
            algorithms,
            client_data_hash: hash,
            verification: VERIFIED,
        }
    }

    /// Checks a signature the way a relying party does, with only the SPKI public key.
    fn rp_verifies(
        spki: &[u8],
        alg: Algorithm,
        auth_data: &[u8],
        client_hash: &[u8; 32],
        sig: &[u8],
    ) -> bool {
        let mut signed = auth_data.to_vec();
        signed.extend_from_slice(client_hash);
        match alg {
            Algorithm::Es256 => {
                let vk = p256::ecdsa::VerifyingKey::from_public_key_der(spki).unwrap();
                let sig = p256::ecdsa::DerSignature::from_bytes(sig).unwrap();
                vk.verify(&signed, &sig).is_ok()
            }
            Algorithm::Ed25519 => {
                let vk = ed25519_dalek::VerifyingKey::from_public_key_der(spki).unwrap();
                let sig = ed25519_dalek::Signature::from_slice(sig).unwrap();
                vk.verify(&signed, &sig).is_ok()
            }
        }
    }

    #[test]
    fn authenticator_data_layout() {
        let plain = authenticator_data("example.com", 0x1d, None);
        assert_eq!(plain.len(), 37);
        assert_eq!(plain[..32], Sha256::digest(b"example.com")[..]);
        assert_eq!(plain[32], 0x1d);
        assert_eq!(plain[33..37], [0, 0, 0, 0]);

        let attested = authenticator_data("example.com", 0x45, Some((&[7; 16], &[0xa0])));
        assert_eq!(attested[37..53], AAGUID);
        assert_eq!(attested[53..55], [0, 16]);
        assert_eq!(attested[55..71], [7; 16]);
        assert_eq!(attested[71..], [0xa0]);
    }

    #[test]
    fn flags_report_presence_verification_and_backup() {
        let f = |uv, bs| {
            Verification {
                user_verified: uv,
                backed_up: bs,
            }
            .flags()
        };
        assert_eq!(f(false, false), 0x09);
        assert_eq!(f(true, false), 0x0d);
        assert_eq!(f(true, true), 0x1d);
    }

    #[test]
    fn registers_then_signs_in_with_both_algorithms() {
        for (prefs, alg) in [
            (&[-7i64][..], Algorithm::Es256),
            (&[-8, -7][..], Algorithm::Ed25519),
        ] {
            let create_hash = [1u8; 32];
            let reg = make_credential(&request(prefs, &create_hash), "2026-12-07T23:41:33Z".into())
                .unwrap();
            assert_eq!(reg.algorithm, alg);
            assert_eq!(reg.passkey.rp_id, "webauthn.io");
            assert_eq!(reg.passkey.rp_name.as_deref(), Some("WebAuthn.io"));
            assert_eq!(reg.passkey.user_name.as_deref(), Some("alice"));
            assert_eq!(
                reg.passkey.user_display_name, None,
                "blank names aren't stored"
            );
            assert_eq!(reg.passkey.algorithm, alg.name());
            assert_eq!(
                unb64(&reg.passkey.credential_id).unwrap(),
                reg.credential_id
            );

            // attestationObject = {"fmt": "none", "attStmt": {}, "authData": <authData>}
            let ao = &reg.attestation_object;
            let head = b"\xa3\x63fmt\x64none\x67attStmt\xa0\x68authData";
            assert_eq!(ao[..head.len()], head[..]);
            assert!(ao.ends_with(&reg.authenticator_data));
            assert_eq!(reg.authenticator_data[32], 0x4d, "UP UV BE AT");

            // The stored entry round-trips through pass_format and signs a sign-in.
            let mut entry = crate::pass_format::ParsedEntry::parse("");
            entry.passkey = Some(reg.passkey.clone());
            let reparsed = crate::pass_format::ParsedEntry::parse(&entry.serialize());
            let stored = reparsed.passkey.clone().unwrap();
            let get_hash = [2u8; 32];
            let assertion = get_assertion(&stored, "webauthn.io", &get_hash, VERIFIED).unwrap();
            assert_eq!(assertion.credential_id, reg.credential_id);
            assert_eq!(assertion.user_handle, b"user-1");
            assert_eq!(assertion.authenticator_data.len(), 37);
            assert!(rp_verifies(
                &reg.public_key_spki,
                alg,
                &assertion.authenticator_data,
                &get_hash,
                &assertion.signature
            ));
            assert!(!rp_verifies(
                &reg.public_key_spki,
                alg,
                &assertion.authenticator_data,
                &create_hash,
                &assertion.signature
            ));
        }
    }

    #[test]
    fn refuses_what_it_cannot_or_must_not_do() {
        let hash = [0u8; 32];
        assert_eq!(
            make_credential(&request(&[-257], &hash), String::new()).err(),
            Some(PasskeyError::UnsupportedAlgorithm)
        );
        let mut long_handle = request(&[-7], &hash);
        long_handle.user_handle = &[1; 65];
        assert!(make_credential(&long_handle, String::new()).is_err());

        let reg = make_credential(&request(&[-7], &hash), String::new()).unwrap();
        assert_eq!(
            get_assertion(&reg.passkey, "evil.example", &hash, VERIFIED).err(),
            Some(PasskeyError::Origin(
                super::super::OriginError::RpIdMismatch
            ))
        );
        let mut wrong_alg = reg.passkey.clone();
        wrong_alg.algorithm = "Ed25519".into();
        assert_eq!(
            get_assertion(&wrong_alg, "webauthn.io", &hash, VERIFIED).err(),
            Some(PasskeyError::InvalidField("passkeyAlgorithm"))
        );
        let mut no_key = reg.passkey.clone();
        no_key.key = Zeroizing::new("!!".into());
        assert!(get_assertion(&no_key, "webauthn.io", &hash, VERIFIED).is_err());
    }
}
