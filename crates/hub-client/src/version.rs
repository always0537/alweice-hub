//! Release version numbers: `<major>.<minor>.<patch>`, three decimal numbers with nothing before
//! or after them (no `v`, no `-rc1`) and no leading zeros (`01.2.3` is refused; a lone `0` is
//! fine). Versions compare part by part as numbers, so `0.10.0` is larger than `0.9.9`.

use std::fmt;

/// A release version. The fields are declared in this order so that the derived `Ord` compares
/// major, then minor, then patch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl Version {
    /// `<major>.<minor>.<patch>`; `None` for anything else (`v0.3.1`, `0.3`, `0.3.1-rc1`,
    /// `01.2.3`, a part larger than `u64`).
    pub fn parse(s: &str) -> Option<Version> {
        let parts: Vec<&str> = s.split('.').collect();
        let [major, minor, patch] = parts.as_slice() else {
            return None;
        };
        Some(Version {
            major: number(major)?,
            minor: number(minor)?,
            patch: number(patch)?,
        })
    }
}

/// One part: decimal digits only, no leading zero unless it is `0` itself.
fn number(part: &str) -> Option<u64> {
    let digits = !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let no_leading_zero = part == "0" || !part.starts_with('0');
    if digits && no_leading_zero {
        part.parse().ok()
    } else {
        None
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}
