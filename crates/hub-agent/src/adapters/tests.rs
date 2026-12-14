//! The adapters' own rules, on temporary home folders.

use std::fs;
use std::path::Path;

use super::{ALL, find};
use crate::session::AgentCtx;
use crate::{AgentEnv, AgentKind, Status};

fn claude() -> &'static dyn AgentKind {
    find("claude").unwrap()
}

fn agy() -> &'static dyn AgentKind {
    find("agy").unwrap()
}

fn codex() -> &'static dyn AgentKind {
    find("codex").unwrap()
}

fn write(path: &Path, content: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

#[test]
fn kinds_are_listed_once_each() {
    let kinds: Vec<&str> = ALL.iter().map(|k| k.kind()).collect();
    assert_eq!(kinds, ["claude", "agy", "codex"]);
    assert_eq!(claude().kind_name(), "Claude Code");
    assert_eq!(agy().kind_name(), "Antigravity CLI");
    assert_eq!(codex().kind_name(), "Codex");
    assert_eq!(claude().custom_dir(), Some("CLAUDE_CONFIG_DIR"));
    assert_eq!(agy().custom_dir(), None);
    assert_eq!(codex().custom_dir(), Some("CODEX_HOME"));
    assert_eq!(codex().executable(), "codex");
    let home = Path::new("/home/someone");
    assert_eq!(codex().default_dir(home), home.join(".codex"));
}

#[test]
fn claude_credentials_file_means_signed_in() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    assert!(!claude().signed_in(h, None));
    write(&h.join(".claude").join(".credentials.json"), "{}");
    assert!(claude().signed_in(h, None));

    let other = h.join(".claude-person");
    fs::create_dir(&other).unwrap();
    assert!(!claude().signed_in(h, Some(&other)));
    write(&other.join(".credentials.json"), "");
    assert!(claude().signed_in(h, Some(&other)));
}

#[test]
fn claude_oauth_account_key_means_signed_in() {
    let home = tempfile::tempdir().unwrap();
    let other = home.path().join(".claude-person");
    write(&other.join(".claude.json"), r#"{"numStartups": 3}"#);
    assert!(!claude().signed_in(home.path(), Some(&other)));
    write(
        &other.join(".claude.json"),
        r#"{"numStartups": 3, "oauthAccount": {"x": [1, 2]}, "z": null}"#,
    );
    assert!(claude().signed_in(home.path(), Some(&other)));
}

#[test]
fn claude_broken_or_odd_state_file_means_not_signed_in() {
    let home = tempfile::tempdir().unwrap();
    let other = home.path().join(".claude-person");
    for content in [
        r#"{"oauthAccount": {"#,
        r#"{"oauthAccount": 1} trailing"#,
        r#"["oauthAccount"]"#,
        r#"{"nested": {"oauthAccount": 1}}"#,
        "",
    ] {
        write(&other.join(".claude.json"), content);
        assert!(!claude().signed_in(home.path(), Some(&other)), "{content}");
    }
    // A folder where the file should be.
    let third = home.path().join(".claude-third");
    fs::create_dir_all(third.join(".claude.json")).unwrap();
    assert!(!claude().signed_in(home.path(), Some(&third)));
}

#[test]
fn claude_default_account_reads_the_home_folder_state_file() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    write(
        &h.join(".claude").join(".claude.json"),
        r#"{"oauthAccount": {}}"#,
    );
    assert!(!claude().signed_in(h, None));
    write(&h.join(".claude.json"), r#"{"oauthAccount": {}}"#);
    assert!(claude().signed_in(h, None));
}

#[test]
fn agy_token_file_means_signed_in() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    assert!(!agy().signed_in(h, None));
    write(
        &h.join(".gemini")
            .join("antigravity-cli")
            .join("antigravity-oauth-token"),
        "",
    );
    assert!(agy().signed_in(h, None));
}

#[test]
fn agy_ignores_gemini_cli_credentials() {
    let home = tempfile::tempdir().unwrap();
    write(&home.path().join(".gemini").join("oauth_creds.json"), "{}");
    assert!(!agy().signed_in(home.path(), None));
}

#[test]
fn claude_candidates_are_folders_only() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    fs::create_dir(h.join(".claude")).unwrap();
    fs::create_dir(h.join(".claude-person")).unwrap();
    fs::write(h.join(".claude-foo"), "").unwrap();
    fs::write(h.join(".claude.json"), "{}").unwrap();
    fs::create_dir(h.join(".clauder")).unwrap();
    let mut found = claude().candidate_dirs(h);
    found.sort();
    assert_eq!(found, [h.join(".claude"), h.join(".claude-person")]);
}

#[test]
fn agy_candidate_is_the_default_folder_when_it_exists() {
    let home = tempfile::tempdir().unwrap();
    assert!(agy().candidate_dirs(home.path()).is_empty());
    fs::create_dir(home.path().join(".gemini")).unwrap();
    assert_eq!(
        agy().candidate_dirs(home.path()),
        [home.path().join(".gemini")]
    );
}

#[test]
fn hints() {
    let d = Path::new("/x/.claude-person");
    let c = claude();
    assert_eq!(c.hint(Status::Ok, d, false), None);
    assert_eq!(
        c.hint(Status::NotSignedIn, d, true).as_deref(),
        Some("Run claude in a terminal to sign in")
    );
    assert_eq!(
        c.hint(Status::NotSignedIn, d, false).unwrap(),
        format!(
            "Run claude with CLAUDE_CONFIG_DIR={} to sign in",
            d.display()
        )
    );
    assert_eq!(
        c.hint(Status::CliNotFound, d, false).as_deref(),
        Some("claude not found on PATH. Install it, then refresh.")
    );
    assert_eq!(
        c.hint(Status::DirMissing, d, false).unwrap(),
        format!(
            "{} no longer exists. Restore it, or remove this agent.",
            d.display()
        )
    );
    let a = agy();
    assert_eq!(
        a.hint(Status::NotSignedIn, d, true).as_deref(),
        Some("Run agy in a terminal to sign in")
    );
    assert_eq!(
        a.hint(Status::CliNotFound, d, true).as_deref(),
        Some("agy not found on PATH. Install it, then refresh.")
    );
    assert_eq!(a.hint(Status::Ok, d, true), None);
}

#[tokio::test]
async fn every_kind_has_a_session_driver() {
    let home = tempfile::tempdir().unwrap();
    let env = crate::AgentEnv {
        home: home.path().to_path_buf(),
        search_path: None,
    };
    let ctx = crate::session::AgentCtx {
        env: &env,
        dir: None,
    };
    for kind in ALL {
        // Each answers (what it answers is the adapter's own business) without panicking.
        let _ = kind.sessions().list_existing(ctx, home.path()).await;
        let _ = kind
            .sessions()
            .history(ctx, "8f1c2a4e-0000-4000-8000-000000000001", home.path())
            .await;
    }
}

#[test]
fn every_kind_reads_quota() {
    for kind in ALL {
        assert!(kind.quota().is_some(), "{}", kind.kind());
    }
    let home = Path::new("/home/someone");
    let c = claude().quota().unwrap();
    assert!(!c.needs_cli());
    assert!(!c.reads_after_turn());
    assert_eq!(c.sign_in_file(home), None);
    let a = agy().quota().unwrap();
    assert!(a.needs_cli());
    assert!(a.reads_after_turn());
    assert_eq!(
        a.sign_in_file(home),
        Some(
            home.join(".gemini")
                .join("antigravity-cli")
                .join("antigravity-oauth-token")
        )
    );
    let x = codex().quota().unwrap();
    assert!(x.needs_cli());
    assert!(!x.reads_after_turn());
    assert_eq!(x.sign_in_file(home), None);
}

fn env_at(home: &Path) -> AgentEnv {
    AgentEnv {
        home: home.to_path_buf(),
        search_path: None,
    }
}

async fn email_of(kind: &dyn AgentKind, home: &Path, dir: Option<&Path>) -> Option<String> {
    let env = env_at(home);
    kind.account_email(AgentCtx { env: &env, dir }).await
}

#[tokio::test]
async fn claude_account_email_reads_the_state_file() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".claude-person");
    write(
        &dir.join(".claude.json"),
        r#"{"numStartups":3,"oauthAccount":{"emailAddress":" a@b.com ","organizationName":"X"}}"#,
    );
    assert_eq!(
        email_of(claude(), home.path(), Some(&dir)).await,
        Some("a@b.com".to_string())
    );
}

#[tokio::test]
async fn claude_default_account_email_is_in_the_home_folder() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    write(
        &h.join(".claude.json"),
        r#"{"oauthAccount":{"emailAddress":"a@example.com"}}"#,
    );
    write(
        &h.join(".claude").join(".claude.json"),
        r#"{"oauthAccount":{"emailAddress":"b@example.com"}}"#,
    );
    assert_eq!(
        email_of(claude(), h, None).await,
        Some("a@example.com".to_string())
    );
}

#[tokio::test]
async fn claude_account_email_none_cases() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".claude-person");
    fs::create_dir_all(&dir).unwrap();
    assert_eq!(email_of(claude(), home.path(), Some(&dir)).await, None);
    for content in [
        r#"{"oauthAccount":{}}"#,
        r#"{"oauthAccount":null}"#,
        r#"{"oauthAccount":{"emailAddress":42}}"#,
        r#"{"oauthAccount":{"emailAddress":""}}"#,
        r#"{"oauthAccount":{"emailAddress":"   "}}"#,
        r#"{"oauthAccount":{"emailAddress":"not-an-email"}}"#,
        r#"{"oauthAccount": {"#,
        "",
    ] {
        write(&dir.join(".claude.json"), content);
        assert_eq!(
            email_of(claude(), home.path(), Some(&dir)).await,
            None,
            "{content}"
        );
    }
    let folder = home.path().join(".claude-folder");
    fs::create_dir_all(folder.join(".claude.json")).unwrap();
    assert_eq!(email_of(claude(), home.path(), Some(&folder)).await, None);
}

#[tokio::test]
async fn claude_account_email_ignores_credentials() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".claude-person");
    write(
        &dir.join(".credentials.json"),
        r#"{"claudeAiOauth":{"accessToken":"x"}}"#,
    );
    assert!(claude().signed_in(home.path(), Some(&dir)));
    assert_eq!(email_of(claude(), home.path(), Some(&dir)).await, None);
}

fn agy_token_file(home: &Path) -> std::path::PathBuf {
    home.join(".gemini")
        .join("antigravity-cli")
        .join("antigravity-oauth-token")
}

#[tokio::test]
async fn agy_account_email_reads_the_token_file() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    write(
        &agy_token_file(h),
        r#"{"token":{"access_token":"x"},"auth_method":"oauth","id_token_email":"a@example.com"}"#,
    );
    write(
        &h.join(".gemini").join("google_accounts.json"),
        r#"{"active":"b@example.com"}"#,
    );
    let other = h.join("elsewhere");
    for dir in [None, Some(other.as_path())] {
        assert_eq!(
            email_of(agy(), h, dir).await,
            Some("a@example.com".to_string()),
            "{dir:?}"
        );
    }
}

#[tokio::test]
async fn agy_account_email_none_cases() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    assert_eq!(email_of(agy(), h, None).await, None);
    for content in [
        r#"{"token":{}}"#,
        r#"{"id_token_email":7}"#,
        r#"{"id_token_email":""}"#,
        r#"{"id_token_email":"#,
        "",
    ] {
        write(&agy_token_file(h), content);
        assert_eq!(email_of(agy(), h, None).await, None, "{content}");
    }
}
