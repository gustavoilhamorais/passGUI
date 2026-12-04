use crate::wordlist::WORDS;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

const LOWER: &[u8] = b"abcdefghijklmnopqrstuvwxyz";
const UPPER: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const DIGITS: &[u8] = b"0123456789";
const SYMBOLS: &[u8] = b"!@#$%^&*()-_=+[]{};:,.<>?";
const AMBIGUOUS: &[u8] = b"Il1O0o|`'\"";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasswordOptions {
    pub length: usize,
    pub lowercase: bool,
    pub uppercase: bool,
    pub digits: bool,
    pub symbols: bool,
    pub exclude_ambiguous: bool,
}

impl Default for PasswordOptions {
    fn default() -> Self {
        Self {
            length: 24,
            lowercase: true,
            uppercase: true,
            digits: true,
            symbols: true,
            exclude_ambiguous: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PassphraseOptions {
    pub words: usize,
    pub separator: char,
    pub capitalize: bool,
    pub include_number: bool,
}

impl Default for PassphraseOptions {
    fn default() -> Self {
        Self {
            words: 5,
            separator: '-',
            capitalize: true,
            include_number: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrengthLevel {
    Weak,
    Fair,
    Strong,
    Excellent,
}

impl StrengthLevel {
    pub fn label(self) -> &'static str {
        match self {
            Self::Weak => "Weak",
            Self::Fair => "Fair",
            Self::Strong => "Strong",
            Self::Excellent => "Excellent",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PasswordHealth {
    pub entropy_bits: f32,
    pub level: StrengthLevel,
}

fn rand_u32() -> u32 {
    let mut buf = [0u8; 4];
    getrandom::fill(&mut buf).expect("OS CSPRNG unavailable");
    u32::from_ne_bytes(buf)
}

fn rand_index(bound: usize) -> usize {
    debug_assert!(bound > 0);
    let bound_u32 = bound as u32;
    let zone = u32::MAX - (u32::MAX % bound_u32);
    loop {
        let v = rand_u32();
        if v < zone {
            return (v % bound_u32) as usize;
        }
    }
}

fn filter_chars(set: &[u8], exclude_ambiguous: bool) -> Vec<u8> {
    if !exclude_ambiguous {
        return set.to_vec();
    }
    set.iter()
        .copied()
        .filter(|b| !AMBIGUOUS.contains(b))
        .collect()
}

pub fn generate_password(opts: &PasswordOptions) -> Zeroizing<String> {
    let length = opts.length.clamp(8, 64);
    let mut pools: Vec<Vec<u8>> = Vec::new();
    if opts.lowercase {
        pools.push(filter_chars(LOWER, opts.exclude_ambiguous));
    }
    if opts.uppercase {
        pools.push(filter_chars(UPPER, opts.exclude_ambiguous));
    }
    if opts.digits {
        pools.push(filter_chars(DIGITS, opts.exclude_ambiguous));
    }
    if opts.symbols {
        pools.push(filter_chars(SYMBOLS, opts.exclude_ambiguous));
    }
    if pools.is_empty() {
        pools.push(filter_chars(LOWER, opts.exclude_ambiguous));
    }

    let combined: Vec<u8> = pools.iter().flat_map(|p| p.iter().copied()).collect();
    let mut chars: Vec<u8> = Vec::with_capacity(length);

    // Guarantee at least one character from each enabled pool.
    for pool in &pools {
        if chars.len() < length && !pool.is_empty() {
            chars.push(pool[rand_index(pool.len())]);
        }
    }
    while chars.len() < length {
        chars.push(combined[rand_index(combined.len())]);
    }

    // Fisher-Yates shuffle with unbiased CSPRNG.
    for i in (1..chars.len()).rev() {
        let j = rand_index(i + 1);
        chars.swap(i, j);
    }

    Zeroizing::new(String::from_utf8(chars).expect("ASCII password bytes"))
}

pub fn generate_passphrase(opts: &PassphraseOptions) -> Zeroizing<String> {
    let count = opts.words.clamp(3, 10);
    let num_slot = if opts.include_number {
        Some(rand_index(count))
    } else {
        None
    };

    let mut parts = Vec::with_capacity(count);
    for i in 0..count {
        let raw = WORDS[rand_index(WORDS.len())];
        let mut word = if opts.capitalize {
            let mut chars = raw.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => String::new(),
            }
        } else {
            raw.to_owned()
        };
        if num_slot == Some(i) {
            word.push_str(&rand_index(100).to_string());
        }
        parts.push(word);
    }
    let sep = opts.separator.to_string();
    Zeroizing::new(parts.join(&sep))
}

pub fn assess_strength(password: &str) -> PasswordHealth {
    if password.is_empty() {
        return PasswordHealth {
            entropy_bits: 0.0,
            level: StrengthLevel::Weak,
        };
    }
    let has_lower = password.bytes().any(|b| b.is_ascii_lowercase());
    let has_upper = password.bytes().any(|b| b.is_ascii_uppercase());
    let has_digit = password.bytes().any(|b| b.is_ascii_digit());
    let has_symbol = password.bytes().any(|b| b.is_ascii_punctuation() || b == b' ');
    let has_unicode = password.chars().any(|c| !c.is_ascii());

    let mut alphabet: f32 = 0.0;
    if has_lower {
        alphabet += 26.0;
    }
    if has_upper {
        alphabet += 26.0;
    }
    if has_digit {
        alphabet += 10.0;
    }
    if has_symbol {
        alphabet += 32.0;
    }
    if has_unicode {
        alphabet += 64.0;
    }
    if alphabet < 2.0 {
        alphabet = 2.0;
    }

    let len = password.chars().count() as f32;
    let entropy_bits = len * alphabet.log2();
    let level = if entropy_bits < 40.0 || len < 8.0 {
        StrengthLevel::Weak
    } else if entropy_bits < 65.0 {
        StrengthLevel::Fair
    } else if entropy_bits < 95.0 {
        StrengthLevel::Strong
    } else {
        StrengthLevel::Excellent
    };

    PasswordHealth {
        entropy_bits,
        level,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_password_honoring_constraints() {
        let opts = PasswordOptions {
            length: 20,
            lowercase: true,
            uppercase: true,
            digits: true,
            symbols: true,
            exclude_ambiguous: true,
        };
        let pw = generate_password(&opts);
        assert_eq!(pw.len(), 20);
        assert!(pw.bytes().any(|b| b.is_ascii_lowercase()));
        assert!(pw.bytes().any(|b| b.is_ascii_uppercase()));
        assert!(pw.bytes().any(|b| b.is_ascii_digit()));
        assert!(!pw.bytes().any(|b| AMBIGUOUS.contains(&b)));
        assert_eq!(assess_strength(&pw).level, StrengthLevel::Excellent);
    }

    #[test]
    fn generates_passphrase_with_separator_and_number() {
        let opts = PassphraseOptions {
            words: 5,
            separator: '-',
            capitalize: true,
            include_number: true,
        };
        let phrase = generate_passphrase(&opts);
        let parts: Vec<&str> = phrase.split('-').collect();
        assert_eq!(parts.len(), 5);
        assert!(parts.iter().all(|p| p.chars().next().unwrap().is_ascii_uppercase()));
        assert!(phrase.chars().any(|c| c.is_ascii_digit()));
    }

    #[test]
    fn strength_meter_distinguishes_weak_and_strong() {
        assert_eq!(assess_strength("123456").level, StrengthLevel::Weak);
        assert_eq!(
            assess_strength("Tr0ub4dor&3!XyZ9#qW2").level,
            StrengthLevel::Excellent
        );
    }
}
