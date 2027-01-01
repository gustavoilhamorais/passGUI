//! Strict stable SemVer (`MAJOR.MINOR.PATCH`): no pre-release, build metadata, `v` prefix,
//! or leading zeros.

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use std::fmt;
use std::str::FromStr;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionError(pub String);

impl fmt::Display for VersionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for VersionError {}

impl Version {
    pub const fn new(major: u64, minor: u64, patch: u64) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }

    /// The running binary's `CARGO_PKG_VERSION`.
    pub fn current() -> Self {
        env!("CARGO_PKG_VERSION")
            .parse()
            .expect("CARGO_PKG_VERSION must be valid MAJOR.MINOR.PATCH")
    }
}

fn parse_component(part: &str) -> Result<u64, VersionError> {
    if part.is_empty() {
        return Err(VersionError("empty version component".into()));
    }
    if !part.bytes().all(|b| b.is_ascii_digit()) {
        return Err(VersionError(format!(
            "non-digit in version component: {part:?}"
        )));
    }
    if part.len() > 1 && part.starts_with('0') {
        return Err(VersionError(format!(
            "leading zero in version component: {part:?}"
        )));
    }
    part.parse::<u64>()
        .map_err(|_| VersionError(format!("version component overflow: {part:?}")))
}

impl FromStr for Version {
    type Err = VersionError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut parts = s.split('.');
        let major = parts
            .next()
            .ok_or_else(|| VersionError("missing major version".into()))?;
        let minor = parts
            .next()
            .ok_or_else(|| VersionError("missing minor version".into()))?;
        let patch = parts
            .next()
            .ok_or_else(|| VersionError("missing patch version".into()))?;
        if parts.next().is_some() {
            return Err(VersionError(format!("too many version components: {s:?}")));
        }
        Ok(Self {
            major: parse_component(major)?,
            minor: parse_component(minor)?,
            patch: parse_component(patch)?,
        })
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

impl Serialize for Version {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for Version {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        s.parse().map_err(de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_orders_strict_semver() {
        let v049: Version = "0.4.9".parse().unwrap();
        let v0410: Version = "0.4.10".parse().unwrap();
        let v050: Version = "0.5.0".parse().unwrap();
        let v100: Version = "1.0.0".parse().unwrap();
        assert!(v0410 > v049);
        assert!(v050 > v0410);
        assert!(v100 > v050);
        assert_eq!(Version::new(0, 0, 0).to_string(), "0.0.0");
        assert_eq!("0.0.0".parse::<Version>().unwrap(), Version::new(0, 0, 0));
        assert_eq!(Version::current().to_string(), env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn refuses_prerelease_prefixes_leading_zeros_and_extra_parts() {
        for bad in [
            "",
            "0.4",
            "0.4.0.1",
            "0.5.0-rc.1",
            "0.5.0+build.1",
            "v0.5.0",
            "00.4.1",
            "0.04.1",
            "0.4.01",
            " 0.4.1",
            "0.4.1 ",
            "+0.4.1",
            "-0.4.1",
            "0.4.a",
        ] {
            assert!(
                bad.parse::<Version>().is_err(),
                "version {bad:?} should be refused"
            );
        }
    }
}
