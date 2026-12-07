//! Two source checks `cargo xtask ci` runs:
//!
//! - `check-kinds`: outside the adapters, no code branches on an agent kind. Any string literal
//!   that is exactly a kind name (the names come from `hub_agent::adapters::ALL`) (`"claude"`, `'agy'`, `` `Claude` ``, ...) is reported. Scanned:
//!   `crates/*/src/**/*.rs` except `crates/hub-agent/src/adapters/` and files named `tests.rs`,
//!   and `web/src/**/*.{ts,vue}` except `*.test.ts`. A sentence that mentions a product
//!   ("Install Claude Code ...") is not a literal equal to a kind name, so it passes.
//! - `check-cli-core`: in `crates/hub-cli/src`, only `serve.rs` and `password.rs` may use
//!   `hub_core`; every other command goes through `hub_client`.

use std::path::{Path, PathBuf};

use crate::repo_root;

/// Every kind name the adapters register, from the adapters themselves.
pub fn kind_names() -> Vec<&'static str> {
    hub_agent::adapters::ALL.iter().map(|k| k.kind()).collect()
}

const QUOTES: &[char] = &['"', '\'', '`'];

#[derive(Debug, PartialEq, Eq)]
pub struct Found {
    pub path: String,
    pub line: usize,
    pub text: String,
}

/// Lines of `content` holding a string literal that is exactly a kind name, ignoring case.
pub fn kind_literals(path: &str, content: &str) -> Vec<Found> {
    let names = kind_names();
    let mut found = Vec::new();
    for (index, line) in content.lines().enumerate() {
        let lower = line.to_lowercase();
        let hit = names.iter().any(|name| {
            QUOTES
                .iter()
                .any(|q| lower.contains(&format!("{q}{name}{q}")))
        });
        if hit {
            found.push(Found {
                path: path.to_string(),
                line: index + 1,
                text: line.trim().to_string(),
            });
        }
    }
    found
}

/// Lines of `content` that name `hub_core`.
pub fn core_uses(path: &str, content: &str) -> Vec<Found> {
    content
        .lines()
        .enumerate()
        .filter(|(_, line)| line.contains("hub_core"))
        .map(|(index, line)| Found {
            path: path.to_string(),
            line: index + 1,
            text: line.trim().to_string(),
        })
        .collect()
}

fn collect(
    dir: &Path,
    keep: &dyn Fn(&Path) -> bool,
    out: &mut Vec<PathBuf>,
) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            collect(&path, keep, out)?;
        } else if keep(&path) {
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

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Whether the kind check reads this file (`path` relative to the repo, with `/`).
pub fn kind_check_covers(path: &str) -> bool {
    let name = file_name(path);
    if path.starts_with("crates/") {
        let in_src = path.split('/').nth(2) == Some("src");
        in_src
            && path.ends_with(".rs")
            && name != "tests.rs"
            && !path.starts_with("crates/hub-agent/src/adapters/")
    } else if path.starts_with("web/src/") {
        (path.ends_with(".ts") || path.ends_with(".vue")) && !path.ends_with(".test.ts")
    } else {
        false
    }
}

/// Whether this `crates/hub-cli/src` file may use `hub_core`.
pub fn may_use_core(path: &str) -> bool {
    matches!(
        path,
        "crates/hub-cli/src/serve.rs" | "crates/hub-cli/src/password.rs"
    )
}

fn files(root: &Path, dirs: &[PathBuf]) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for dir in dirs {
        collect(dir, &|_| true, &mut out).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let mut rel: Vec<String> = out.iter().map(|p| relative(root, p)).collect();
    rel.sort();
    Ok(rel)
}

fn report(what: &str, found: &[Found], advice: &str) -> bool {
    if found.is_empty() {
        println!("{what}: ok");
        return true;
    }
    for f in found {
        eprintln!("{}:{}: {}", f.path, f.line, f.text);
    }
    eprintln!("{what}: {advice} ({} problems)", found.len());
    false
}

fn scan(
    root: &Path,
    paths: &[String],
    check: impl Fn(&str, &str) -> Vec<Found>,
) -> Result<Vec<Found>, String> {
    let mut found = Vec::new();
    for path in paths {
        let content =
            std::fs::read_to_string(root.join(path)).map_err(|e| format!("{path}: {e}"))?;
        found.extend(check(path, &content));
    }
    Ok(found)
}

pub fn run_kinds() -> bool {
    let root = repo_root();
    let crates = match std::fs::read_dir(root.join("crates")) {
        Ok(entries) => entries
            .filter_map(Result::ok)
            .map(|e| e.path().join("src"))
            .filter(|p| p.is_dir())
            .collect::<Vec<_>>(),
        Err(e) => {
            eprintln!("check-kinds: cannot read crates/: {e}");
            return false;
        }
    };
    let mut dirs = crates;
    dirs.push(root.join("web").join("src"));
    let result = files(&root, &dirs).and_then(|all| {
        let covered: Vec<String> = all.into_iter().filter(|p| kind_check_covers(p)).collect();
        scan(&root, &covered, kind_literals)
    });
    match result {
        Ok(found) => report(
            "check-kinds",
            &found,
            "only crates/hub-agent/src/adapters/ may name an agent kind",
        ),
        Err(e) => {
            eprintln!("check-kinds: cannot read {e}");
            false
        }
    }
}

pub fn run_cli_core() -> bool {
    let root = repo_root();
    let result = files(&root, &[root.join("crates/hub-cli/src")]).and_then(|all| {
        let checked: Vec<String> = all.into_iter().filter(|p| !may_use_core(p)).collect();
        scan(&root, &checked, core_uses)
    });
    match result {
        Ok(found) => report(
            "check-cli-core",
            &found,
            "the CLI talks to the core through hub_client; only serve.rs and password.rs may use hub_core",
        ),
        Err(e) => {
            eprintln!("check-cli-core: cannot read {e}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_names_come_from_the_adapters() {
        assert_eq!(kind_names(), ["claude", "agy"]);
    }

    #[test]
    fn exact_kind_literals_are_found() {
        for line in [
            r#"if (kind === "claude") {"#,
            "if (kind === 'claude') {",
            "const k = `agy`",
            r#"match kind { "Claude" => 1, _ => 2 }"#,
            r#"if k == "AGY" {"#,
        ] {
            assert_eq!(kind_literals("x.ts", line).len(), 1, "{line}");
        }
    }

    #[test]
    fn mentions_in_sentences_pass() {
        for line in [
            "noCliFound: 'No supported CLI found. Install Claude Code or Antigravity CLI, then scan again.',",
            r#"let hint = "Run claude in a terminal";"#,
            "// the claude adapter",
            r#"let k = "claude-code";"#,
            r#"let k = "agy2";"#,
        ] {
            assert!(kind_literals("x.ts", line).is_empty(), "{line}");
        }
    }

    #[test]
    fn reports_where() {
        let found = kind_literals("web/src/a.ts", "ok\n  if (k === \"agy\") {}\n");
        assert_eq!(
            found,
            vec![Found {
                path: "web/src/a.ts".into(),
                line: 2,
                text: "if (k === \"agy\") {}".into(),
            }]
        );
    }

    #[test]
    fn what_the_kind_check_reads() {
        for (path, covered) in [
            ("crates/hub-core/src/agents.rs", true),
            ("crates/hub-cli/src/agent.rs", true),
            ("crates/hub-agent/src/lib.rs", true),
            ("crates/hub-agent/src/adapters/claude.rs", false),
            ("crates/hub-agent/src/adapters/mod.rs", false),
            ("crates/hub-agent/src/tests.rs", false),
            ("crates/hub-cli/src/agent/tests.rs", false),
            ("crates/hub-core/tests/agents.rs", false),
            ("crates/hub-core/migrations/0002_agents.sql", false),
            ("web/src/views/AgentsView.vue", true),
            ("web/src/api.ts", true),
            ("web/src/api.test.ts", false),
            ("web/e2e/agents.spec.ts", false),
            ("web/tests/app.test.ts", false),
            ("xtask/src/main.rs", false),
        ] {
            assert_eq!(kind_check_covers(path), covered, "{path}");
        }
    }

    #[test]
    fn core_uses_outside_serve_and_password_are_found() {
        assert!(may_use_core("crates/hub-cli/src/serve.rs"));
        assert!(may_use_core("crates/hub-cli/src/password.rs"));
        assert!(!may_use_core("crates/hub-cli/src/agent.rs"));
        let found = core_uses(
            "crates/hub-cli/src/agent.rs",
            "use hub_client;\nuse hub_core::store;\n",
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].line, 2);
    }
}
