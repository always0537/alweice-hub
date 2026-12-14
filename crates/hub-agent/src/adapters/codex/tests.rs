//! The Codex kind's folder, sign-in and hint rules, on temporary home folders.

use std::fs;
use std::path::Path;

use super::Codex;
use crate::session::{AgentCtx, not_supported};
use crate::{AgentEnv, AgentKind, Status};

fn write(path: &Path, content: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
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
    assert!(!Codex.signed_in(h, None));
    write(&h.join(".codex").join("auth.json"), "{}");
    assert!(Codex.signed_in(h, None));

    let other = h.join(".codex-work");
    fs::create_dir(&other).unwrap();
    assert!(!Codex.signed_in(h, Some(&other)));
    write(&other.join("auth.json"), "");
    assert!(Codex.signed_in(h, Some(&other)));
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
        assert_eq!(Codex.signed_in(h, Some(&dir)), expected, "{content}");
    }
    fs::remove_file(&config).unwrap();
    assert!(!Codex.signed_in(h, Some(&dir)));

    // The default folder reads its own config.toml.
    write(
        &h.join(".codex").join("config.toml"),
        "cli_auth_credentials_store = \"keyring\"\n",
    );
    assert!(Codex.signed_in(h, None));
}

#[test]
fn codex_hints() {
    let d = Path::new("C:\\x\\.codex-work");
    assert_eq!(Codex.hint(Status::Ok, d, false), None);
    assert_eq!(
        Codex.hint(Status::NotSignedIn, d, true).as_deref(),
        Some("Run codex login in a terminal to sign in")
    );
    assert_eq!(
        Codex.hint(Status::NotSignedIn, d, false).unwrap(),
        format!("Run codex login with CODEX_HOME={} to sign in", d.display())
    );
    assert_eq!(
        Codex.hint(Status::CliNotFound, d, false),
        Some(crate::cli_not_found_hint("codex"))
    );
    assert_eq!(
        Codex.hint(Status::DirMissing, d, false),
        Some(crate::dir_missing_hint(d))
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
    // Sessions are read now (no codex on PATH here); quota still comes later.
    assert_ne!(
        Codex.sessions().list_existing(ctx, home.path()).await,
        Err(not_supported())
    );
    assert!(Codex.quota().is_none());
}
