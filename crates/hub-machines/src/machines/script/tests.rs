use hub_platform::{HostOs, host_os};

use super::*;

#[test]
fn a_script_is_split_at_the_spaces_outside_quotes() {
    for (script, words) in [
        (
            r#"powershell -File "C:\a b\vpn.ps1""#,
            vec!["powershell", "-File", r"C:\a b\vpn.ps1"],
        ),
        ("  sh\t /home/me/vpn.sh  ", vec!["sh", "/home/me/vpn.sh"]),
        (
            r#"vpn "" --name="my net""#,
            vec!["vpn", "", "--name=my net"],
        ),
        (r"vpn %X% $X a\b\", vec!["vpn", "%X%", "$X", r"a\b\"]),
        ("   ", vec![]),
    ] {
        let want: Vec<String> = words.into_iter().map(str::to_string).collect();
        assert_eq!(command_of(script), Ok(want), "{script}");
    }
}

#[test]
fn a_quotation_mark_that_is_not_closed_is_told() {
    for script in [r#"sh "a b"#, r#"vpn a" b"#, r#"vpn "a" ""#] {
        assert_eq!(command_of(script), Err(NOT_CLOSED.to_string()), "{script}");
    }
}

fn check(raw: &str) -> Result<Option<String>, String> {
    checked(raw, std::env::var_os("PATH").as_deref())
}

#[test]
fn a_script_is_kept_without_the_spaces_around_it() {
    let kept = format!("  {}  ", script());
    assert_eq!(check(&kept), Ok(Some(script().to_string())));
    for empty in ["", "   ", "\n"] {
        assert_eq!(check(empty), Ok(None), "{empty:?}");
    }
}

#[test]
fn a_script_that_cannot_run_says_why() {
    let (shell, _) = script().split_once(' ').unwrap();
    let longest = format!("{shell} {}", "字".repeat(MAX_CHARS - shell.len() - 1));
    assert_eq!(check(&longest), Ok(Some(longest.clone())));
    let of_length = "A connection script is at most 4096 characters.";
    assert_eq!(check(&format!("{longest}a")), Err(of_length.to_string()));

    let of_line = "A connection script is one line, without control characters.";
    for raw in ["sh a\nsh b", "sh\ta", "sh \u{7}"] {
        assert_eq!(check(raw), Err(of_line.to_string()), "{raw:?}");
    }
    let unclosed = format!("{shell} \"a");
    assert_eq!(check(&unclosed), Err(NOT_CLOSED.to_string()));
    let unknown = check("no-such-program a").unwrap_err();
    assert!(unknown.starts_with("There is no program named \"no-such-program\"."));
}

#[test]
fn a_script_that_needs_another_program_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("vpn.ps1");
    std::fs::write(&file, "").unwrap();
    let why = check(&format!("\"{}\"", file.display())).unwrap_err();
    assert!(why.contains("can't be started by itself"), "{why}");
}

#[tokio::test]
async fn a_stored_script_is_there_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let conn = crate::store::open(dir.path()).unwrap();
    for id in ["m1", "m2"] {
        conn.execute(
            "INSERT INTO machines (id, name, target, host_key_alias, dedupe_key, os, created_at)
             VALUES (?1, ?1, 'box', ?1, ?1, 'linux', 1)",
            [id],
        )
        .unwrap();
    }
    let db = Db::new(conn);
    let (m1, script) = ("m1".to_string(), "sh vpn.sh".to_string());
    let stored = store_script(&db, &m1, Some(script.clone())).await;
    assert_eq!(stored, Ok(1));
    let kept = HashMap::from([(m1.clone(), script)]);
    assert_eq!(load_scripts(&db).await, Ok(kept));
    assert_eq!(store_script(&db, &m1, None).await, Ok(1));
    assert_eq!(load_scripts(&db).await, Ok(HashMap::new()));
    assert_eq!(store_script(&db, &"gone".to_string(), None).await, Ok(0));
}

struct Given(Result<BTreeMap<String, String>, String>);

#[async_trait]
impl ScriptVariables for Given {
    async fn of_the_default_agent(&self) -> Result<BTreeMap<String, String>, String> {
        self.0.clone()
    }
}

fn here(given: Option<Given>) -> RunsHere {
    let variables: Arc<OnceLock<Arc<dyn ScriptVariables>>> = Arc::default();
    if let Some(given) = given {
        let _ = variables.set(Arc::new(given));
    }
    RunsHere {
        search_path: std::env::var_os("PATH"),
        variables,
    }
}

const ENDS_WITH_THE_VARIABLE: (&str, &str) = (
    r#"cmd /d /c "exit %OF_THE_AGENT%""#,
    r#"sh -c "exit $OF_THE_AGENT""#,
);

fn script() -> &'static str {
    match host_os() {
        HostOs::Windows => ENDS_WITH_THE_VARIABLE.0,
        HostOs::Linux => ENDS_WITH_THE_VARIABLE.1,
    }
}

#[tokio::test]
async fn a_script_gets_the_variables_of_the_default_agent() {
    let variables = [("OF_THE_AGENT".to_string(), "3".to_string())].into();
    let ended = here(Some(Given(Ok(variables)))).run(script()).await;
    assert_eq!(ended, Err("It ended with code 3.".to_string()));
}

#[tokio::test]
async fn a_script_does_not_run_when_the_variables_cannot_be_read() {
    let unread = Given(Err("no such table".to_string()));
    let ended = here(Some(unread)).run(script()).await;
    assert_eq!(ended, Err("no such table".to_string()));
}

#[tokio::test]
async fn a_script_runs_without_variables_when_nobody_gives_them() {
    let script = match host_os() {
        HostOs::Windows => "cmd /d /c exit 0",
        HostOs::Linux => "sh -c \"exit 0\"",
    };
    assert_eq!(here(None).run(script).await, Ok(()));
}
