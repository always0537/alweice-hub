//! Folder and name rules, status order, candidates and scanning, on temporary home folders and a
//! PATH made of temporary folders.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use hub_platform::testing::write_fake_cli;

use crate::*;

fn claude() -> &'static dyn AgentKind {
    adapters::find("claude").unwrap()
}

fn agy() -> &'static dyn AgentKind {
    adapters::find("agy").unwrap()
}

fn resolve(kind: &dyn AgentKind, home: &Path, raw: &str) -> Result<Option<PathBuf>, AgentError> {
    resolve_dir(kind, home, Some(raw))
}

#[test]
fn no_folder_is_the_default() {
    assert_eq!(resolve_dir(claude(), Path::new("/h"), None), Ok(None));
    assert_eq!(resolve_dir(agy(), Path::new("/h"), None), Ok(None));
}

#[test]
fn home_shorthand_for_the_default_folder_is_the_default() {
    let home = tempfile::tempdir().unwrap();
    assert_eq!(resolve(claude(), home.path(), "~/.claude"), Ok(None));
    assert_eq!(resolve(claude(), home.path(), "~/.claude/"), Ok(None));
    assert_eq!(resolve(agy(), home.path(), "~/.gemini"), Ok(None));
}

#[test]
fn other_folders_are_kept_normalized() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    assert_eq!(
        resolve(claude(), h, "~/.claude-person/"),
        Ok(Some(h.join(".claude-person")))
    );
    assert_eq!(resolve(claude(), h, "~/a/../b"), Ok(Some(h.join("b"))));
    assert_eq!(
        resolve(claude(), h, "~/a/./b"),
        Ok(Some(h.join("a").join("b")))
    );
}

#[test]
fn relative_folders_are_refused() {
    let home = tempfile::tempdir().unwrap();
    for raw in ["a/../b", "foo", "./x", "", "~user", "~user/x"] {
        assert_eq!(
            resolve(claude(), home.path(), raw),
            Err(AgentError::DirNotAbsolute),
            "{raw}"
        );
        // Checked before whether the kind takes a folder at all.
        assert_eq!(
            resolve(agy(), home.path(), raw),
            Err(AgentError::DirNotAbsolute),
            "{raw}"
        );
    }
}

#[test]
fn agy_takes_only_its_default_folder() {
    let home = tempfile::tempdir().unwrap();
    assert_eq!(
        resolve(agy(), home.path(), "~/.gemini-other"),
        Err(AgentError::DirNotSupported("Antigravity CLI".into()))
    );
    assert_eq!(
        AgentError::DirNotSupported("Antigravity CLI".into()).to_string(),
        "Antigravity CLI only supports its default folder."
    );
}

#[cfg(windows)]
#[test]
fn windows_spellings_of_the_default_folder() {
    let home = Path::new(r"C:\Users\x");
    assert_eq!(resolve(claude(), home, r"C:\Users\x\.claude\"), Ok(None));
    assert_eq!(resolve(claude(), home, "C:/USERS/x/.claude"), Ok(None));
    assert_eq!(resolve(claude(), home, r"c:\users\X\.\.CLAUDE"), Ok(None));
    assert_eq!(
        resolve(claude(), home, "C:/Users/x/.claude-Person/"),
        Ok(Some(PathBuf::from(r"C:\Users\x\.claude-Person")))
    );
    for raw in [r"\foo", "C:foo"] {
        assert_eq!(
            resolve(claude(), home, raw),
            Err(AgentError::DirNotAbsolute),
            "{raw}"
        );
    }
    assert_eq!(
        dir_key(Some(Path::new(r"C:\Users\X\.Claude-P"))),
        r"c:\users\x\.claude-p"
    );
}

#[cfg(unix)]
#[test]
fn linux_spellings_of_the_default_folder() {
    let home = Path::new("/home/x");
    assert_eq!(resolve(claude(), home, "/home/x/.claude/"), Ok(None));
    assert_eq!(resolve(claude(), home, "/home/x/./.claude"), Ok(None));
    assert_eq!(resolve(claude(), home, "/home/y/../x/.claude"), Ok(None));
    assert_eq!(
        resolve(claude(), home, "/home/X/.claude"),
        Ok(Some(PathBuf::from("/home/X/.claude")))
    );
    assert_eq!(
        dir_key(Some(Path::new("/home/X/.Claude"))),
        "/home/X/.Claude"
    );
}

#[test]
fn the_default_folder_has_an_empty_key() {
    assert_eq!(dir_key(None), "");
}

#[test]
fn names() {
    assert_eq!(clean_name(""), Err(AgentError::InvalidName));
    assert_eq!(clean_name("   \t "), Err(AgentError::InvalidName));
    assert_eq!(clean_name(&"a".repeat(41)), Err(AgentError::InvalidName));
    assert_eq!(clean_name(&"a".repeat(40)), Ok("a".repeat(40)));
    assert_eq!(clean_name(&"名".repeat(40)), Ok("名".repeat(40)));
    assert_eq!(
        clean_name(&format!("  {}  ", "a".repeat(40))),
        Ok("a".repeat(40))
    );
    assert_eq!(clean_name("  my work  "), Ok("my work".into()));
    assert_eq!(name_key("Work"), name_key("work"));
    assert_eq!(name_key("ÄRGER"), name_key("ärger"));
    assert_ne!(name_key("work"), name_key("work 2"));
    assert_eq!(
        AgentError::InvalidName.to_string(),
        "Name must be 1–40 characters."
    );
}

/// A home folder and a PATH folder that starts empty.
struct Machine {
    home: tempfile::TempDir,
    bin: tempfile::TempDir,
}

impl Machine {
    fn new() -> Machine {
        Machine {
            home: tempfile::tempdir().unwrap(),
            bin: tempfile::tempdir().unwrap(),
        }
    }

    fn env(&self) -> AgentEnv {
        AgentEnv {
            home: self.home.path().to_path_buf(),
            search_path: Some(self.bin.path().as_os_str().to_owned()),
        }
    }

    fn install(&self, name: &str, output: &str) {
        write_fake_cli(self.bin.path(), name, output).unwrap();
    }
}

#[test]
fn status_order() {
    let m = Machine::new();
    let env = m.env();
    let other = m.home.path().join(".claude-person");
    // Neither the CLI nor the folder: the CLI comes first.
    assert_eq!(status(claude(), &env, None), Status::CliNotFound);
    assert_eq!(status(claude(), &env, Some(&other)), Status::CliNotFound);
    m.install("claude", "1.0.0");
    // Only a folder someone chose can be missing.
    assert_eq!(status(claude(), &env, None), Status::NotSignedIn);
    assert_eq!(status(claude(), &env, Some(&other)), Status::DirMissing);
    fs::create_dir(&other).unwrap();
    fs::create_dir(m.home.path().join(".claude")).unwrap();
    assert_eq!(status(claude(), &env, None), Status::NotSignedIn);
    assert_eq!(status(claude(), &env, Some(&other)), Status::NotSignedIn);
    fs::write(other.join(".credentials.json"), "").unwrap();
    assert_eq!(status(claude(), &env, Some(&other)), Status::Ok);
    assert_eq!(status(claude(), &env, None), Status::NotSignedIn);
}

#[test]
fn a_file_where_the_folder_should_be_is_missing() {
    let m = Machine::new();
    m.install("claude", "1.0.0");
    let file = m.home.path().join(".claude-file");
    fs::write(&file, "").unwrap();
    assert_eq!(status(claude(), &m.env(), Some(&file)), Status::DirMissing);
}

#[test]
fn no_path_finds_no_cli() {
    let m = Machine::new();
    m.install("claude", "1.0.0");
    let env = AgentEnv {
        search_path: None,
        ..m.env()
    };
    assert_eq!(status(claude(), &env, None), Status::CliNotFound);
}

#[test]
fn status_names_in_json() {
    let names: Vec<String> = [
        Status::Ok,
        Status::NotSignedIn,
        Status::CliNotFound,
        Status::DirMissing,
    ]
    .iter()
    .map(|s| serde_json::to_string(s).unwrap())
    .collect();
    assert_eq!(
        names,
        [
            "\"ok\"",
            "\"not_signed_in\"",
            "\"cli_not_found\"",
            "\"dir_missing\""
        ]
    );
}

#[test]
fn versions() {
    assert_eq!(version_from_line("2.1.337 (Claude Code)"), "2.1.337");
    assert_eq!(version_from_line("agy version v1.20.3-beta"), "1.20.3");
    assert_eq!(version_from_line("build 12 of 3.4"), "3.4");
    assert_eq!(version_from_line("1."), "1.");
    assert_eq!(version_from_line("  nightly  "), "nightly");
    assert_eq!(version_from_line("10.0.26100.1"), "10.0.26100.1");
}

#[test]
fn candidates_with_labels_in_order() {
    let m = Machine::new();
    let h = m.home.path();
    fs::create_dir(h.join(".claude")).unwrap();
    fs::create_dir(h.join(".claude-person")).unwrap();
    fs::create_dir(h.join(".claude-a")).unwrap();
    fs::write(h.join(".claude-foo"), "").unwrap();
    fs::create_dir(h.join(".gemini")).unwrap();
    let found = candidates(h, &Kinds::new(adapters::ALL));
    let summary: Vec<(&str, Option<String>, &str)> = found
        .iter()
        .map(|c| (c.kind, c.dir.clone(), c.label.as_str()))
        .collect();
    let path = |name: &str| Some(h.join(name).display().to_string());
    assert_eq!(
        summary,
        [
            ("agy", None, "~/.gemini (default)"),
            ("claude", None, "~/.claude (default)"),
            ("claude", path(".claude-a"), "~/.claude-a"),
            ("claude", path(".claude-person"), "~/.claude-person"),
        ]
    );
}

#[test]
fn a_missing_default_folder_is_not_a_candidate() {
    let m = Machine::new();
    fs::create_dir(m.home.path().join(".claude-person")).unwrap();
    let found = candidates(m.home.path(), &Kinds::new(adapters::ALL));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].label, "~/.claude-person");
}

#[test]
fn scan_lists_known_clis_only_with_versions() {
    let m = Machine::new();
    m.install("claude", "2.1.337 (Claude Code)");
    m.install("grok", "1.0.0");
    let result = scan(&m.env(), Duration::from_secs(5), &Kinds::new(adapters::ALL));
    assert_eq!(result.clis.len(), 1, "{result:?}");
    let cli = &result.clis[0];
    assert_eq!(cli.kind, "claude");
    assert_eq!(cli.kind_name, "Claude Code");
    assert_eq!(cli.version.as_deref(), Some("2.1.337"));
    assert!(
        Path::new(&cli.path).starts_with(m.bin.path()),
        "{}",
        cli.path
    );
    // No CLI, no folders: still a valid answer.
    assert!(result.candidates.is_empty());
}

#[test]
fn scan_lists_candidates_without_any_cli() {
    let m = Machine::new();
    fs::create_dir(m.home.path().join(".claude")).unwrap();
    let result = scan(&m.env(), Duration::from_secs(5), &Kinds::new(adapters::ALL));
    assert!(result.clis.is_empty());
    assert_eq!(result.candidates.len(), 1);
    let json = serde_json::to_value(&result).unwrap();
    assert_eq!(
        json["candidates"][0],
        serde_json::json!({"kind": "claude", "dir": null, "label": "~/.claude (default)"})
    );
}

#[test]
fn error_texts() {
    let cases = [
        (
            AgentError::UnknownKind("codex".into()),
            "UNKNOWN_KIND",
            "Unknown agent type \"codex\".",
        ),
        (
            AgentError::DirNotAbsolute,
            "DIR_NOT_ABSOLUTE",
            "Use a full path (or one starting with ~).",
        ),
        (
            AgentError::DirNotFound("/x".into()),
            "DIR_NOT_FOUND",
            "Folder not found: /x",
        ),
        (
            AgentError::DuplicateDir("/x".into(), "work".into()),
            "DUPLICATE_DIR",
            "/x is already registered as \"work\".",
        ),
        (
            AgentError::DuplicateName("Work".into()),
            "DUPLICATE_NAME",
            "An agent named \"Work\" already exists.",
        ),
        (AgentError::NotFound, "NOT_FOUND", "Agent not found."),
    ];
    for (err, code, message) in cases {
        assert_eq!(err.code(), code);
        assert_eq!(err.to_string(), message);
    }
}

/// A kind that only implements what it must, to see the trait's defaults.
struct Plain;

impl AgentKind for Plain {
    fn kind(&self) -> &'static str {
        "plain"
    }
    fn kind_name(&self) -> &'static str {
        "Plain"
    }
    fn executable(&self) -> &'static str {
        "plain"
    }
    fn custom_dir(&self) -> Option<&'static str> {
        None
    }
    fn default_dir(&self, home: &Path) -> PathBuf {
        home.join(".plain")
    }
    fn prompt_file(&self) -> PromptFile {
        PromptFile {
            name: "PROMPT.md",
            instead: None,
            max_bytes: None,
        }
    }
    fn variables_file(&self) -> Option<hub_agent_base::VariablesFile> {
        None
    }
    fn candidate_dirs(&self, _home: &Path) -> Vec<PathBuf> {
        Vec::new()
    }
    fn signed_in(&self, _env: &AgentEnv, _dir: Option<&Path>) -> bool {
        true
    }
    fn hint(&self, _status: Status, _dir_path: &Path, _is_default: bool) -> Option<String> {
        None
    }
    fn sessions(&self) -> &dyn session::SessionDriver {
        &session::UNSUPPORTED
    }
    fn plugins(&self) -> &dyn plugins::PluginDriver {
        &plugins::UNSUPPORTED
    }
    fn quota(&self) -> Option<&dyn quota::QuotaReader> {
        None
    }
    fn sign_in<'a>(
        &'a self,
        _ctx: session::AgentCtx<'a>,
        _io: sign_in::SignInIo,
    ) -> quota::BoxFuture<'a, Result<(), sign_in::SignInError>> {
        Box::pin(async { Err(sign_in::SignInError::Start) })
    }
}

#[tokio::test]
async fn account_email_defaults_to_none() {
    let home = tempfile::tempdir().unwrap();
    let env = AgentEnv {
        home: home.path().to_path_buf(),
        search_path: None,
    };
    let ctx = session::AgentCtx {
        env: &env,
        dir: None,
    };
    assert_eq!(Plain.account_email(ctx).await, None);
}

#[test]
fn sign_in_changed_does_nothing_by_default() {
    let m = Machine::new();
    let env = m.env();
    assert!(Plain.signed_in(&env, None));
    Plain.sign_in_changed(&env);
    assert!(Plain.signed_in(&env, None));
    assert_eq!(fs::read_dir(m.home.path()).unwrap().count(), 0);
}

#[test]
fn where_each_kind_keeps_its_prompt() {
    let found: Vec<_> = adapters::ALL
        .iter()
        .map(|k| {
            let file = k.prompt_file();
            (k.kind(), file.name, file.instead, file.max_bytes)
        })
        .collect();
    let want = [
        ("claude", "CLAUDE.md", None, None),
        ("codex", "AGENTS.md", Some("AGENTS.override.md"), None),
        ("agy", "AGENTS.md", None, Some(24_000)),
    ];
    assert_eq!(found.len(), want.len());
    for kind in want {
        assert!(found.contains(&kind), "{kind:?}: {found:?}");
    }
}

#[test]
fn where_each_kind_keeps_its_variables() {
    let found = adapters::ALL.iter();
    let found: Vec<_> = found
        .map(|kind| (kind.kind(), kind.variables_file().map(|file| file.name)))
        .collect();
    let want = [
        ("claude", Some("settings.json")),
        ("codex", Some("config.toml")),
        ("agy", None),
    ];
    assert_eq!(found.len(), want.len());
    for kind in want {
        assert!(found.contains(&kind), "{kind:?}: {found:?}");
    }
}
