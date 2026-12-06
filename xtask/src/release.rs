//! Helpers for the GitHub Release step of `release.yml`: `release-sha256sums` (the checksums of
//! the installers on the Release) and `release-latest` (whether this version becomes latest).

use std::io::Read;
use std::path::Path;

use sha2::{Digest, Sha256};

/// `alweice-hub-<anything>-win-x64.exe`: only the installers are listed.
pub fn is_setup_name(name: &str) -> bool {
    name.starts_with("alweice-hub-") && name.ends_with("-win-x64.exe")
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// `sha256sum` format: `<hex>  <name>` per file, sorted by name, LF line endings.
pub fn sha256sums(files: &[(String, Vec<u8>)]) -> String {
    let mut lines: Vec<(String, String)> = files
        .iter()
        .filter(|(name, _)| is_setup_name(name))
        .map(|(name, bytes)| (name.clone(), sha256_hex(bytes)))
        .collect();
    lines.sort();
    lines
        .iter()
        .map(|(name, hex)| format!("{hex}  {name}\n"))
        .collect()
}

/// `(major, minor, patch)` of `v<x>.<y>.<z>` (with `tag_prefix`) or `<x>.<y>.<z>`.
fn parse_version(s: &str, tag_prefix: bool) -> Option<(u64, u64, u64)> {
    let s = if tag_prefix { s.strip_prefix('v')? } else { s };
    let parts: Vec<&str> = s.split('.').collect();
    let [a, b, c] = parts.as_slice() else {
        return None;
    };
    let num = |p: &str| -> Option<u64> {
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        p.parse().ok()
    };
    Some((num(a)?, num(b)?, num(c)?))
}

/// Whether `version` is at least the largest published `v<x>.<y>.<z>` tag (or there is none).
/// Other tags (pre-releases, anything else) are ignored.
pub fn is_latest(version: &str, published_tags: &str) -> Result<bool, String> {
    let mine = parse_version(version, false)
        .ok_or_else(|| format!("{version} is not <major>.<minor>.<patch>"))?;
    let largest = published_tags
        .lines()
        .filter_map(|line| parse_version(line.trim(), true))
        .max();
    Ok(largest.is_none_or(|top| mine >= top))
}

fn sums_main(args: &[String]) -> Result<(), String> {
    let [dir, out] = args else {
        return Err("Usage: cargo xtask release-sha256sums <dir> <out>".to_string());
    };
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|e| format!("Cannot read {dir}: {e}"))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_setup_name(&name) && entry.path().is_file() {
            let bytes = std::fs::read(entry.path())
                .map_err(|e| format!("Cannot read {}: {e}", entry.path().display()))?;
            files.push((name, bytes));
        }
    }
    if files.is_empty() {
        return Err(format!("No alweice-hub-*-win-x64.exe in {dir}"));
    }
    let text = sha256sums(&files);
    std::fs::write(Path::new(out), &text).map_err(|e| format!("Cannot write {out}: {e}"))?;
    print!("{text}");
    Ok(())
}

fn latest_main(args: &[String]) -> Result<(), String> {
    let [flag, version] = args else {
        return Err("Usage: cargo xtask release-latest --version <v> < tags".to_string());
    };
    if flag != "--version" {
        return Err(format!("Unexpected argument {flag}"));
    }
    let mut tags = String::new();
    std::io::stdin()
        .read_to_string(&mut tags)
        .map_err(|e| format!("Cannot read the tags: {e}"))?;
    println!("{}", is_latest(version, &tags)?);
    Ok(())
}

fn report(result: Result<(), String>) -> bool {
    match result {
        Ok(()) => true,
        Err(e) => {
            eprintln!("{e}");
            false
        }
    }
}

pub fn sha256sums_main(args: &[String]) -> bool {
    report(sums_main(args))
}

pub fn release_latest_main(args: &[String]) -> bool {
    report(latest_main(args))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_list_only_installers_sorted() {
        let files = vec![
            ("alweice-hub-0.3.0-win-x64.exe".to_string(), b"b".to_vec()),
            ("SHA256SUMS".to_string(), b"old".to_vec()),
            ("foo.txt".to_string(), b"foo".to_vec()),
            ("alweice-hub-0.2.0-win-x64.exe".to_string(), b"a".to_vec()),
        ];
        assert_eq!(
            sha256sums(&files),
            "ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb  alweice-hub-0.2.0-win-x64.exe\n\
             3e23e8160039594a33894f6564e1b1348bbd7a0088d42c4acb73eeaed59c009d  alweice-hub-0.3.0-win-x64.exe\n"
        );
    }

    #[test]
    fn sums_of_files_in_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("alweice-hub-0.2.0-win-x64.exe"), b"a").unwrap();
        std::fs::write(dir.path().join("SHA256SUMS"), b"x").unwrap();
        std::fs::write(dir.path().join("foo.txt"), b"x").unwrap();
        let out = dir.path().join("out").with_extension("txt");
        let args = vec![
            dir.path().to_string_lossy().into_owned(),
            out.to_string_lossy().into_owned(),
        ];
        sums_main(&args).unwrap();
        assert_eq!(
            std::fs::read_to_string(&out).unwrap(),
            "ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb  alweice-hub-0.2.0-win-x64.exe\n"
        );
    }

    #[test]
    fn latest_compares_with_the_largest_published() {
        assert!(!is_latest("0.2.1", "v0.3.0\n").unwrap());
        assert!(is_latest("0.3.1", "v0.3.0\nv0.2.0\n").unwrap());
        assert!(is_latest("0.3.0", "v0.3.0\n").unwrap());
        assert!(is_latest("0.3.0", "").unwrap());
        assert!(is_latest("0.10.0", "v0.9.0\n").unwrap());
    }

    #[test]
    fn latest_ignores_other_tags() {
        assert!(is_latest("0.3.0", "v0.4.0-beta.1\nfoo\nv1.2\n0.9.0\n").unwrap());
        assert!(!is_latest("0.3.0", "v0.4.0-beta.1\nv0.4.0\n").unwrap());
    }

    #[test]
    fn latest_needs_a_plain_version() {
        assert!(is_latest("v0.3.0", "").is_err());
        assert!(is_latest("0.3.0-rc.1", "").is_err());
    }
}
