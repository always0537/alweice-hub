use std::any::type_name;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use hub_agent_base::adapters::testing::{tree, write_project_settings};
use hub_platform::testing::{write_failing_cli, write_fake_cli};

use super::{ALL, find};
use crate::plugins::{PluginDriver, UNSUPPORTED};
use crate::session::AgentCtx;
use crate::{AgentEnv, AgentKind, Kinds, Status};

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

fn kind_and_crate<T: AgentKind>(adapter: &T) -> (&'static str, &'static str) {
    let crate_name = type_name::<T>().split("::").next().unwrap();
    (adapter.kind(), crate_name)
}

#[test]
fn each_kind_is_named_after_its_crate() {
    let adapters = [
        kind_and_crate(&hub_agent_claude::Claude),
        kind_and_crate(&hub_agent_agy::Agy),
        kind_and_crate(&hub_agent_codex::Codex),
    ];
    for (kind, crate_name) in adapters {
        assert_eq!(crate_name, format!("hub_agent_{kind}"));
    }
    let listed: Vec<&str> = ALL.iter().map(|k| k.kind()).collect();
    assert_eq!(adapters.map(|(kind, _)| kind).as_slice(), listed);
}

#[test]
fn kinds_find_each_kind_by_id() {
    let kinds = Kinds::new(ALL);
    for kind in ALL {
        let found = kinds.find(kind.kind()).map(|k| k.kind());
        assert_eq!(found, Some(kind.kind()));
    }
    for unknown in ["gone", ""] {
        assert!(kinds.find(unknown).is_none(), "{unknown:?}");
    }
}

#[test]
fn kinds_iterate_in_the_given_order() {
    let ids = |kinds: &Kinds| kinds.iter().map(|k| k.kind()).collect::<Vec<_>>();
    let given: Vec<&str> = ALL.iter().map(|k| k.kind()).collect();
    let kinds = Kinds::new(ALL);
    assert_eq!(ids(&kinds), given);
    assert_eq!(ids(&kinds.clone()), given);
}

#[test]
fn claude_credentials_file_means_signed_in() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    assert!(!claude().signed_in(&env_at(h), None));
    write(&h.join(".claude").join(".credentials.json"), "{}");
    assert!(claude().signed_in(&env_at(h), None));

    let other = h.join(".claude-person");
    fs::create_dir(&other).unwrap();
    assert!(!claude().signed_in(&env_at(h), Some(&other)));
    write(&other.join(".credentials.json"), "");
    assert!(claude().signed_in(&env_at(h), Some(&other)));
}

#[test]
fn claude_oauth_account_key_means_signed_in() {
    let home = tempfile::tempdir().unwrap();
    let other = home.path().join(".claude-person");
    write(&other.join(".claude.json"), r#"{"numStartups": 3}"#);
    assert!(!claude().signed_in(&env_at(home.path()), Some(&other)));
    write(
        &other.join(".claude.json"),
        r#"{"numStartups": 3, "oauthAccount": {"x": [1, 2]}, "z": null}"#,
    );
    assert!(claude().signed_in(&env_at(home.path()), Some(&other)));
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
        assert!(
            !claude().signed_in(&env_at(home.path()), Some(&other)),
            "{content}"
        );
    }
    let third = home.path().join(".claude-third");
    fs::create_dir_all(third.join(".claude.json")).unwrap();
    assert!(!claude().signed_in(&env_at(home.path()), Some(&third)));
}

#[test]
fn claude_default_account_reads_the_home_folder_state_file() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    write(
        &h.join(".claude").join(".claude.json"),
        r#"{"oauthAccount": {}}"#,
    );
    assert!(!claude().signed_in(&env_at(h), None));
    write(&h.join(".claude.json"), r#"{"oauthAccount": {}}"#);
    assert!(claude().signed_in(&env_at(h), None));
}

#[test]
fn agy_token_file_means_signed_in() {
    for name in AGY_TOKEN_FILES {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        assert!(!agy().signed_in(&env_at(h), None));
        write(&agy_token_file(h, name), "");
        assert!(agy().signed_in(&env_at(h), None), "{name}");
    }
}

#[test]
fn agy_is_asked_when_there_is_no_file() {
    let signed_in = |fake: &dyn Fn(&Path)| {
        let (home, bin) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        fake(bin.path());
        agy().signed_in(&env_with(home.path(), bin.path()), None)
    };
    assert!(signed_in(&|bin| {
        write_fake_cli(bin, "agy", AGY_SIGNED_IN).unwrap();
    }));
    assert!(!signed_in(&|bin| {
        write_failing_cli(bin, "agy", "Error: not signed in", 1).unwrap();
    }));
    assert!(!signed_in(&|_| {}));
}

#[test]
fn agy_is_asked_again_after_a_sign_in_change() {
    let (home, bin) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let env = env_with(home.path(), bin.path());
    write_failing_cli(bin.path(), "agy", "Error: not signed in", 1).unwrap();
    assert!(!agy().signed_in(&env, None));
    write_fake_cli(bin.path(), "agy", AGY_SIGNED_IN).unwrap();
    assert!(!agy().signed_in(&env, None));
    agy().sign_in_changed(&env);
    assert!(agy().signed_in(&env, None));
}

#[test]
fn agy_ignores_gemini_cli_credentials() {
    let home = tempfile::tempdir().unwrap();
    write(&home.path().join(".gemini").join("oauth_creds.json"), "{}");
    assert!(!agy().signed_in(&env_at(home.path()), None));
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
    for kind in ALL {
        for is_default in [true, false] {
            assert_eq!(
                kind.hint(Status::NotSignedIn, d, is_default).as_deref(),
                Some("Sign in from Agent settings."),
                "{}",
                kind.kind()
            );
        }
    }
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
    assert_eq!(a.sign_in_file(home), None);
    let x = codex().quota().unwrap();
    assert!(x.needs_cli());
    assert!(!x.reads_after_turn());
    assert_eq!(x.sign_in_file(home), None);
}

#[test]
fn agy_sign_in_file_is_the_newest() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let reader = agy().quota().unwrap();
    assert_eq!(reader.sign_in_file(h), None);
    let [old, unified] = AGY_TOKEN_FILES.map(|name| agy_token_file(h, name));
    write(&unified, "");
    assert_eq!(reader.sign_in_file(h), Some(unified.clone()));
    fs::remove_file(&unified).unwrap();
    write(&old, "");
    assert_eq!(reader.sign_in_file(h), Some(old.clone()));
    write(&unified, "");
    let changed = |file: &Path, seconds: u64| {
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
        let file = fs::File::options().write(true).open(file).unwrap();
        file.set_modified(at).unwrap();
    };
    changed(&old, 1_700_000_000);
    changed(&unified, 1_700_000_100);
    assert_eq!(reader.sign_in_file(h), Some(unified));
    changed(&old, 1_700_000_200);
    assert_eq!(reader.sign_in_file(h), Some(old));
}

fn env_at(home: &Path) -> AgentEnv {
    AgentEnv {
        home: home.to_path_buf(),
        search_path: None,
    }
}

fn env_with(home: &Path, bin: &Path) -> AgentEnv {
    AgentEnv {
        home: home.to_path_buf(),
        search_path: Some(bin.as_os_str().to_owned()),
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
    assert!(claude().signed_in(&env_at(home.path()), Some(&dir)));
    assert_eq!(email_of(claude(), home.path(), Some(&dir)).await, None);
}

const AGY_TOKEN_FILES: [&str; 2] = ["antigravity-oauth-token", "antigravity-oauth-token-unified"];

const AGY_SIGNED_IN: &str = "Signed in as user@example.com (Google OAuth).";

fn agy_token_file(home: &Path, name: &str) -> PathBuf {
    home.join(".gemini").join("antigravity-cli").join(name)
}

#[tokio::test]
async fn agy_account_email_asks_agy() {
    let (home, bin) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (h, b) = (home.path(), bin.path());
    write(
        &agy_token_file(h, AGY_TOKEN_FILES[0]),
        r#"{"id_token_email":"file@example.com"}"#,
    );
    let env = env_with(h, b);
    let ctx = AgentCtx {
        env: &env,
        dir: None,
    };
    assert_eq!(agy().account_email(ctx).await, None);
    write_fake_cli(b, "agy", AGY_SIGNED_IN).unwrap();
    assert_eq!(
        agy().account_email(ctx).await.as_deref(),
        Some("user@example.com")
    );
    write_fake_cli(b, "agy", "1.0").unwrap();
    assert_eq!(agy().account_email(ctx).await, None);
    write_failing_cli(b, "agy", "Error: not signed in", 1).unwrap();
    assert_eq!(agy().account_email(ctx).await, None);
}

#[test]
fn only_agy_uses_folders() {
    assert!(agy().plugins().uses_folders());
    let dir = tempfile::tempdir().unwrap();
    write_project_settings(dir.path());
    assert_eq!(agy().plugins().excluded(dir.path(), dir.path()), ["own"]);
    let before = tree(dir.path());
    let unsupported: &dyn PluginDriver = &UNSUPPORTED;
    for driver in [claude().plugins(), codex().plugins(), unsupported] {
        assert!(!driver.uses_folders());
        assert_eq!(driver.excluded(dir.path(), dir.path()), [""; 0]);
        driver.convert(dir.path(), dir.path()).unwrap();
        assert_eq!(tree(dir.path()), before);
    }
}

#[test]
fn who_keeps_a_copy() {
    let unsupported: &dyn PluginDriver = &UNSUPPORTED;
    for (driver, keeps_copy, one_per_name) in [
        (claude().plugins(), false, false),
        (codex().plugins(), true, false),
        (agy().plugins(), true, true),
        (unsupported, false, false),
    ] {
        assert_eq!(driver.keeps_copy(), keeps_copy);
        assert_eq!(driver.one_per_name(), one_per_name);
    }

    let home = tempfile::tempdir().unwrap();
    let env = env_at(home.path());
    for driver in [codex().plugins(), agy().plugins(), unsupported] {
        let dir = home.path().join("account");
        write(&dir.join("plugins/data/demo-team/a.txt"), "a");
        let ctx = AgentCtx {
            env: &env,
            dir: Some(&dir),
        };
        assert!(claude().plugins().has_saved_data(ctx, "demo", "team"));
        assert!(!driver.has_saved_data(ctx, "demo", "team"));
    }
}
