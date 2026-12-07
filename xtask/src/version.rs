//! Release version numbers: `<major>.<minor>.<patch>`, digits only, never a leading `v`.

/// `(major, minor, patch)` of `<x>.<y>.<z>`; `None` for anything else (`v0.3.1`, `0.3`,
/// `0.3.1-rc1`, `01.2.3`).
pub fn parse(s: &str) -> Option<(u64, u64, u64)> {
    let parts: Vec<&str> = s.split('.').collect();
    let [a, b, c] = parts.as_slice() else {
        return None;
    };
    let num = |p: &str| -> Option<u64> {
        let digits = !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
        let no_leading_zero = p == "0" || !p.starts_with('0');
        if digits && no_leading_zero {
            p.parse().ok()
        } else {
            None
        }
    };
    Some((num(a)?, num(b)?, num(c)?))
}

/// Checks a `--version` value: `<x>.<y>.<z>` without `v`.
pub fn check_arg(version: &str) -> Result<(), String> {
    if parse(version).is_some() {
        Ok(())
    } else if version.starts_with('v') && parse(&version[1..]).is_some() {
        Err(format!(
            "--version {version}: give the version without the v"
        ))
    } else {
        Err(format!(
            "--version {version} is not <major>.<minor>.<patch>"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(parse("0.3.1"), Some((0, 3, 1)));
        assert_eq!(parse("10.20.30"), Some((10, 20, 30)));
        for bad in [
            "v0.3.1",
            "0.3",
            "0.3.1-rc1",
            "0.3.1.2",
            "01.2.3",
            "a.b.c",
            "",
            "0..1",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        assert!(check_arg("0.3.1").is_ok());
        assert!(check_arg("v0.3.1").unwrap_err().contains("without the v"));
    }
}
