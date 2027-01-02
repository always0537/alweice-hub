use hub_base::store::open_partial;
use hub_base::testing::part_env;
use hub_base::{BaseHooks, Db};
use hub_live::tool::Place;

use super::*;
use crate::Hooks;
use crate::services::{Services, lock};
use crate::testing::migrations;

#[test]
fn a_sign_in_prints_no_token() {
    let sign_in = SignIn {
        number: 1,
        client_id: "me".to_string(),
        access_token: Some(Secret("abc".to_string())),
        expires_at: None,
        refresh_token: Some(Secret("def".to_string())),
        renewed_at: None,
        problem: None,
        signed_in_as: None,
        identity: None,
        sites: None,
        tools: None,
        listed_at: None,
        list_problem: None,
    };
    let printed = format!("{sign_in:?}");
    assert_eq!(printed.matches("Some(<hidden>)").count(), 2, "{printed}");
    assert!(!printed.contains("abc") && !printed.contains("def"));
}

const USED_BEFORE: &str = r#"
    INSERT INTO service_clients VALUES ('jira', 'http://localhost/services/callback', 'hub-1');
    INSERT INTO service_sign_ins VALUES
        ('jira', 'hub-1', 'access', 9999999999, 'refresh', 1, NULL, 'Wei', '["x.example"]',
         '[{"name":"read"}]', 2, NULL);
    INSERT INTO service_tools VALUES ('jira', 'read', 'ask'), ('slack', 'send', 'off');
    INSERT INTO service_allowed VALUES ('local', 's1', 'jira', 'read');
    INSERT INTO service_agents VALUES ('jira', 'local', 'a1');
    INSERT INTO service_projects VALUES ('jira', 'local', 'p1', 'claude', 1);
    INSERT INTO service_apps VALUES ('slack', '12.34', 'secret');
"#;

#[test]
fn everything_from_before_the_accounts_is_still_there() {
    let dir = tempfile::tempdir().unwrap();
    let mut before = migrations();
    before.retain(|migration| migration.number < 48);
    let conn = open_partial(dir.path(), &before).unwrap();
    conn.execute_batch(USED_BEFORE).unwrap();
    drop(conn);

    let db = Db::new(open_partial(dir.path(), &migrations()).unwrap());
    let (env, _) = part_env(dir.path(), None, db, BaseHooks::default());
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let services = runtime.block_on(Services::start(&env, &Hooks::default()));
    let services = services.unwrap();
    let slot = |service: &str| services.first_slot(service).unwrap();

    let jira = slot("jira");
    let jira = lock(&jira.known);
    let sign_in = jira.sign_in.as_ref().unwrap();
    let secret = |text: &str| Some(Secret(text.to_string()));
    let tokens = (&sign_in.access_token, &sign_in.refresh_token);
    assert_eq!(tokens, (&secret("access"), &secret("refresh")));
    assert_eq!(sign_in.signed_in_as.as_deref(), Some("Wei"));
    assert_eq!(sign_in.sites, Some(vec!["x.example".to_string()]));
    assert_eq!(jira.list(), [serde_json::json!({ "name": "read" })]);
    assert_eq!(jira.setting("read"), Setting::Ask);
    let allowed = Allowed {
        machine: "local".to_string(),
        session: "s1".to_string(),
        tool: "read".to_string(),
    };
    assert_eq!(jira.allowed, [allowed].into());
    for (agent, project, on) in [
        ("a1", None, false),
        ("a2", None, true),
        ("a1", Some("p1"), true),
    ] {
        let place = Place {
            agent: agent.to_string(),
            kind: "claude".to_string(),
            project: project.map(str::to_string),
        };
        assert_eq!(jira.is_on("local", &place), on, "{place:?}");
    }

    let slack = slot("slack");
    let slack = lock(&slack.known);
    assert_eq!(
        (slack.setting("send"), &slack.sign_in),
        (Setting::Off, &None)
    );
    let app = OwnApp {
        client_id: "12.34".to_string(),
        client_secret: secret("secret"),
    };
    assert_eq!(slack.app, Some(app));
}
