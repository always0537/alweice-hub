//! Release version numbers: `<major>.<minor>.<patch>`, digits only, never a leading `v`; and
//! `cargo xtask check-versions` (the Cargo workspace and `web/package.json` agree).

use std::path::Path;

use crate::repo_root;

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

/// The version of a `v<x>.<y>.<z>` tag.
pub fn from_tag(tag: &str) -> Option<(u64, u64, u64)> {
    parse(tag.strip_prefix('v')?)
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

/// `version = "..."` in the `[workspace.package]` table of a workspace `Cargo.toml`.
pub fn workspace_version(cargo_toml: &str) -> Option<String> {
    let mut in_table = false;
    for line in cargo_toml.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.starts_with('[') {
            in_table = line == "[workspace.package]";
            continue;
        }
        if !in_table {
            continue;
        }
        if let Some((key, value)) = line.split_once('=')
            && key.trim() == "version"
        {
            return Some(value.trim().trim_matches('"').to_string());
        }
    }
    None
}

/// `"version"` of a `package.json`.
pub fn package_version(package_json: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(package_json).ok()?;
    value["version"].as_str().map(str::to_string)
}

/// The version the Cargo workspace and `web/package.json` under `root` both have.
pub fn check_versions(root: &Path) -> Result<String, String> {
    let read = |path: &Path| {
        std::fs::read_to_string(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))
    };
    let cargo = workspace_version(&read(&root.join("Cargo.toml"))?)
        .ok_or("Cargo.toml has no [workspace.package] version")?;
    let web = package_version(&read(&root.join("web").join("package.json"))?)
        .ok_or("web/package.json has no version")?;
    if parse(&cargo).is_none() {
        return Err(format!(
            "The workspace version {cargo} is not <major>.<minor>.<patch>"
        ));
    }
    if cargo != web {
        return Err(format!(
            "Versions differ: Cargo workspace {cargo}, web/package.json {web}"
        ));
    }
    Ok(cargo)
}

pub fn run_check_versions() -> bool {
    match check_versions(&repo_root()) {
        Ok(v) => {
            println!("Versions match: {v}");
            true
        }
        Err(e) => {
            eprintln!("check-versions: {e}");
            false
        }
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
        assert_eq!(from_tag("v0.3.1"), Some((0, 3, 1)));
        assert_eq!(from_tag("0.3.1"), None);
        assert!(check_arg("0.3.1").is_ok());
        assert!(check_arg("v0.3.1").unwrap_err().contains("without the v"));
    }

    #[test]
    fn reads_the_workspace_version() {
        let toml = "[workspace]\nmembers = []\n\n[workspace.package]\nedition = \"2024\"\nversion = \"0.3.0\" # x\n\n[workspace.dependencies]\nversion = \"9\"\n";
        assert_eq!(workspace_version(toml).as_deref(), Some("0.3.0"));
        assert_eq!(workspace_version("[package]\nversion = \"1.0.0\"\n"), None);
    }

    /// A copy of the two files in a temporary folder: equal passes, a changed
    /// `web/package.json` fails.
    #[test]
    fn check_versions_on_a_copy() {
        let root = repo_root();
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("web")).unwrap();
        std::fs::copy(root.join("Cargo.toml"), dir.path().join("Cargo.toml")).unwrap();
        let package = std::fs::read_to_string(root.join("web").join("package.json")).unwrap();
        let package_path = dir.path().join("web").join("package.json");
        std::fs::write(&package_path, &package).unwrap();
        let version = check_versions(dir.path()).unwrap();
        assert_eq!(check_versions(&root).unwrap(), version);

        let mut value: serde_json::Value = serde_json::from_str(&package).unwrap();
        value["version"] = serde_json::Value::String("9.9.9".to_string());
        std::fs::write(&package_path, value.to_string()).unwrap();
        let err = check_versions(dir.path()).unwrap_err();
        assert!(err.contains("Versions differ"), "{err}");
        assert!(err.contains("9.9.9"), "{err}");
    }
}
