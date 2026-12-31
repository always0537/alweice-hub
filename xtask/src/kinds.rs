use std::path::{Path, PathBuf};

use crate::changes::Workspace;
use crate::repo_root;

const AGENT_CRATE: &str = "hub-agent-";
const SHARED_BY_KINDS: &str = "base";

fn kind_names(workspace: &Workspace) -> Result<Vec<String>, String> {
    let names: Vec<String> = workspace
        .names()
        .filter_map(|name| name.strip_prefix(AGENT_CRATE))
        .filter(|name| *name != SHARED_BY_KINDS)
        .map(String::from)
        .collect();
    if names.is_empty() {
        return Err(format!("no crate is named {AGENT_CRATE}<kind>"));
    }
    Ok(names)
}

fn host_names() -> Vec<String> {
    let hosts = hub_pulls::hosts::ALL.iter();
    hosts.map(|host| host.id().to_string()).collect()
}

const QUOTES: &[char] = &['"', '\'', '`'];

#[derive(Debug, PartialEq, Eq)]
pub struct Found {
    pub path: String,
    pub line: usize,
    pub text: String,
}

fn literals_of(names: &[String], path: &str, content: &str) -> Vec<Found> {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoreUse {
    Any,
    Only(&'static [&'static str]),
}

pub const CORE_ALLOWED: &[(&str, CoreUse)] = &[
    ("crates/hub-cli/src/serve.rs", CoreUse::Any),
    ("crates/hub-cli/src/password.rs", CoreUse::Any),
    (
        "crates/hub-cli/src/config.rs",
        CoreUse::Only(&["hub_core::config"]),
    ),
    (
        "crates/hub-cli/src/install.rs",
        CoreUse::Only(&["hub_core::config"]),
    ),
    (
        "crates/hub-cli/src/uninstall.rs",
        CoreUse::Only(&["hub_core::config"]),
    ),
];

pub fn core_use(path: &str) -> CoreUse {
    CORE_ALLOWED
        .iter()
        .find(|(p, _)| *p == path)
        .map_or(CoreUse::Only(&[]), |(_, allowed)| *allowed)
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn only_allowed_paths(line: &str, prefixes: &[&str]) -> bool {
    line.match_indices("hub_core").all(|(i, _)| {
        let rest = &line[i..];
        prefixes.iter().any(|prefix| {
            rest.starts_with(prefix) && !rest[prefix.len()..].chars().next().is_some_and(is_ident)
        })
    })
}

pub fn core_uses(path: &str, content: &str) -> Vec<Found> {
    let prefixes = match core_use(path) {
        CoreUse::Any => return Vec::new(),
        CoreUse::Only(prefixes) => prefixes,
    };
    content
        .lines()
        .enumerate()
        .filter(|(_, line)| line.contains("hub_core") && !only_allowed_paths(line, prefixes))
        .map(|(index, line)| Found {
            path: path.to_string(),
            line: index + 1,
            text: match prefixes {
                [] => format!("{} (no hub_core here)", line.trim()),
                _ => format!("{} (allowed here: {})", line.trim(), prefixes.join(", ")),
            },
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

const KINDS_ALLOWED: &[&str] = &[
    "crates/hub-agent/src/adapters/",
    "crates/hub-agent-base/src/adapters/",
    "crates/hub-agent-claude/src/",
    "crates/hub-agent-codex/src/",
    "crates/hub-agent-agy/src/",
];

const MARKETPLACE_FORMAT_WITH_A_SOURCE_CALLED_GITHUB: &str = "crates/hub-plugins/src/market.rs";

const HOSTS_ALLOWED: &[&str] = &[
    "crates/hub-pulls/src/hosts/",
    "crates/hub-services/src/service.rs",
    MARKETPLACE_FORMAT_WITH_A_SOURCE_CALLED_GITHUB,
];

pub fn name_check_covers(allowed: &[&str], path: &str) -> bool {
    let name = file_name(path);
    if path.starts_with("crates/") {
        let in_src = path.split('/').nth(2) == Some("src");
        in_src
            && path.ends_with(".rs")
            && name != "tests.rs"
            && !allowed.iter().any(|folder| path.starts_with(folder))
    } else if path.starts_with("web/src/") {
        (path.ends_with(".ts") || path.ends_with(".vue")) && !path.ends_with(".test.ts")
    } else {
        false
    }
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
    let names = match Workspace::read(&root).and_then(|workspace| kind_names(&workspace)) {
        Ok(names) => names,
        Err(e) => {
            eprintln!("check-kinds: {e}");
            return false;
        }
    };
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
    let all = match files(&root, &dirs) {
        Ok(all) => all,
        Err(e) => {
            eprintln!("check-kinds: cannot read {e}");
            return false;
        }
    };
    let check = |what: &str, names: &[String], allowed: &[&str]| {
        let covered = all.iter().filter(|p| name_check_covers(allowed, p));
        let covered: Vec<String> = covered.cloned().collect();
        let advice = format!("only {} may name {what}", allowed.join(", "));
        match scan(&root, &covered, |path, content| {
            literals_of(names, path, content)
        }) {
            Ok(found) => report(&format!("check-kinds, {what}"), &found, &advice),
            Err(e) => {
                eprintln!("check-kinds: cannot read {e}");
                false
            }
        }
    };
    let kinds = check("an agent kind", &names, KINDS_ALLOWED);
    check("a git host", &host_names(), HOSTS_ALLOWED) && kinds
}

pub fn run_cli_core() -> bool {
    let root = repo_root();
    let result = files(&root, &[root.join("crates/hub-cli/src")])
        .and_then(|all| scan(&root, &all, core_uses));
    match result {
        Ok(found) => report(
            "check-cli-core",
            &found,
            "the CLI talks to the core through hub_client; only serve.rs and password.rs may use hub_core, and config.rs, install.rs and uninstall.rs only hub_core::config",
        ),
        Err(e) => {
            eprintln!("check-cli-core: cannot read {e}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn workspace_of(crates: &[&str]) -> Workspace {
        let id = |name: &str| format!("path+file:///repo/crates/{name}#1.0.0");
        let packages: Vec<_> = crates
            .iter()
            .map(|name| {
                let manifest = format!("/repo/crates/{name}/Cargo.toml");
                json!({"id": id(name), "name": name, "manifest_path": manifest, "dependencies": []})
            })
            .collect();
        let members: Vec<_> = crates.iter().map(|name| id(name)).collect();
        let metadata = json!({"packages": packages, "workspace_members": members});
        Workspace::parse(&metadata.to_string(), "/repo").unwrap()
    }

    fn kind_check_covers(path: &str) -> bool {
        name_check_covers(KINDS_ALLOWED, path)
    }

    fn kind_literals(path: &str, content: &str) -> Vec<Found> {
        literals_of(&["claude", "agy"].map(String::from), path, content)
    }

    #[test]
    fn the_kinds_are_the_agent_crates_but_the_base() {
        let workspace = workspace_of(&[
            "hub-agent",
            "hub-agent-base",
            "hub-agent-claude",
            "hub-agent-codex",
            "hub-agents",
        ]);
        assert_eq!(kind_names(&workspace).unwrap(), ["claude", "codex"]);
    }

    #[test]
    fn no_kinds_at_all_is_a_problem() {
        let problem = kind_names(&workspace_of(&["hub-agent", "hub-agent-base"]));
        assert_eq!(problem.unwrap_err(), "no crate is named hub-agent-<kind>");
    }

    #[test]
    fn a_git_host_is_named_only_by_itself() {
        let found = |path: &str, line: &str| {
            name_check_covers(HOSTS_ALLOWED, path)
                && !literals_of(&host_names(), path, line).is_empty()
        };
        for (path, line, is_found) in [
            (
                "crates/hub-pulls/src/pulls.rs",
                r#"if id == "bitbucket" {"#,
                true,
            ),
            (
                "crates/hub-pulls/src/board.rs",
                r#"if id == "github" {"#,
                true,
            ),
            (
                "crates/hub-plugins/src/market.rs",
                r#""github" => read(source),"#,
                false,
            ),
            (
                "crates/hub-services/src/client.rs",
                r#"if id == "bitbucket" {"#,
                true,
            ),
            (
                "web/src/PullList.vue",
                "v-if=\"pull.host === 'bitbucket'\"",
                true,
            ),
            (
                "crates/hub-pulls/src/hosts/bitbucket/mod.rs",
                r#""bitbucket""#,
                false,
            ),
            (
                "crates/hub-services/src/service.rs",
                r#""bitbucket""#,
                false,
            ),
            (
                "crates/hub-pulls/src/board/tests.rs",
                r#""bitbucket""#,
                false,
            ),
            ("crates/hub-pulls/tests/api.rs", r#""bitbucket""#, false),
            ("web/tests/pulls.test.ts", "'bitbucket'", false),
            (
                "web/src/texts.ts",
                "'Your Bitbucket sign-in has ended.'",
                false,
            ),
        ] {
            assert_eq!(found(path, line), is_found, "{path}: {line}");
        }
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
    fn what_the_kind_check_reads_after_the_split() {
        for (path, covered) in [
            ("crates/hub-agent-claude/src/lib.rs", false),
            ("crates/hub-agent-codex/src/live.rs", false),
            ("crates/hub-agent-agy/src/mod.rs", false),
            ("crates/hub-agent-base/src/adapters/testing.rs", false),
            ("crates/hub-agent-base/src/lib.rs", true),
            ("crates/hub-agent-base/src/session/mod.rs", true),
            ("crates/hub-mask/src/lib.rs", true),
        ] {
            assert_eq!(kind_check_covers(path), covered, "{path}");
        }
    }

    #[test]
    fn core_uses_outside_serve_and_password_are_found() {
        assert_eq!(core_use("crates/hub-cli/src/serve.rs"), CoreUse::Any);
        assert_eq!(core_use("crates/hub-cli/src/password.rs"), CoreUse::Any);
        assert_eq!(core_use("crates/hub-cli/src/agent.rs"), CoreUse::Only(&[]));
        let found = core_uses(
            "crates/hub-cli/src/agent.rs",
            "use hub_client;\nuse hub_core::store;\n",
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].line, 2);
        assert!(core_uses("crates/hub-cli/src/serve.rs", "use hub_core::store;\n").is_empty());
    }

    #[test]
    fn config_rs_may_use_only_hub_core_config() {
        let path = "crates/hub-cli/src/config.rs";
        let ok = "pub use hub_core::config::Config;\nuse hub_core::config::{self as c, Key};\n\
                  // reads `hub_core::config`\n";
        assert!(core_uses(path, ok).is_empty());
        let bad = "use hub_core::store;\nuse hub_core::configure;\nuse hub_core::{config};\n\
                   use hub_core::config; use hub_core::auth;\n";
        let found = core_uses(path, bad);
        assert_eq!(
            found.iter().map(|f| f.line).collect::<Vec<_>>(),
            vec![1, 2, 3, 4]
        );
        assert_eq!(
            found[0].text,
            "use hub_core::store; (allowed here: hub_core::config)"
        );
        assert_eq!(
            core_uses("crates/hub-cli/src/manage.rs", "use hub_core::config;\n").len(),
            1
        );
    }
}
