use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use hub_machines::machines::Route;
use hub_machines::testing::remote::{Answer, FakeRemote, Seen, serve};
use hub_machines::testing::rig::route_to;

use super::*;
use crate::rig::{DAY, HOUR, Rig, START, row};
use crate::testing::FakeFolders;

pub(crate) mod fake;

use fake::{Here, agents, session};

struct Tools {
    rig: Rig,
    there: FakeRemote,
}

fn answer_there(seen: &Seen, _before: usize) -> Answer {
    let query = seen.query.as_deref().unwrap_or_default();
    let body = match seen.path.as_str() {
        "/api/sessions" => {
            let sessions = [session("P", Some("L")), session("R", None)];
            json!({"sessions": sessions, "seq": 1, "run": "r2"})
        }
        "/api/quotas" => json!({"quotas": [], "seq": 1}),
        "/api/agents" => agents(&[("B1", "Claude"), ("B2", "agy")], Some("B2")),
        "/api/dirs" if query.contains("missing") => {
            let error = json!({"code": "DIR_NOT_FOUND", "message": "That folder does not exist."});
            return Answer::json(404, &json!({ "error": error }).to_string());
        }
        "/api/dirs" => json!({"path": "/home/me/a b", "parent": null, "dirs": [], "roots": []}),
        _ => return Answer::json(404, "{}"),
    };
    Answer::json(200, &body.to_string())
}

fn with(args: &Value, more: Value) -> Value {
    let mut args = args.clone();
    for (key, value) in more.as_object().unwrap() {
        args[key] = value.clone();
    }
    args
}

fn in_folder() -> Value {
    json!({"name": "Daily work", "task": "Run the daily-work skill.",
           "cron": "0 7 * * *", "folder": "/work/", "agent": "Claude"})
}

fn for_me() -> Value {
    json!({"name": "PR watch", "task": "Handle the new reviews below.",
           "cron": "*/30 * * * *", "session": "me",
           "script": ["uv", "run", "poll.py"], "scriptMinutes": 7})
}

impl Tools {
    async fn start() -> Tools {
        Tools::with(FakeFolders::default()).await
    }

    async fn with(folders: FakeFolders) -> Tools {
        let rig = Rig::with(folders).await;
        let here = [
            session("L", None),
            session("W", Some("L")),
            session("V", Some("L")),
            session("X", None),
            session("Y", None),
            session("Z", Some("Y")),
        ];
        rig.teams.start(Arc::new(Here {
            sessions: here.to_vec(),
            agents: agents(&[("A1", "Claude"), ("A2", "Codex")], Some("A2")),
            ..Here::default()
        }));
        let there = serve(answer_there).await;
        let machines = &rig.machines.machines;
        let route = route_to(there.port, &there.token);
        machines.connect_for_test(row("m1", "box"), route).await;
        let asleep = row("m2", "laptop");
        machines.connect_for_test(asleep, Route::Offline).await;
        let tools = Tools { rig, there };
        let deadline = Instant::now() + Duration::from_secs(20);
        while let Err(why) = tools.call("R", LIST, json!({})).await {
            assert!(Instant::now() < deadline, "R was never read: {why}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tools
    }

    async fn call(&self, by: &str, tool: &str, args: Value) -> Result<String, String> {
        let tools = self.rig.schedules.owner_tools();
        match tools.call(by, tool, &args).await {
            Some(ToolOutcome::Ok(text)) => Ok(text),
            Some(ToolOutcome::Err(why)) => Err(why),
            other => panic!("{tool}: {other:?}"),
        }
    }

    async fn done(&self, by: &str, tool: &str, args: Value) -> Value {
        let done = self.call(by, tool, args.clone()).await;
        let text = done.unwrap_or_else(|why| panic!("{by} {tool} {args}: {why}"));
        serde_json::from_str(&text).unwrap()
    }

    async fn create(&self, by: &str, args: Value) -> String {
        let created = self.done(by, CREATE, args).await;
        created["id"].as_str().unwrap().to_string()
    }

    async fn stored(&self) -> Value {
        json!(self.rig.schedules.list().await.unwrap().0)
    }

    async fn listed(&self, by: &str) -> BTreeSet<String> {
        let listed = self.done(by, LIST, json!({})).await;
        let listed = listed["schedules"].as_array().unwrap().iter();
        let id = |one: &Value| one["id"].as_str().unwrap().to_string();
        listed.map(id).collect()
    }
}

fn set(ids: &[String]) -> BTreeSet<String> {
    ids.iter().cloned().collect()
}

fn target(schedule: &Value) -> Value {
    let of = [
        "machine",
        "machineName",
        "session",
        "cwd",
        "agentId",
        "agentName",
        "model",
    ];
    of.iter().map(|key| schedule[*key].clone()).collect()
}

#[test]
fn the_tools_are_given_in_this_order() {
    let tools = given(&Weak::new());
    let names: Vec<&str> = tools.iter().map(|tool| tool.name()).collect();
    assert_eq!(names, [LIST, CREATE, UPDATE, DELETE, CONTROL, REPORT]);
    assert!(tools.iter().all(|tool| tool.auto_allow()));
}

#[test]
fn only_a_session_a_schedule_opened_is_given_the_report() {
    for opened_by_schedule in [false, true] {
        let ctx = ToolContext {
            session: "S".to_string(),
            cwd: "/work".into(),
            data_dir: "/data".into(),
            opened_by_schedule,
        };
        for tool in given(&Weak::new()) {
            let expected = opened_by_schedule || tool.name() != REPORT;
            assert_eq!(tool.is_given(&ctx), expected, "{}", tool.name());
        }
    }
}

#[tokio::test]
async fn a_tool_of_another_part_is_not_known_here() {
    let rig = Rig::start().await;
    let tools = rig.schedules.owner_tools();
    assert_eq!(tools.call("L", "create_worker", &json!({})).await, None);
}

#[tokio::test]
async fn a_schedule_opens_sessions_in_a_folder() {
    let tools = Tools::start().await;
    let created = tools.done("L", CREATE, in_folder()).await;
    let expected = json!({
        "id": created["id"], "name": "Daily work", "task": "Run the daily-work skill.",
        "cron": "0 7 * * *", "at": null, "nextAt": START + 15 * HOUR,
        "machine": "local", "machineName": "OFFICE-PC", "session": null, "cwd": "/work",
        "agentId": "A1", "agentName": "Claude", "model": null,
        "script": null, "scriptMinutes": 5,
        "paused": null, "now": null, "lastCheck": null, "lastRun": null,
    });
    assert_eq!(created, expected);
    assert_eq!(tools.stored().await, json!([expected]));
    let listed = tools.done("L", LIST, json!({})).await;
    assert_eq!(listed, json!({ "schedules": [expected] }));
}

#[tokio::test]
async fn a_schedule_wakes_the_session_that_made_it() {
    let tools = Tools::start().await;
    for (by, machine, name) in [
        ("L", "local", "OFFICE-PC"),
        ("W", "local", "OFFICE-PC"),
        ("P", "m1", "box"),
    ] {
        let created = tools.done(by, CREATE, for_me()).await;
        let expected = json!([machine, name, by, null, null, null, null]);
        assert_eq!(target(&created), expected);
        assert_eq!(created["script"], json!(["uv", "run", "poll.py"]));
        assert_eq!(created["scriptMinutes"], 7);
    }
}

#[tokio::test]
async fn a_single_time_is_kept_as_it_was_given() {
    let tools = Tools::start().await;
    let once = with(&for_me(), json!({"cron": null, "at": "2027-01-15T18:00"}));
    let created = tools.done("L", CREATE, once).await;
    assert_eq!(created["cron"], Value::Null);
    assert_eq!(created["at"], "2027-01-15T18:00");
    assert_eq!(created["nextAt"], START + 2 * HOUR);
}

#[tokio::test]
async fn without_a_machine_and_an_agent_those_of_the_caller_are_taken() {
    let tools = Tools::start().await;
    let plain = with(&in_folder(), json!({"agent": null}));
    let created = tools.done("L", CREATE, plain.clone()).await;
    let here = json!(["local", "OFFICE-PC", null, "/work", "A2", "Codex", null]);
    assert_eq!(target(&created), here);

    let plain = with(&plain, json!({"folder": "~/a b&c"}));
    let created = tools.done("R", CREATE, plain).await;
    let there = json!(["m1", "box", null, "/home/me/a b", "B2", "agy", null]);
    assert_eq!(target(&created), there);
    let asked = tools.there.seen_at("/api/dirs");
    let asked: Vec<_> = asked.iter().map(|seen| seen.query.as_deref()).collect();
    assert_eq!(asked, [Some("path=~%2Fa%20b%26c")]);
}

#[tokio::test]
async fn the_machine_name_of_the_list_can_be_given_back() {
    let tools = Tools::start().await;
    let on = |machine: &Value| with(&in_folder(), json!({"machine": machine, "model": "big"}));
    for name in ["box", "OFFICE-PC"] {
        let first = tools.create("L", on(&json!(name))).await;
        let listed = tools.done("L", LIST, json!({})).await;
        let listed = listed["schedules"].as_array().unwrap();
        let first = listed.iter().find(|one| one["id"] == *first).unwrap();
        let second = tools.done("X", CREATE, on(&first["machineName"])).await;
        assert_eq!(target(&second), target(first));
        assert_eq!(second["machineName"], name);
        assert_eq!(second["model"], "big");
    }
}

const SESSION_OR_FOLDER: &str = "Give \"session\" or \"folder\", not both.";
const CRON_OR_AT: &str = "Give \"cron\" or \"at\", not both.";
const GO_WITH_FOLDER: &str =
    "\"machine\", \"agent\" and \"model\" go with \"folder\", not with \"session\".";
const BAD_SCRIPT: &str = "\"script\" must be a list of strings: the program and its arguments.";
const BAD_MINUTES: &str = "\"scriptMinutes\" must be a whole number, 1 or more.";

fn wrong_for_both() -> Vec<(Value, &'static str)> {
    vec![
        (
            json!({"cron": "0 7 * * *", "at": "2027-01-16T18:00"}),
            CRON_OR_AT,
        ),
        (
            json!({"cron": "@daily"}),
            "\"cron\" has 5 fields: minute hour day month weekday. The shortest time between two runs is 1 minute.",
        ),
        (
            json!({"cron": "61 * * * *"}),
            "\"cron\" has a part this Hub can't read: \"61\".",
        ),
        (json!({"cron": "0 0 30 2 *"}), "\"cron\" never comes."),
        (
            json!({"cron": null, "at": "tomorrow"}),
            "\"at\" must look like 2027-01-02T18:00.",
        ),
        (
            json!({"cron": null, "at": "2027-01-15T16:00"}),
            "\"at\" is already over.",
        ),
        (json!({"cron": 5}), "\"cron\" must be a string."),
        (
            json!({"name": " "}),
            "\"name\" must say what to call the schedule.",
        ),
        (
            json!({"name": "字".repeat(201)}),
            "\"name\" can be at most 200 characters.",
        ),
        (
            json!({"task": ""}),
            "\"task\" must say what the agent is to do.",
        ),
        (
            json!({"session": "L", "folder": "/work"}),
            SESSION_OR_FOLDER,
        ),
        (
            json!({"folder": null, "agent": null, "session": "gone"}),
            "No such session in list_sessions.",
        ),
        (
            json!({"folder": null, "agent": null, "session": "Z"}),
            "No such session in list_sessions.",
        ),
        (
            json!({"folder": null, "agent": null, "session": "L", "machine": "box"}),
            GO_WITH_FOLDER,
        ),
        (
            json!({"folder": null, "agent": "Claude", "session": "L"}),
            GO_WITH_FOLDER,
        ),
        (
            json!({"folder": null, "agent": null, "session": "L", "model": "big"}),
            GO_WITH_FOLDER,
        ),
        (json!({"script": []}), BAD_SCRIPT),
        (json!({"script": [" "]}), BAD_SCRIPT),
        (json!({"script": "uv run"}), BAD_SCRIPT),
        (json!({"script": ["uv", 1]}), BAD_SCRIPT),
        (json!({"scriptMinutes": 0}), BAD_MINUTES),
        (json!({"scriptMinutes": 1.5}), BAD_MINUTES),
        (json!({"scriptMinutes": "5"}), BAD_MINUTES),
        (
            json!({"machine": "moon"}),
            "There is no machine named \"moon\". There are: OFFICE-PC, box, laptop.",
        ),
        (
            json!({"agent": "Grok"}),
            "There is no agent named \"Grok\" on OFFICE-PC. It has: Claude, Codex.",
        ),
        (json!({"machine": "laptop"}), "laptop is offline."),
        (json!({"folder": "/missing"}), "That folder does not exist."),
        (
            json!({"folder": "/missing", "machine": "box"}),
            "That folder does not exist.",
        ),
    ]
}

#[tokio::test]
async fn a_wrong_schedule_is_not_made_and_says_why() {
    let tools = Tools::start().await;
    let only_when_new = [
        (
            json!({"name": null}),
            "\"name\" must say what to call the schedule.",
        ),
        (
            json!({"task": null}),
            "\"task\" must say what the agent is to do.",
        ),
        (json!({"cron": null}), CRON_OR_AT),
        (json!({"folder": null, "agent": null}), SESSION_OR_FOLDER),
        (json!({"folder": null}), SESSION_OR_FOLDER),
    ];
    for (wrong, why) in wrong_for_both().into_iter().chain(only_when_new) {
        let args = with(&in_folder(), wrong.clone());
        let refused = tools.call("L", CREATE, args).await;
        assert_eq!(refused, Err(why.to_string()), "{wrong}");
    }
    assert_eq!(tools.stored().await, json!([]));
}

#[tokio::test]
async fn a_wrong_change_is_not_made_and_says_why() {
    let tools = Tools::start().await;
    let in_folder = tools.create("L", in_folder()).await;
    let in_session = tools.create("L", for_me()).await;
    let before = tools.stored().await;
    for (wrong, why) in wrong_for_both() {
        let args = with(&wrong, json!({"schedule": in_folder}));
        let refused = tools.call("L", UPDATE, args).await;
        assert_eq!(refused, Err(why.to_string()), "{wrong}");
    }
    for of_a_folder in ["machine", "agent", "model"] {
        let args = json!({"schedule": in_session, of_a_folder: "box"});
        let refused = tools.call("L", UPDATE, args).await;
        assert_eq!(refused, Err(GO_WITH_FOLDER.to_string()), "{of_a_folder}");
    }
    let bad = json!({"schedule": in_folder, "action": "stop"});
    let refused = tools.call("L", CONTROL, bad).await;
    let why = "\"action\" must be \"run\", \"pause\" or \"resume\".";
    assert_eq!(refused, Err(why.to_string()));
    assert_eq!(tools.stored().await, before);
}

#[tokio::test]
async fn a_change_leaves_the_rest_as_it_was() {
    let tools = Tools::start().await;
    let args = with(&in_folder(), json!({"model": "big", "script": ["a"]}));
    let before = tools.done("L", CREATE, args).await;
    let update = async |change: Value| {
        let args = with(&change, json!({"schedule": before["id"]}));
        tools.done("L", UPDATE, args).await
    };
    assert_eq!(update(json!({})).await, before);
    let renamed = with(&before, json!({"name": "Nightly", "scriptMinutes": 9}));
    let change = json!({"name": "Nightly", "scriptMinutes": 9});
    assert_eq!(update(change).await, renamed);
    let changed = update(json!({"script": null, "task": "Less."})).await;
    assert_eq!(changed["script"], Value::Null);
    assert_eq!(changed["task"], "Less.");

    let once = update(json!({"at": "2027-01-15T18:00"})).await;
    assert_eq!(
        (&once["cron"], &once["at"]),
        (&Value::Null, &json!("2027-01-15T18:00"))
    );
    let again = update(json!({"cron": "0 7 * * *"})).await;
    assert_eq!(
        (&again["cron"], &again["at"]),
        (&json!("0 7 * * *"), &Value::Null)
    );

    let moved = update(json!({"folder": "/other"})).await;
    let expected = json!(["local", "OFFICE-PC", null, "/other", "A1", "Claude", "big"]);
    assert_eq!(target(&moved), expected);
    let moved = update(json!({"machine": "box"})).await;
    let expected = json!(["m1", "box", null, "/home/me/a b", "B1", "Claude", "big"]);
    assert_eq!(target(&moved), expected);
    let moved = update(json!({"agent": "agy", "model": "small"})).await;
    let expected = json!(["m1", "box", null, "/home/me/a b", "B2", "agy", "small"]);
    assert_eq!(target(&moved), expected);
    let moved = update(json!({"session": "me"})).await;
    let expected = json!(["local", "OFFICE-PC", "L", null, null, null, null]);
    assert_eq!(target(&moved), expected);
    let moved = update(json!({"folder": "/work"})).await;
    let expected = json!(["local", "OFFICE-PC", null, "/work", "A2", "Codex", null]);
    assert_eq!(target(&moved), expected);
}

#[tokio::test]
async fn another_agent_does_not_get_the_model_of_the_one_before() {
    let tools = Tools::start().await;
    let args = with(&in_folder(), json!({"model": "big"}));
    let id = tools.create("L", args).await;
    let update = async |change: Value| {
        let args = with(&change, json!({"schedule": id}));
        target(&tools.done("L", UPDATE, args).await)
    };
    let of_codex =
        |model: Value| json!(["local", "OFFICE-PC", null, "/work", "A2", "Codex", model]);
    let changed = update(json!({"agent": "Codex"})).await;
    assert_eq!(changed, of_codex(Value::Null));
    let changed = update(json!({"agent": "Codex", "model": "small"})).await;
    assert_eq!(changed, of_codex(json!("small")));
    let changed = update(json!({"folder": "/work"})).await;
    assert_eq!(changed, of_codex(json!("small")));
}

#[tokio::test]
async fn a_paused_schedule_stays_paused_when_it_is_changed() {
    let tools = Tools::start().await;
    let id = tools.create("L", in_folder()).await;
    let paused = tools.rig.schedules.pause(&id, "The folder is gone.").await;
    assert!(paused.unwrap());
    let why = json!({"why": "The folder is gone."});
    for change in [json!({"cron": "0 17 * * *"}), json!({"task": "Less."})] {
        let args = with(&change, json!({"schedule": id}));
        let changed = tools.done("L", UPDATE, args).await;
        assert_eq!(
            (&changed["paused"], &changed["nextAt"]),
            (&why, &Value::Null)
        );
    }
    tools.rig.clock.advance(DAY);
    assert_eq!(tools.rig.waits().await, []);

    let resume = json!({"schedule": id, "action": "resume"});
    let resumed = tools.done("L", CONTROL, resume).await;
    assert_eq!(resumed["paused"], Value::Null);
    assert_eq!(resumed["nextAt"], START + DAY + HOUR);
    assert_eq!(tools.rig.waits().await, []);
    tools.rig.clock.advance(HOUR);
    assert_eq!(tools.rig.waits().await, [(START + DAY + HOUR, false)]);
}

#[tokio::test]
async fn a_schedule_is_run_paused_and_deleted() {
    let tools = Tools::start().await;
    let id = tools.create("L", in_folder()).await;
    let control = async |action: &str| {
        let args = json!({"schedule": id, "action": action});
        tools.done("X", CONTROL, args).await
    };
    assert_eq!(control("run").await["id"], id);
    assert_eq!(tools.rig.waits().await, [(START, true)]);
    assert_eq!(control("pause").await["paused"], json!({ "why": null }));
    let deleted = tools.call("X", DELETE, json!({"schedule": id})).await;
    assert_eq!(deleted, Ok("Deleted.".to_string()));
    assert_eq!(tools.stored().await, json!([]));
}

#[tokio::test]
async fn a_worker_only_reaches_its_own_team() {
    let tools = Tools::start().await;
    let waking = |session: &str| with(&for_me(), json!({"session": session}));
    let of_a_worker =
        "A worker can only schedule for itself, its lead and the other workers of its lead.";
    let mut own = Vec::new();
    for session in ["me", "L", "V", "P"] {
        own.push(tools.create("W", waking(session)).await);
    }
    for args in [waking("X"), waking("Z"), waking("gone"), in_folder()] {
        let refused = tools.call("W", CREATE, args.clone()).await;
        assert_eq!(refused, Err(of_a_worker.to_string()), "{args}");
    }
    let mut others = vec![tools.create("X", waking("X")).await];
    others.push(tools.create("Z", waking("me")).await);
    others.push(tools.create("L", in_folder()).await);

    assert_eq!(tools.listed("W").await, set(&own));
    assert_eq!(tools.listed("P").await, set(&own));
    assert_eq!(tools.listed("Z").await, set(&others[1..2]));
    let everything = [own.clone(), others.clone()].concat();
    assert_eq!(tools.listed("L").await, set(&everything));

    let before = tools.stored().await;
    for id in others.iter().map(String::as_str).chain(["gone"]) {
        for (tool, args) in [
            (UPDATE, json!({"schedule": id, "name": "Mine"})),
            (UPDATE, json!({"schedule": id, "cron": "wrong"})),
            (DELETE, json!({"schedule": id})),
            (CONTROL, json!({"schedule": id, "action": "run"})),
        ] {
            let refused = tools.call("W", tool, args).await;
            let why = "No such schedule in list_schedules.";
            assert_eq!(refused, Err(why.to_string()), "{tool} {id}");
        }
    }
    for change in [json!({"session": "X"}), json!({"folder": "/work"})] {
        let args = with(&change, json!({"schedule": own[0]}));
        let refused = tools.call("W", UPDATE, args).await;
        assert_eq!(refused, Err(of_a_worker.to_string()), "{change}");
    }
    assert_eq!(tools.stored().await, before);

    let renamed = json!({"schedule": own[1], "name": "Mine"});
    assert_eq!(tools.done("V", UPDATE, renamed).await["name"], "Mine");
    for id in &own {
        let deleted = tools.call("W", DELETE, json!({"schedule": id})).await;
        assert_eq!(deleted, Ok("Deleted.".to_string()));
    }
    assert_eq!(tools.listed("L").await, set(&others));
}

#[tokio::test]
async fn a_session_this_hub_does_not_know_gets_nothing() {
    let tools = Tools::start().await;
    let refused = tools.call("gone", LIST, json!({})).await;
    let why = "This session is not in the list of the Hub that runs its team.";
    assert_eq!(refused, Err(why.to_string()));
}

#[tokio::test]
async fn a_schedule_that_takes_too_long_to_check_is_not_made_later() {
    let folders = FakeFolders {
        never_answers: true,
    };
    let tools = Tools::with(folders).await;
    tokio::time::pause();
    let refused = tools.call("L", CREATE, in_folder()).await;
    let why = "It is not known whether that was done. Check list_schedules before you try again.";
    assert_eq!(refused, Err(why.to_string()));
    tokio::time::resume();
    assert_eq!(tools.stored().await, json!([]));
}
