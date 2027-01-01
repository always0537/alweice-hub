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
