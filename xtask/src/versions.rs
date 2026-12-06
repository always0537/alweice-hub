use std::path::Path;
use std::process::Command;

use crate::repo_root;

/// Checks a list of (place, version) pairs. `Ok` carries the shared version, `Err` the message.
pub fn check(entries: &[(String, String)], tag: Option<&str>) -> Result<String, String> {
    let Some((_, first)) = entries.first() else {
        return Err("No versions found.".to_string());
    };
    if entries.iter().any(|(_, v)| v != first) {
        let mut msg = String::from("Versions differ:");
        for (place, v) in entries {
            msg.push_str(&format!("\n  {place}: {v}"));
        }
        return Err(msg);
    }
    let Some(parsed) = parse_semver(first) else {
        return Err(format!("Version {first} is not major.minor.patch."));
    };
    if parsed <= (0, 1, 0) {
        return Err(format!("Version {first} must be greater than 0.1.0."));
    }
    if let Some(tag) = tag
        && tag != format!("v{first}")
    {
        return Err(format!("Tag {tag} does not match version {first}."));
    }
    Ok(first.clone())
}

fn parse_semver(v: &str) -> Option<(u64, u64, u64)> {
    let mut parts = v.split('.');
    let mut next = || -> Option<u64> {
        let p = parts.next()?;
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        p.parse().ok()
    };
    let parsed = (next()?, next()?, next()?);
    if parts.next().is_some() {
        return None;
    }
    Some(parsed)
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))
}

fn json_version(root: &Path, rel: &str) -> Result<(String, String), String> {
    let text = read(&root.join(rel))?;
    let value: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("Cannot parse {rel}: {e}"))?;
    let v = value["version"]
        .as_str()
        .ok_or_else(|| format!("{rel} has no version"))?;
    Ok((rel.to_string(), v.to_string()))
}

/// `[workspace.package] version` from the root `Cargo.toml`.
pub fn workspace_version(root: &Path) -> Result<String, String> {
    let cargo_toml: toml::Table = read(&root.join("Cargo.toml"))?
        .parse()
        .map_err(|e| format!("Cannot parse Cargo.toml: {e}"))?;
    let workspace = cargo_toml
        .get("workspace")
        .and_then(|w| w.get("package"))
        .and_then(|p| p.get("version"))
        .and_then(|v| v.as_str())
        .ok_or("Cargo.toml has no [workspace.package] version")?;
    Ok(workspace.to_string())
}

fn collect(root: &Path) -> Result<Vec<(String, String)>, String> {
    let mut entries = vec![("Cargo.toml".to_string(), workspace_version(root)?)];

    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let out = Command::new(cargo)
        .args(["metadata", "--no-deps", "--format-version", "1"])
        .current_dir(root)
        .output()
        .map_err(|e| format!("Cannot run cargo metadata: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let metadata: serde_json::Value = serde_json::from_slice(&out.stdout)
        .map_err(|e| format!("Cannot parse cargo metadata: {e}"))?;
    let mut crates: Vec<(String, String)> = metadata["packages"]
        .as_array()
        .ok_or("cargo metadata has no packages")?
        .iter()
        .filter_map(|p| {
            Some((
                format!("crate {}", p["name"].as_str()?),
                p["version"].as_str()?.to_string(),
            ))
        })
        .collect();
    crates.sort();
    entries.extend(crates);

    for rel in [
        "npm/package.json",
        "desktop/src-tauri/tauri.conf.json",
        "desktop/ui/package.json",
    ] {
        entries.push(json_version(root, rel)?);
    }
    Ok(entries)
}

pub fn run(tag: Option<&str>) -> bool {
    let result = collect(&repo_root()).and_then(|entries| check(&entries, tag));
    match result {
        Ok(v) => {
            println!("Versions match: {v}");
            true
        }
        Err(msg) => {
            eprintln!("{msg}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(versions: &[&str]) -> Vec<(String, String)> {
        let names = [
            "Cargo.toml",
            "crate hub-core",
            "npm/package.json",
            "desktop/src-tauri/tauri.conf.json",
            "desktop/ui/package.json",
        ];
        names
            .iter()
            .zip(versions)
            .map(|(n, v)| (n.to_string(), v.to_string()))
            .collect()
    }

    fn all(v: &str) -> Vec<(String, String)> {
        places(&[v; 5])
    }

    #[test]
    fn all_same_passes() {
        assert_eq!(check(&all("0.2.0"), None), Ok("0.2.0".to_string()));
    }

    #[test]
    fn one_different_fails_and_names_it() {
        let entries = places(&["0.2.0", "0.2.0", "0.2.1", "0.2.0", "0.2.0"]);
        let err = check(&entries, None).unwrap_err();
        assert!(err.starts_with("Versions differ:"));
        assert!(err.contains("  npm/package.json: 0.2.1"));
        assert!(err.contains("  Cargo.toml: 0.2.0"));
    }

    #[test]
    fn equal_to_minimum_fails() {
        assert_eq!(
            check(&all("0.1.0"), None),
            Err("Version 0.1.0 must be greater than 0.1.0.".to_string())
        );
    }

    #[test]
    fn below_minimum_fails() {
        assert_eq!(
            check(&all("0.0.9"), None),
            Err("Version 0.0.9 must be greater than 0.1.0.".to_string())
        );
    }

    #[test]
    fn compares_numbers_not_strings() {
        assert!(check(&all("0.10.0"), None).is_ok());
    }

    #[test]
    fn two_parts_is_bad_format() {
        assert_eq!(
            check(&all("0.2"), None),
            Err("Version 0.2 is not major.minor.patch.".to_string())
        );
    }

    #[test]
    fn prerelease_is_bad_format() {
        assert!(check(&all("0.2.0-beta"), None).is_err());
    }

    #[test]
    fn matching_tag_passes() {
        assert!(check(&all("0.2.0"), Some("v0.2.0")).is_ok());
    }

    #[test]
    fn other_tag_fails() {
        assert_eq!(
            check(&all("0.2.0"), Some("v0.2.1")),
            Err("Tag v0.2.1 does not match version 0.2.0.".to_string())
        );
    }

    #[test]
    fn tag_without_v_fails() {
        assert!(check(&all("0.2.0"), Some("0.2.0")).is_err());
    }
}
