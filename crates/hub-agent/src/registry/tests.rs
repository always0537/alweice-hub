use std::fs;

use hub_platform::testing::{CliScript, write_failing_cli, write_fake_cli};
use rusqlite::Connection;

use hub_agent_base::adapters::sign_in::testing::Fake;
use hub_agent_base::registry::*;
use hub_agent_base::sign_in::SignInStep;
use hub_agent_base::{AgentEnv, AgentError, Kinds, Status};

use crate::adapters::ALL;

const SCHEMA: &str = include_str!("../../../hub-base/migrations/0002_agents.sql");

fn list(conn: &Connection, env: &AgentEnv) -> Result<Vec<Agent>, AgentError> {
    Ok(show(records(conn)?, env, &Kinds::new(ALL)))
}

fn get(conn: &Connection, env: &AgentEnv, id: &str) -> Result<Agent, AgentError> {
    Ok(show(vec![record(conn, id)?], env, &Kinds::new(ALL)).remove(0))
}

fn rename_shown(
    conn: &mut Connection,
    env: &AgentEnv,
    id: &str,
    name: &str,
) -> Result<Agent, AgentError> {
    let renamed = rename(conn, id, name)?;
    Ok(show(vec![renamed], env, &Kinds::new(ALL)).remove(0))
}

struct Setup {
    home: tempfile::TempDir,
    bin: tempfile::TempDir,
    conn: Connection,
}

impl Setup {
    fn new() -> Setup {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        let s = Setup {
            home: tempfile::tempdir().unwrap(),
            bin: tempfile::tempdir().unwrap(),
            conn,
        };
        fs::create_dir(s.home.path().join(".claude")).unwrap();
        fs::create_dir(s.home.path().join(".claude-person")).unwrap();
        write_fake_cli(s.bin.path(), "claude", "1.0.0").unwrap();
        s
    }

    fn env(&self) -> AgentEnv {
        AgentEnv {
            home: self.home.path().to_path_buf(),
            search_path: Some(self.bin.path().as_os_str().to_owned()),
        }
    }

    fn add(&mut self, kind: &str, dir: Option<&str>, name: &str) -> Result<Agent, AgentError> {
        let env = self.env();
        let prepared = prepare(&env, NewAgent { kind, dir, name }, &Kinds::new(ALL))?;
        let record = insert(&mut self.conn, &prepared)?;
        Ok(show(vec![record], &env, &Kinds::new(ALL)).remove(0))
    }
}

#[test]
fn add_shows_the_agent() {
    let mut s = Setup::new();
    let a = s.add("claude", None, "  work ").unwrap();
    assert_eq!(a.id.len(), 26);
    assert_eq!(a.name, "work");
    assert_eq!(a.kind, "claude");
    assert_eq!(a.kind_name, "Claude Code");
    assert!(a.is_default_dir);
    assert_eq!(
        a.dir_path,
        s.home.path().join(".claude").display().to_string()
    );
    assert_eq!(a.status, Status::NotSignedIn);
    assert_eq!(a.hint.as_deref(), Some("Sign in from Agent settings."));

    let b = s
        .add("claude", Some("~/.claude-person/"), "person")
        .unwrap();
    assert!(!b.is_default_dir);
    let person = s.home.path().join(".claude-person");
    assert_eq!(b.dir_path, person.display().to_string());
    let stored: Option<String> = s
        .conn
        .query_row("SELECT dir FROM agents WHERE id = ?1", [&b.id], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(stored, Some(person.display().to_string()));
    let json = serde_json::to_value(&b).unwrap();
    let mut keys: Vec<&str> = json
        .as_object()
        .unwrap()
        .keys()
        .map(|k| k.as_str())
        .collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "dirPath",
            "hint",
            "id",
            "isDefaultDir",
            "kind",
            "kindName",
            "name",
            "status"
        ]
    );
}

#[test]
fn a_default_folder_need_not_exist() {
    let mut s = Setup::new();
    fs::remove_dir(s.home.path().join(".claude")).unwrap();
    for (kind, folder) in [
        ("claude", ".claude"),
        ("agy", ".gemini"),
        ("codex", ".codex"),
    ] {
        write_failing_cli(s.bin.path(), kind, "Error: not signed in", 1).unwrap();
        let a = s.add(kind, None, kind).unwrap();
        assert_eq!(a.status, Status::NotSignedIn, "{kind}");
        assert!(a.is_default_dir, "{kind}");
        let folder = s.home.path().join(folder);
        assert_eq!(a.dir_path, folder.display().to_string());
        assert!(!folder.exists(), "{kind}");
    }
}

#[test]
fn checks_come_in_order() {
    let mut s = Setup::new();
    assert_eq!(
        s.add("grok", Some("rel"), ""),
        Err(AgentError::UnknownKind("grok".into()))
    );
    assert_eq!(
        s.add("claude", Some("rel"), ""),
        Err(AgentError::InvalidName)
    );
    assert_eq!(
        s.add("agy", Some("rel"), "x"),
        Err(AgentError::DirNotAbsolute)
    );
    assert_eq!(
        s.add("agy", Some("~/elsewhere"), "x"),
        Err(AgentError::DirNotSupported("Antigravity CLI".into()))
    );
    let file = s.home.path().join(".claude-file");
    fs::write(&file, "").unwrap();
    assert_eq!(
        s.add("claude", Some(&file.display().to_string()), "x"),
        Err(AgentError::DirNotFound(file.display().to_string()))
    );
    let gemini = s.home.path().join(".gemini");
    assert!(
        prepare(
            &s.env(),
            NewAgent {
                kind: "agy",
                dir: None,
                name: "x"
            },
            &Kinds::new(ALL),
        )
        .is_ok()
    );
    assert!(!gemini.exists());
    s.add("claude", None, "work").unwrap();
    let default = s.home.path().join(".claude").display().to_string();
    assert_eq!(
        s.add("claude", Some("~/.claude"), "WORK"),
        Err(AgentError::DuplicateDir(default, "work".into()))
    );
    assert_eq!(
        s.add("claude", Some("~/.claude-person"), "WORK"),
        Err(AgentError::DuplicateName("WORK".into()))
    );
    assert_eq!(
        s.conn
            .query_row("SELECT COUNT(*) FROM agents", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[test]
fn list_is_sorted_by_name_ignoring_case() {
    let mut s = Setup::new();
    s.add("claude", None, "beta").unwrap();
    s.add("claude", Some("~/.claude-person"), "Alpha").unwrap();
    let names: Vec<String> = list(&s.conn, &s.env())
        .unwrap()
        .into_iter()
        .map(|a| a.name)
        .collect();
    assert_eq!(names, ["Alpha", "beta"]);
}

#[test]
fn status_is_checked_each_time() {
    let mut s = Setup::new();
    let a = s.add("claude", Some("~/.claude-person"), "p").unwrap();
    assert_eq!(a.status, Status::NotSignedIn);
    let person = s.home.path().join(".claude-person");
    fs::write(person.join(".credentials.json"), "").unwrap();
    assert_eq!(get(&s.conn, &s.env(), &a.id).unwrap().status, Status::Ok);
    fs::rename(&person, s.home.path().join("moved")).unwrap();
    let missing = get(&s.conn, &s.env(), &a.id).unwrap();
    assert_eq!(missing.status, Status::DirMissing);
    assert_eq!(
        missing.hint.unwrap(),
        format!(
            "{} no longer exists. Restore it, or remove this agent.",
            person.display()
        )
    );
    let no_cli = AgentEnv {
        search_path: None,
        ..s.env()
    };
    assert_eq!(
        get(&s.conn, &no_cli, &a.id).unwrap().status,
        Status::CliNotFound
    );
    assert_eq!(list(&s.conn, &s.env()).unwrap().len(), 1);
}

#[test]
fn rename_rules() {
    let mut s = Setup::new();
    let a = s.add("claude", None, "work").unwrap();
    s.add("claude", Some("~/.claude-person"), "person").unwrap();
    let env = s.env();
    assert_eq!(
        rename_shown(&mut s.conn, &env, "nope", "x"),
        Err(AgentError::NotFound)
    );
    assert_eq!(
        rename_shown(&mut s.conn, &env, &a.id, " "),
        Err(AgentError::InvalidName)
    );
    assert_eq!(
        rename_shown(&mut s.conn, &env, &a.id, "PERSON"),
        Err(AgentError::DuplicateName("PERSON".into()))
    );
    assert_eq!(
        rename_shown(&mut s.conn, &env, &a.id, "Work").unwrap().name,
        "Work"
    );
    assert_eq!(
        rename_shown(&mut s.conn, &env, &a.id, " job ")
            .unwrap()
            .name,
        "job"
    );
    fs::create_dir(s.home.path().join(".claude-other")).unwrap();
    assert_eq!(
        s.add("claude", Some("~/.claude-other"), "work")
            .unwrap()
            .name,
        "work"
    );
}

#[test]
fn broken_agents_can_be_renamed_and_removed() {
    let mut s = Setup::new();
    let a = s.add("claude", Some("~/.claude-person"), "p").unwrap();
    fs::remove_dir(s.home.path().join(".claude-person")).unwrap();
    let env = AgentEnv {
        search_path: None,
        ..s.env()
    };
    let renamed = rename_shown(&mut s.conn, &env, &a.id, "q").unwrap();
    assert_eq!(renamed.status, Status::CliNotFound);
    remove(&s.conn, &a.id).unwrap();
    assert_eq!(remove(&s.conn, &a.id), Err(AgentError::NotFound));
    assert!(list(&s.conn, &env).unwrap().is_empty());
}

#[test]
fn a_kind_this_version_does_not_know_is_still_listed() {
    let s = Setup::new();
    s.conn
        .execute(
            "INSERT INTO agents (id, kind, dir, dir_key, name, name_key)
             VALUES ('x', 'gone', NULL, '', 'old', 'old')",
            [],
        )
        .unwrap();
    let agents = list(&s.conn, &s.env()).unwrap();
    assert_eq!(agents[0].status, Status::CliNotFound);
    assert_eq!(agents[0].kind_name, "gone");
}

#[test]
fn without_looking_at_the_sign_in() {
    let mut s = Setup::new();
    let folder = s.home.path().join(".claude-work");
    fs::create_dir(&folder).unwrap();
    s.add("claude", None, "a").unwrap();
    s.add("claude", folder.to_str(), "b").unwrap();
    s.add("codex", None, "c").unwrap();
    let shown = |s: &Setup| {
        let all = [show, show_but_sign_in]
            .map(|show| show(records(&s.conn).unwrap(), &s.env(), &Kinds::new(ALL)));
        all.map(|agents| {
            agents
                .into_iter()
                .map(|a| (a.status, a.hint))
                .collect::<Vec<_>>()
        })
    };
    let [checked, unchecked] = shown(&s);
    assert_eq!(checked[0].0, Status::NotSignedIn);
    assert_eq!(unchecked[..2], [(Status::Ok, None), (Status::Ok, None)]);
    assert_eq!(unchecked[2], checked[2]);
    assert_eq!(checked[2].0, Status::CliNotFound);

    fs::remove_dir(&folder).unwrap();
    fs::remove_dir(s.home.path().join(".claude")).unwrap();
    let [checked, unchecked] = shown(&s);
    assert_eq!(checked[0].0, Status::NotSignedIn);
    assert_eq!(unchecked[0], (Status::Ok, None));
    assert_eq!(unchecked[1], checked[1]);
    assert_eq!(checked[1].0, Status::DirMissing);
}

#[tokio::test]
async fn a_machine_where_the_cli_never_ran() {
    let url = "https://claude.ai/oauth/authorize?code=true";
    let machine = Fake::new();
    let kinds = Kinds::new(ALL);
    let claude = kinds.find("claude").unwrap();
    let script = CliScript {
        stdout: vec![format!("Visit {url}")],
        exits: vec![("good".into(), 0)],
        exit_code: 9,
        ..CliScript::default()
    };
    machine.cli(claude, &script);
    let mut conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(SCHEMA).unwrap();
    let new = NewAgent {
        kind: "claude",
        dir: None,
        name: "work",
    };
    let prepared = prepare(&machine.env(), new, &kinds).unwrap();
    let id = insert(&mut conn, &prepared).unwrap().id;
    let status = || get(&conn, &machine.env(), &id).unwrap().status;
    let folder = machine.home.join(".claude");
    assert_eq!(status(), Status::NotSignedIn);
    assert!(!folder.exists());

    let mut signing_in = machine.sign_in(claude, None);
    let link = SignInStep::PasteCode { url: url.into() };
    assert_eq!(signing_in.step().await, link);
    assert!(folder.is_dir());
    fs::write(folder.join(".credentials.json"), "{}").unwrap();
    signing_in.send("good");
    assert_eq!(signing_in.end().await, (Ok(()), vec![]));
    assert_eq!(status(), Status::Ok);
}
