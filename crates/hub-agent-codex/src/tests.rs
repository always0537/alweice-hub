//! The Codex kind's folder, sign-in and hint rules, on temporary home folders.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use hub_agent_base::adapters::project_files::Edited;
use hub_agent_base::plugins::ProjectProblem;
use hub_agent_base::session::{AgentCtx, Item, Trigger, not_supported};
use hub_agent_base::{AgentEnv, AgentKind, Status};
use serde_json::Value;

use super::Codex;

fn write(path: &Path, content: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

/// A saved conversation: the result of `thread/items/list`, and its content as the Hub shows it.
pub(super) fn saved_conversation() -> (Value, Vec<Item>) {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/codex/history/compact.json");
    let saved = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    let user = |text: &str| Item::User {
        text: text.to_string(),
        sent: true,
        mid_turn: false,
        pictures: Vec::new(),
        mail: None,
        notes: Vec::new(),
    };
    let assistant = |id: &str, text: &str| Item::Assistant {
        text: text.to_string(),
        message_id: Some(id.to_string()),
    };
    let items = vec![
        user("Say ONE."),
        assistant(
            "msg_0cb5a9bd3886cc9e016b2cc2e9d99887d0b4770f84f2764538",
            "ONE",
        ),
        Item::Compaction {
            trigger: Trigger::Manual,
            state: None,
        },
        user("Say TWO."),
        assistant(
            "msg_0cb5a9bd3886cc9e016b2cc2f1ad2487d0ba1ed6a70dee9dd8",
            "TWO",
        ),
    ];
    (saved, items)
}

fn env_at(home: &Path) -> AgentEnv {
    AgentEnv {
        home: home.to_path_buf(),
        search_path: None,
    }
}

#[test]
fn candidate_dirs_are_codex_folders_in_name_order() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    assert!(Codex.candidate_dirs(h).is_empty());
    fs::create_dir(h.join(".codex")).unwrap();
    fs::create_dir(h.join(".codex-b")).unwrap();
    fs::create_dir(h.join(".codex-a")).unwrap();
    fs::write(h.join(".codex-file"), "").unwrap();
    fs::create_dir(h.join(".codexx")).unwrap();
    assert_eq!(
        Codex.candidate_dirs(h),
        [h.join(".codex"), h.join(".codex-a"), h.join(".codex-b")]
    );
}

#[test]
fn signed_in_with_auth_json() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    assert!(!Codex.signed_in(&env_at(h), None));
    write(&h.join(".codex").join("auth.json"), "{}");
    assert!(Codex.signed_in(&env_at(h), None));

    let other = h.join(".codex-work");
    fs::create_dir(&other).unwrap();
    assert!(!Codex.signed_in(&env_at(h), Some(&other)));
    write(&other.join("auth.json"), "");
    assert!(Codex.signed_in(&env_at(h), Some(&other)));
}

#[test]
fn signed_in_follows_the_credentials_store() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let dir = h.join(".codex-work");
    fs::create_dir(&dir).unwrap();
    let config = dir.join("config.toml");
    for (content, expected) in [
        ("cli_auth_credentials_store = \"keyring\"\n", true),
        ("cli_auth_credentials_store = \"auto\"\n", true),
        ("cli_auth_credentials_store = \"file\"\n", false),
        ("cli_auth_credentials_store = \"ephemeral\"\n", false),
        ("model = \"gpt-5\"\n", false),
        ("cli_auth_credentials_store = ", false),
        ("[x]\ncli_auth_credentials_store = \"keyring\"\n", false),
    ] {
        fs::write(&config, content).unwrap();
        assert_eq!(
            Codex.signed_in(&env_at(h), Some(&dir)),
            expected,
            "{content}"
        );
    }
    fs::remove_file(&config).unwrap();
    assert!(!Codex.signed_in(&env_at(h), Some(&dir)));

    // The default folder reads its own config.toml.
    write(
        &h.join(".codex").join("config.toml"),
        "cli_auth_credentials_store = \"keyring\"\n",
    );
    assert!(Codex.signed_in(&env_at(h), None));
}

#[test]
fn codex_hints() {
    let d = Path::new("C:\\x\\.codex-work");
    assert_eq!(Codex.hint(Status::Ok, d, false), None);
    for is_default in [true, false] {
        assert_eq!(
            Codex.hint(Status::NotSignedIn, d, is_default).as_deref(),
            Some("Sign in from Agent settings.")
        );
    }
    assert_eq!(
        Codex.hint(Status::CliNotFound, d, false),
        Some(hub_agent_base::cli_not_found_hint("codex"))
    );
    assert_eq!(
        Codex.hint(Status::DirMissing, d, false),
        Some(hub_agent_base::dir_missing_hint(d))
    );
}

#[tokio::test]
async fn sessions_and_quota_come_later() {
    let home = tempfile::tempdir().unwrap();
    let env = AgentEnv {
        home: home.path().to_path_buf(),
        search_path: None,
    };
    let ctx = AgentCtx {
        env: &env,
        dir: None,
    };
    // Sessions are read now (no codex on PATH here).
    assert_ne!(
        Codex.sessions().list_existing(ctx, home.path()).await,
        Err(not_supported())
    );
    let quota = Codex.quota().expect("Codex reads its quota");
    assert!(std::ptr::addr_eq(quota, &super::quota::CODEX_QUOTA));
}

// Shared with the tests of the modules below.

/// Waits up to 5 seconds for `pid` to be gone.
pub(super) fn wait_gone(pid: u32) {
    let platform = hub_platform::native();
    let deadline = Instant::now() + Duration::from_secs(5);
    while platform.is_alive(pid) {
        assert!(Instant::now() < deadline, "pid {pid} is still alive");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Puts into `bin` a `codex` that does not read stdin: it prints `boom` to stderr and exits
/// with 1 at once.
#[cfg(windows)]
pub(super) fn early_exit_codex(bin: &Path) {
    // `>&2 echo boom`, not `echo boom 1>&2`: cmd prints the space before the redirection too.
    let text = "@echo off\r\n>&2 echo boom\r\nexit /b 1\r\n";
    std::fs::write(bin.join(format!("{}.cmd", Codex.executable())), text).unwrap();
}

#[cfg(unix)]
pub(super) fn early_exit_codex(bin: &Path) {
    use std::io::Write;
    use std::process::Stdio;
    let text = "#!/bin/sh\necho boom >&2\nexit 1\n";
    // Written by a `sh` of its own, never opened for writing in this process: a child another
    // test thread starts meanwhile would hold it open, and running it would fail (ETXTBSY).
    let mut child = std::process::Command::new("/bin/sh")
        .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
        .arg(bin.join(Codex.executable()))
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(text.as_bytes()).unwrap();
    drop(stdin);
    assert!(child.wait().unwrap().success());
}

#[test]
fn variables_in_the_settings() {
    let edit = Codex.variables_file().unwrap().edit;
    // None is special, not even one that says where the account is.
    let names = [
        "ANTHROPIC_API_KEY",
        "CLAUDE_CONFIG_DIR",
        "CODEX_HOME",
        "HOME",
        "PATH",
        "USERPROFILE",
    ];
    let set = names.map(|name| (name.to_string(), "x".to_string())).into();
    let unset = ["OLD".to_string()].into();
    let before = "[shell_environment_policy.set]\nOLD = \"1\"\n\n[z]\n";
    let with = concat!(
        "[shell_environment_policy.set]\n",
        "ANTHROPIC_API_KEY = \"x\"\n",
        "CLAUDE_CONFIG_DIR = \"x\"\n",
        "CODEX_HOME = \"x\"\n",
        "HOME = \"x\"\n",
        "PATH = \"x\"\n",
        "USERPROFILE = \"x\"\n",
        "\n[z]\n"
    );
    let edited = edit(Some(before), &set, &unset);
    assert_eq!(edited, Ok(Edited::To(with.to_string())));
    let edited = edit(Some("shell_environment_policy = 1"), &set, &unset);
    let why = "shell_environment_policy in config.toml is not a table";
    assert_eq!(edited, Err(ProjectProblem::Failed(why.to_string())));
}
