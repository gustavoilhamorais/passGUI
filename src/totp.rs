use hmac::{Hmac, Mac};
use sha1::Sha1;
use sha2::{Sha256, Sha512};
use std::time::{SystemTime, UNIX_EPOCH};
use zeroize::Zeroizing;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TotpAlgorithm {
    Sha1,
    Sha256,
    Sha512,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TotpConfig {
    pub secret: Zeroizing<Vec<u8>>,
    pub algorithm: TotpAlgorithm,
    pub digits: u32,
    pub period: u64,
    pub issuer: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TotpCode {
    pub code: String,
    pub remaining_secs: u64,
    pub period: u64,
}

impl TotpConfig {
    /// Parses either an `otpauth://totp/...` URI or a bare Base32 secret.
    pub fn parse(input: &str) -> Result<Self, String> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err("empty TOTP specification".into());
        }
        if let Some(rest) = trimmed.strip_prefix("otpauth://") {
            let Some((kind, after_kind)) = rest.split_once('/') else {
                return Err("malformed otpauth URI".into());
            };
            if !kind.eq_ignore_ascii_case("totp") {
                return Err(format!("unsupported OTP type: {kind}"));
            }
            let query = after_kind
                .split_once('?')
                .map(|(_, q)| q)
                .ok_or_else(|| "missing query parameters in otpauth URI".to_owned())?;

            let mut secret_b32: Option<String> = None;
            let mut algorithm = TotpAlgorithm::Sha1;
            let mut digits = 6u32;
            let mut period = 30u64;
            let mut issuer = None;

            for pair in query.split('&') {
                let Some((k, v)) = pair.split_once('=') else {
                    continue;
                };
                match k.to_ascii_lowercase().as_str() {
                    "secret" => secret_b32 = Some(percent_decode(v)),
                    "issuer" => issuer = Some(percent_decode(v)),
                    "algorithm" => {
                        algorithm = match v.to_ascii_uppercase().as_str() {
                            "SHA1" => TotpAlgorithm::Sha1,
                            "SHA256" => TotpAlgorithm::Sha256,
                            "SHA512" => TotpAlgorithm::Sha512,
                            other => return Err(format!("unsupported TOTP algorithm: {other}")),
                        };
                    }
                    "digits" => {
                        digits = v
                            .parse::<u32>()
                            .map_err(|_| format!("invalid TOTP digits: {v}"))?;
                        if !(6..=8).contains(&digits) {
                            return Err(format!("unsupported TOTP digits: {digits}"));
                        }
                    }
                    "period" => {
                        period = v
                            .parse::<u64>()
                            .map_err(|_| format!("invalid TOTP period: {v}"))?;
                        if period == 0 {
                            return Err("TOTP period must be > 0".into());
                        }
                    }
                    _ => {}
                }
            }

            let secret_str = secret_b32.ok_or_else(|| "missing secret in otpauth URI".to_owned())?;
            let secret = decode_base32(&secret_str)?;
            Ok(Self {
                secret: Zeroizing::new(secret),
                algorithm,
                digits,
                period,
                issuer,
            })
        } else {
            let secret = decode_base32(trimmed)?;
            Ok(Self {
                secret: Zeroizing::new(secret),
                algorithm: TotpAlgorithm::Sha1,
                digits: 6,
                period: 30,
                issuer: None,
            })
        }
    }

    pub fn generate_now(&self) -> TotpCode {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        self.generate_at(now)
    }

    pub fn generate_at(&self, unix_secs: u64) -> TotpCode {
        let counter = unix_secs / self.period;
        let remaining_secs = self.period - (unix_secs % self.period);
        let msg = counter.to_be_bytes();

        let digest: Vec<u8> = match self.algorithm {
            TotpAlgorithm::Sha1 => {
                let mut mac = Hmac::<Sha1>::new_from_slice(&self.secret)
                    .expect("HMAC accepts keys of any size");
                mac.update(&msg);
                mac.finalize().into_bytes().to_vec()
            }
            TotpAlgorithm::Sha256 => {
                let mut mac = Hmac::<Sha256>::new_from_slice(&self.secret)
                    .expect("HMAC accepts keys of any size");
                mac.update(&msg);
                mac.finalize().into_bytes().to_vec()
            }
            TotpAlgorithm::Sha512 => {
                let mut mac = Hmac::<Sha512>::new_from_slice(&self.secret)
                    .expect("HMAC accepts keys of any size");
                mac.update(&msg);
                mac.finalize().into_bytes().to_vec()
            }
        };

        let offset = (digest[digest.len() - 1] & 0x0f) as usize;
        let bin_code = (((digest[offset] & 0x7f) as u32) << 24)
            | ((digest[offset + 1] as u32) << 16)
            | ((digest[offset + 2] as u32) << 8)
            | (digest[offset + 3] as u32);
        let modulo = 10u32.pow(self.digits);
        let code = format!("{:0width$}", bin_code % modulo, width = self.digits as usize);

        TotpCode {
            code,
            remaining_secs,
            period: self.period,
        }
    }
}

fn decode_base32(input: &str) -> Result<Vec<u8>, String> {
    let mut buffer: u32 = 0;
    let mut bits_left: u32 = 0;
    let mut out = Vec::new();

    for ch in input.chars() {
        if ch.is_ascii_whitespace() || ch == '-' || ch == '=' {
            continue;
        }
        let val = match ch.to_ascii_uppercase() {
            'A'..='Z' => (ch.to_ascii_uppercase() as u8) - b'A',
            '2'..='7' => (ch as u8) - b'2' + 26,
            other => return Err(format!("invalid Base32 character: {other}")),
        };
        buffer = (buffer << 5) | (val as u32);
        bits_left += 5;
        if bits_left >= 8 {
            bits_left -= 8;
            out.push(((buffer >> bits_left) & 0xff) as u8);
        }
    }
    if out.is_empty() {
        return Err("empty Base32 secret".into());
    }
    Ok(out)
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((h << 4) | l);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc6238_sha1_test_vector() {
        // RFC 6238 test secret: ASCII "12345678901234567890" -> Base32 GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ
        let cfg = TotpConfig::parse(
            "otpauth://totp/Test?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&digits=8&period=30&algorithm=SHA1",
        )
        .unwrap();
        assert_eq!(cfg.generate_at(59).code, "94287082");
        assert_eq!(cfg.generate_at(1111111109).code, "07081804");
    }

    #[test]
    fn parses_bare_base32_with_spaces() {
        let cfg = TotpConfig::parse("jbsw y3dp ehpk 3pxp").unwrap();
        let code = cfg.generate_at(1_700_000_000);
        assert_eq!(code.code.len(), 6);
        assert_eq!(code.period, 30);
        assert!(code.remaining_secs >= 1 && code.remaining_secs <= 30);
    }
}
