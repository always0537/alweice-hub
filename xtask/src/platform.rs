//! `check-platform`: OS-specific code must stay in `crates/hub-platform`.
//! The rules are plain per-line text matches; a false positive is fixed by rewording the line.
//! Skipped, because they do not ship: unit test files named `tests.rs` (a test may pick cases
//! per OS, for example the path spellings each OS accepts), integration tests in
//! `crates/<crate>/tests/` (tests that differ per OS live there) and build scripts
//! (`crates/<crate>/build.rs`, which read the target from `CARGO_CFG_TARGET_OS`).

use std::path::{Path, PathBuf};

use crate::repo_root;

const SCANNED_CRATES: &[&str] = &[
    "crates/hub-core",
    "crates/hub-base",
    "crates/hub-files",
    "crates/hub-folders",
    "crates/hub-agents",
    "crates/hub-plugins",
    "crates/hub-sessions",
    "crates/hub-services",
    "crates/hub-machines",
    "crates/hub-transfers",
    "crates/hub-terminals",
    "crates/hub-agent",
    "crates/hub-agent-base",
    "crates/hub-agent-claude",
    "crates/hub-agent-codex",
    "crates/hub-agent-agy",
    "crates/hub-mask",
    "crates/hub-client",
    "crates/hub-http",
    "crates/hub-ssh",
    "crates/hub-cli",
];

const OS_CHECK: &str = "OS check";
const OS_MODULE: &str = "OS module";
const OS_CRATE: &str = "OS-specific crate";
const REGISTRY_SYSTEMD: &str = "registry or systemd";

const TARGET_WORDS: &[&str] = &["target_os", "target_family", "target_env", "target_vendor"];
const OS_MODULES: &[&str] = &["consts::OS", "consts::FAMILY", "std::os;", "std::os::{"];
/// Matched as path prefixes, so `std::{os::unix::...}` and `use std::os; os::unix::...` count too.
const OS_MODULE_PATHS: &[&str] = &["os::windows", "os::unix", "os::linux", "os::fd"];
const OS_CRATES: &[&str] = &[
    "windows",
    "windows_sys",
    "windows_registry",
    "windows_result",
    "windows_core",
    "winreg",
    "winapi",
    "libc",
    "nix",
];
const OS_CRATE_NAMES: &[&str] = &[
    "windows",
    "windows-sys",
    "windows-registry",
    "windows-result",
    "windows-core",
    "winreg",
    "winapi",
    "libc",
    "nix",
];
const REGISTRY_WORDS: &[&str] = &[
    "systemctl",
    "loginctl",
    "HKEY_",
    "HKCU",
    "HKLM",
    "CurrentVersion",
    "reg.exe",
];

#[derive(Debug, PartialEq, Eq)]
pub struct Violation {
    pub path: String,
    pub line: usize,
    pub rule: &'static str,
    pub text: String,
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// `word` appears with no identifier character directly before or after it.
fn has_word(line: &str, word: &str) -> bool {
    line.match_indices(word).any(|(i, _)| {
        let before = line[..i].chars().next_back();
        let after = line[i + word.len()..].chars().next();
        !before.is_some_and(is_ident) && !after.is_some_and(is_ident)
    })
}

/// `prefix` appears with no identifier character directly before it.
fn has_path_prefix(line: &str, prefix: &str) -> bool {
    line.match_indices(prefix)
        .any(|(i, _)| !line[..i].chars().next_back().is_some_and(is_ident))
}

fn has_cfg_call(line: &str) -> bool {
    ["cfg", "cfg!", "cfg_attr"].iter().any(|name| {
        line.match_indices(name).any(|(i, _)| {
            let before = line[..i].chars().next_back();
            let rest = line[i + name.len()..].trim_start();
            !before.is_some_and(is_ident) && rest.starts_with('(')
        })
    })
}

fn rs_rule(line: &str) -> Option<&'static str> {
    if TARGET_WORDS.iter().any(|w| line.contains(w))
        || (has_cfg_call(line) && (has_word(line, "windows") || has_word(line, "unix")))
    {
        return Some(OS_CHECK);
    }
    if OS_MODULES.iter().any(|m| line.contains(m))
        || OS_MODULE_PATHS.iter().any(|p| has_path_prefix(line, p))
    {
        return Some(OS_MODULE);
    }
    if OS_CRATES
        .iter()
        .any(|c| has_path_prefix(line, &format!("{c}::")))
    {
        return Some(OS_CRATE);
    }
    if REGISTRY_WORDS.iter().any(|w| line.contains(w)) {
        return Some(REGISTRY_SYSTEMD);
    }
    None
}

/// Which kind of Cargo.toml table the current line is in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Table {
    /// `[dependencies]`, `[dev-dependencies]`, ...: one dependency per line.
    Dependencies,
    /// `[dependencies.<name>]`: the fields of one dependency.
    Dependency,
    Other,
}

fn unquote(s: &str) -> &str {
    s.trim().trim_matches('"').trim_matches('\'')
}

/// The key of a `name = ...` line, without quotes.
fn toml_key(line: &str) -> Option<&str> {
    let (key, _) = line.split_once('=')?;
    let key = unquote(key);
    Some(key.split('.').next().unwrap_or(key).trim())
}

/// A `package = "<os crate>"` field (a renamed dependency).
fn renames_os_crate(line: &str) -> bool {
    line.match_indices("package").any(|(i, _)| {
        let Some(rest) = line[i + "package".len()..].trim_start().strip_prefix('=') else {
            return false;
        };
        let rest = rest.trim_start();
        OS_CRATE_NAMES
            .iter()
            .any(|c| rest.starts_with(&format!("\"{c}\"")) || rest.starts_with(&format!("'{c}'")))
    })
}

fn toml_rule(line: &str, table: &mut Table) -> Option<&'static str> {
    let code = line.split('#').next().unwrap_or("").trim();
    if code.starts_with('[') {
        let header = code.trim_matches(['[', ']']).trim();
        let entry = header
            .rsplit_once("dependencies.")
            .map(|(_, name)| unquote(name));
        *table = if header.ends_with("dependencies") {
            Table::Dependencies
        } else if entry.is_some() {
            Table::Dependency
        } else {
            Table::Other
        };
        let os_entry = entry.is_some_and(|name| OS_CRATE_NAMES.contains(&name));
        if header.starts_with("target.") || os_entry {
            return Some(OS_CRATE);
        }
    }
    let os_dependency = match *table {
        Table::Dependencies => {
            toml_key(code).is_some_and(|k| OS_CRATE_NAMES.contains(&k)) || renames_os_crate(code)
        }
        Table::Dependency => renames_os_crate(code),
        Table::Other => false,
    };
    if os_dependency {
        return Some(OS_CRATE);
    }
    REGISTRY_WORDS
        .iter()
        .any(|w| code.contains(w))
        .then_some(REGISTRY_SYSTEMD)
}

/// Scans one file. `path` is relative to the repo root, with `/` separators.
pub fn scan(path: &str, content: &str) -> Vec<Violation> {
    let is_toml = path.ends_with("Cargo.toml");
    let mut violations = Vec::new();
    let mut table = Table::Other;
    for (index, raw) in content.lines().enumerate() {
        let line = raw.trim();
        if line.starts_with("//") {
            continue;
        }
        let rule = if is_toml {
            toml_rule(line, &mut table)
        } else {
            rs_rule(line)
        };
        if let Some(rule) = rule {
            violations.push(Violation {
                path: path.to_string(),
                line: index + 1,
                rule,
                text: line.to_string(),
            });
        }
    }
    violations
}

/// Whether `check-platform` reads this file (`path` relative to the repo, with `/`). Skipped,
/// because they do not ship: unit test files named `tests.rs`, integration tests under
/// `crates/<crate>/tests/`, and build scripts (`crates/<crate>/build.rs`, which look at the
/// target through `CARGO_CFG_TARGET_OS`).
pub fn platform_check_covers(path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').collect();
    let in_crate = parts.len() >= 3 && parts[0] == "crates";
    path.ends_with(".rs")
        && parts.last() != Some(&"tests.rs")
        && !(in_crate && parts[2] == "tests")
        && !(in_crate && parts.len() == 3 && parts[2] == "build.rs")
}

fn collect_rs(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            collect_rs(root, &path, out)?;
        } else if platform_check_covers(&relative(root, &path)) {
            out.push(path);
        }
    }
    Ok(())
}

fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

pub fn run() -> bool {
    let root = repo_root();
    let mut files = Vec::new();
    for krate in SCANNED_CRATES {
        let dir = root.join(krate);
        files.push(dir.join("Cargo.toml"));
        if let Err(e) = collect_rs(&root, &dir, &mut files) {
            eprintln!("check-platform: cannot read {}: {e}", dir.display());
            return false;
        }
    }
    files.sort();
    let mut violations = Vec::new();
    for file in &files {
        let content = match std::fs::read_to_string(file) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("check-platform: cannot read {}: {e}", file.display());
                return false;
            }
        };
        violations.extend(scan(&relative(&root, file), &content));
    }
    if violations.is_empty() {
        println!("check-platform: ok");
        return true;
    }
    for v in &violations {
        eprintln!("{}:{}: {}: {}", v.path, v.line, v.rule, v.text);
    }
    eprintln!(
        "OS-specific code belongs in crates/hub-platform ({} problems)",
        violations.len()
    );
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    const RS: &str = "crates/hub-core/src/lib.rs";
    const TOML: &str = "crates/hub-core/Cargo.toml";

    fn rule_of(path: &str, line: &str) -> Option<&'static str> {
        let found = scan(path, line);
        assert!(found.len() <= 1, "{found:?}");
        found.first().map(|v| v.rule)
    }

    #[test]
    fn os_checks_are_violations() {
        for line in [
            "#[cfg(windows)]",
            "#[cfg(not(unix))]",
            "if cfg!(windows) {",
            "#[cfg(target_os = \"linux\")]",
            "    target_os = \"linux\",",
            "#[cfg (windows)]",
        ] {
            assert_eq!(rule_of(RS, line), Some(OS_CHECK), "{line}");
        }
    }

    #[test]
    fn os_modules_are_violations() {
        for line in [
            "use std::os::windows::process::CommandExt;",
            "let os = std::env::consts::OS;",
            "use std::{fs, os::unix::fs::PermissionsExt};",
            "use std::os;",
            "use std::os::{unix, raw};",
            "    os::linux::fs::MetadataExt,",
            "use std::os::fd::AsRawFd;",
        ] {
            assert_eq!(rule_of(RS, line), Some(OS_MODULE), "{line}");
        }
    }

    #[test]
    fn os_crates_are_violations() {
        for line in [
            "let k = windows_registry::CURRENT_USER;",
            "unsafe { libc::kill(pid, 9) };",
            "let e: windows_result::Error = x;",
        ] {
            assert_eq!(rule_of(RS, line), Some(OS_CRATE), "{line}");
        }
    }

    #[test]
    fn registry_and_systemd_are_violations() {
        for line in [
            "Command::new(\"systemctl\")",
            "let key = r\"HKCU\\Software\";",
        ] {
            assert_eq!(rule_of(RS, line), Some(REGISTRY_SYSTEMD), "{line}");
        }
    }

    #[test]
    fn cargo_toml_os_crates_are_violations() {
        let toml = "[package]\nname = \"x\"\n\n[dependencies]\nlibc = \"0.2\"\nwindows-sys = { version = \"0.59\" }\nserde = \"1\"\n\n[target.'cfg(windows)'.dependencies]\n";
        let found = scan(TOML, toml);
        let lines: Vec<usize> = found.iter().map(|v| v.line).collect();
        assert_eq!(lines, vec![5, 6, 9]);
        assert!(found.iter().all(|v| v.rule == OS_CRATE));
    }

    #[test]
    fn cargo_toml_dependency_subtable_is_a_violation() {
        let toml = "[dependencies.nix]\nversion = \"0.29\"\n";
        assert_eq!(scan(TOML, toml).len(), 1);
    }

    #[test]
    fn cargo_toml_renamed_os_crate_is_a_violation() {
        let inline = "[dependencies]\nsys = { package = \"libc\", version = \"0.2\" }\n";
        assert_eq!(scan(TOML, inline).len(), 1);
        let table = "[dependencies.sys]\npackage = \"nix\"\nversion = \"0.29\"\n";
        let found = scan(TOML, table);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].line, 2);
    }

    #[test]
    fn cargo_toml_header_with_comment() {
        let toml = "[dependencies] # OS stuff\nlibc = \"0.2\"\n";
        assert_eq!(scan(TOML, toml).len(), 1);
    }

    #[test]
    fn package_fields_are_not_dependencies() {
        let toml = "[package]\nname = \"libc\"\n";
        assert!(scan(TOML, toml).is_empty());
    }

    #[test]
    fn ordinary_lines_pass() {
        for line in [
            "#[cfg(test)]",
            "#[cfg(feature = \"test-hooks\")]",
            "// we use systemctl here",
            "/// calls libc::kill",
            "let windows_open = true;",
            "hub_platform::Platform::native()",
            "let my_libc::x = 1;",
        ] {
            assert_eq!(rule_of(RS, line), None, "{line}");
        }
    }

    #[test]
    fn windows_subsystem_attribute_is_a_violation() {
        assert_eq!(
            rule_of(
                "crates/hub-cli/src/main.rs",
                r#"#![cfg_attr(windows, windows_subsystem = "windows")]"#
            ),
            Some(OS_CHECK)
        );
    }

    #[test]
    fn reports_line_numbers_and_text() {
        let found = scan(RS, "fn a() {}\n  #[cfg(windows)]  \n");
        assert_eq!(
            found,
            vec![Violation {
                path: RS.to_string(),
                line: 2,
                rule: OS_CHECK,
                text: "#[cfg(windows)]".to_string(),
            }]
        );
    }

    #[test]
    fn what_the_platform_check_reads() {
        for path in [
            "crates/hub-cli/src/main.rs",
            "crates/hub-cli/src/manage.rs",
            "crates/hub-core/src/startup.rs",
            "crates/hub-core/src/web/tests/helpers.rs",
        ] {
            assert!(platform_check_covers(path), "{path}");
        }
        for path in [
            "crates/hub-cli/src/manage/tests.rs",
            "crates/hub-cli/tests/manage.rs",
            "crates/hub-cli/tests/common/mod.rs",
            "crates/hub-cli/build.rs",
            "crates/hub-cli/windows/alweice-hub.manifest",
        ] {
            assert!(!platform_check_covers(path), "{path}");
        }
    }
}
