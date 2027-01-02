use hub_base::store::open_partial;
use hub_base::testing::part_env;
use hub_base::{BaseHooks, Db};
use serde_json::{Value, json};

use super::*;
use crate::Hooks;
use crate::errors::SignInError;
use crate::secret::Secret;
use crate::service::jira;
use crate::settings::{Setting, Switch};
use crate::sign_in::Returned;
use crate::status::ServiceState;
use crate::testing::one_service::{BROWSER, CLIENT_SECRET, ORIGIN, OneService};
use crate::testing::{FakeService, Step, migrations, state_of};

fn named(id: &str) -> Service {
    Service {
        id: id.to_string(),
        ..jira()
    }
}

#[test]
fn each_service_has_an_account_from_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let start = |ids: &[&str]| {
        let db = Db::new(open_partial(dir.path(), &migrations()).unwrap());
        let (env, _) = part_env(dir.path(), None, db, BaseHooks::default());
        let hooks = Hooks {
            services: Some(ids.iter().map(|id| named(id)).collect()),
            ..Hooks::default()
        };
        let services = runtime.block_on(Services::start(&env, &hooks)).unwrap();
        let slots = services.slots().into_iter();
        let kept = slots.map(|slot| (slot.service.id.clone(), lock(&slot.known).account.clone()));
        kept.collect::<Vec<_>>()
    };
    let first = start(&["jira", "wiki"]);
    assert_eq!(first.len(), 2);
    for (service, account) in &first {
        let expected = Account {
            id: account.id.clone(),
            name: "main".to_string(),
            about: String::new(),
            starts_on: true,
            signed_in_once: false,
        };
        assert_eq!(*account, expected, "{service}");
        assert!(account.id.len() == 32 && account.id.bytes().all(|b| b.is_ascii_hexdigit()));
    }
    assert_ne!(first[0].1.id, first[1].1.id);
    assert_eq!(start(&["jira", "wiki"]), first);

    let more = start(&["jira", "new", "wiki"]);
    assert_eq!([&more[0], &more[2]], [&first[0], &first[1]]);
    assert_eq!(
        (more[1].0.as_str(), more[1].1.name.as_str()),
        ("new", "main")
    );
    assert_eq!(start(&["jira", "new", "wiki"]), more);
}

fn described(name: &str, about: &str) -> Described {
    Described::valid(name, about).unwrap()
}

fn add(one: &OneService, name: &str) -> Result<Arc<Slot>, NotSet> {
    let (services, described) = (one.services(), described(name, "For work"));
    one.core
        .rt
        .block_on(services.add_account("jira", described))
}

fn describe(one: &OneService, slot: &Arc<Slot>, name: &str, about: &str) -> Result<(), NotSet> {
    let (services, described) = (one.services(), described(name, about));
    one.core
        .rt
        .block_on(services.describe_account(slot, described))
}

fn remove(one: &OneService, slot: &Arc<Slot>) -> Result<(), NotSet> {
    let services = one.services();
    one.core.rt.block_on(services.remove_account(slot))
}

fn names(one: &OneService) -> Vec<String> {
    let status = one.services().status().into_iter();
    status.map(|account| account.name).collect()
}

fn told_and_changed(one: &OneService) -> (u64, u64) {
    (one.told(), *one.services().changed().borrow())
}

fn view(slot: &Slot) -> Value {
    serde_json::to_value(slot.view()).unwrap()
}

fn set_tool(one: &OneService, slot: &Slot, setting: Setting) {
    let set = [("getJiraIssue".to_string(), setting)].into();
    let services = one.services();
    one.core
        .rt
        .block_on(services.set_tools(&slot.id, set))
        .unwrap();
}

#[test]
fn which_names_and_notes_are_valid() {
    for name in ["work", "a", "A-b_9", &"x".repeat(20)] {
        assert_eq!(described(name, "").name, name);
    }
    let longest = "字".repeat(100);
    assert_eq!(described("work", &longest).about, longest);

    let characters = "Use up to 20 letters, digits, - and _.";
    let about_too_long = "Use up to 100 characters.";
    for (name, about, message) in [
        ("", "", "Enter a name."),
        (" \t", "", "Enter a name."),
        (&*"x".repeat(21), "", characters),
        ("my work", "", characters),
        (" work", "", characters),
        ("工作", "", characters),
        ("work", &*"字".repeat(101), about_too_long),
        ("work", "a\nb", about_too_long),
        ("work", "a\rb", about_too_long),
        ("work", "a\u{2028}b", about_too_long),
    ] {
        let refused = Described::valid(name, about).unwrap_err();
        let told = (refused.status.as_u16(), refused.message.as_str());
        assert_eq!(told, (400, message), "{name:?} {about:?}");
    }
}

#[test]
fn a_new_account_starts_with_the_settings_of_the_first() {
    let mut one = OneService::with_app_secret();
    one.enter("12.34", Some(CLIENT_SECRET)).unwrap();
    one.sign_in_and_list();
    set_tool(&one, &one.slot(), Setting::Ask);
    let before = told_and_changed(&one);
    let second = add(&one, "second").unwrap();
    assert_eq!(told_and_changed(&one), (before.0 + 1, before.1 + 1));
    let expected = json!({
        "id": second.id, "name": "second", "about": "For work", "startsOn": false,
        "app": { "hint": "There.", "clientId": "12.34", "hasSecret": true },
        "state": "off", "problem": null, "signedInAs": null, "sites": [], "listedAt": null,
        "listProblem": null, "tools": [], "switches": {},
    });
    assert_eq!(view(&second), expected);
    let kept = |one: &OneService, at: usize| {
        let slot = one.services().slots().remove(at);
        let known = lock(&slot.known);
        (known.setting("getJiraIssue"), known.app.clone())
    };
    assert_eq!(kept(&one, 1), kept(&one, 0));
    assert_eq!(kept(&one, 1).0, Setting::Ask);

    set_tool(&one, &one.slot(), Setting::Off);
    one.end_sign_in();
    one.enter("56.78", Some("another")).unwrap();
    add(&one, "third").unwrap();
    for _ in 0..2 {
        assert_eq!(names(&one), ["main", "second", "third"]);
        assert_eq!(kept(&one, 1).0, Setting::Ask);
        assert_eq!(kept(&one, 1).1.unwrap().client_id, "12.34");
        assert_eq!(kept(&one, 2), kept(&one, 0));
        one.core.restart();
    }
}

#[test]
fn an_account_goes_after_those_of_its_service() {
    let others = vec![named("wiki")];
    let one = OneService::start_with(Hooks::default(), others, FakeService::service);
    add(&one, "second").unwrap();
    let services = one.services().slots().into_iter();
    let services: Vec<_> = services.map(|slot| slot.service.id.clone()).collect();
    assert_eq!(services, ["jira", "jira", "wiki"]);
    let wiki = one.services().first_slot("wiki").unwrap();
    assert_eq!(describe(&one, &wiki, "second", ""), Ok(()));
}

#[test]
fn two_accounts_cannot_have_one_name() {
    let one = OneService::jira();
    let second = add(&one, "second").unwrap();
    let before = told_and_changed(&one);
    for name in ["main", "MAIN", "Second"] {
        assert_eq!(add(&one, name).err(), Some(NotSet::SameName), "{name}");
    }
    let same = describe(&one, &second, "Main", "");
    assert_eq!(same, Err(NotSet::SameName));
    assert_eq!(names(&one), ["main", "second"]);
    assert_eq!(one.count("service_accounts"), 2);
    assert_eq!(told_and_changed(&one), before);

    let services = one.services();
    let both = ["new", "New"].map(|name| services.add_account("jira", described(name, "")));
    let [a, b] = both;
    let (a, b) = one.core.rt.block_on(async { tokio::join!(a, b) });
    let refused: Vec<_> = [a, b].into_iter().filter_map(Result::err).collect();
    assert_eq!(refused, [NotSet::SameName]);
    assert_eq!(names(&one).len(), 3);
}

#[test]
fn a_new_name_changes_nothing_else() {
    let mut one = OneService::signed_in();
    set_tool(&one, &one.slot(), Setting::Ask);
    let mut expected = view(&one.slot());
    let sign_in = one.slot().sign_in();
    let before = told_and_changed(&one);
    describe(&one, &one.slot(), "MAIN", "The one of the company").unwrap();
    assert_eq!(told_and_changed(&one), (before.0 + 1, before.1 + 1));
    describe(&one, &one.slot(), "MAIN", "The one of the company").unwrap();
    assert_eq!(told_and_changed(&one), (before.0 + 1, before.1 + 1));
    expected["name"] = json!("MAIN");
    expected["about"] = json!("The one of the company");
    assert_eq!(view(&one.slot()), expected);
    assert_eq!(one.slot().sign_in(), sign_in);
    one.core.restart();
    assert_eq!(view(&one.slot()), expected);
}

const TABLES: [&str; 7] = [
    "service_sign_ins",
    "service_clients",
    "service_tools",
    "service_allowed",
    "service_agents",
    "service_projects",
    "service_apps",
];

fn fill_every_table(one: &OneService, account: &str) {
    let rows = format!(
        "INSERT OR REPLACE INTO service_sign_ins (account_id, client_id) VALUES ('{account}', 'x');
         INSERT INTO service_clients VALUES ('{account}', 'http://a', 'x');
         INSERT INTO service_tools VALUES ('{account}', 'a', 'off');
         INSERT INTO service_allowed VALUES ('local', 's1', '{account}', 'a');
         INSERT INTO service_agents (account_id, machine, agent, is_on)
             VALUES ('{account}', 'local', 'a1', 1);
         INSERT INTO service_projects VALUES ('{account}', 'local', 'p1', 'claude', 1);
         INSERT INTO service_apps VALUES ('{account}', '12.34', NULL);"
    );
    one.core.db().execute_batch(&rows).unwrap();
}

#[test]
fn removing_an_account_takes_all_of_it() {
    let mut one = OneService::jira();
    let second = add(&one, "second").unwrap().id.clone();
    let first = one.slot().id.clone();
    for account in [&first, &second] {
        fill_every_table(&one, account);
    }
    one.core.restart();
    let expired = one.services().slot(&second).unwrap();
    assert_eq!(one.services().status()[1].state, ServiceState::SignInAgain);
    let kept = view(&one.slot());
    let before = told_and_changed(&one);
    assert_eq!(remove(&one, &expired), Ok(()));
    assert_eq!(told_and_changed(&one), (before.0 + 1, before.1 + 1));
    for table in TABLES {
        let of = |account: &str| one.count(&format!("{table} WHERE account_id = '{account}'"));
        assert_eq!((of(&first), of(&second)), (1, 0), "{table}");
    }
    assert_eq!(one.count("service_accounts"), 1);
    assert_eq!(view(&one.slot()), kept);
    assert_eq!(remove(&one, &expired), Ok(()));
    assert_eq!(remove(&one, &one.slot()), Err(NotSet::LastAccount));
    assert_eq!(names(&one), ["main"]);

    let switch = Switch::Agent {
        agent: "a1".to_string(),
        on: true,
    };
    let services = one.services();
    let set = services.set_switch(&second, "local".to_string(), switch);
    assert_eq!(one.core.rt.block_on(set), Err(NotSet::NoAccount));
    assert_eq!(describe(&one, &expired, "x", ""), Err(NotSet::NoAccount));
}

#[test]
fn only_one_of_the_last_two_can_go() {
    let one = OneService::jira();
    let slots = [one.slot(), add(&one, "second").unwrap()];
    let services = one.services();
    let [a, b] = slots.each_ref().map(|slot| services.remove_account(slot));
    let (a, b) = one.core.rt.block_on(async { tokio::join!(a, b) });
    let refused: Vec<_> = [a, b].into_iter().filter_map(Result::err).collect();
    assert_eq!(refused, [NotSet::LastAccount]);
    assert_eq!(one.count("service_accounts"), 1);
}

#[test]
fn what_was_signed_in_once_goes_to_the_first_left() {
    let mut one = OneService::jira();
    let signed_in = add(&one, "second").unwrap();
    add(&one, "third").unwrap();
    one.sign_in_slot(&signed_in, &one.fake);
    assert_eq!(remove(&one, &signed_in), Err(NotSet::Connected));
    let services = one.services();
    one.core.rt.block_on(services.sign_out(&signed_in)).unwrap();
    remove(&one, &signed_in).unwrap();
    for _ in 0..2 {
        let once = one.services().slots().into_iter();
        let once = once.map(|slot| lock(&slot.known).account.signed_in_once);
        assert_eq!(once.collect::<Vec<_>>(), [true, false]);
        one.core.restart();
    }
}

#[test]
fn removing_while_its_sign_in_is_under_way() {
    let one = OneService::jira();
    let second = add(&one, "second").unwrap();
    let url = one.connect_to(&second, ORIGIN).unwrap();
    let services = one.services();
    let code = || Returned::Code(Secret(one.fake.authorize(&url)));
    let (slot, pending) = services.returned(&state_of(&url), BROWSER).unwrap();
    let held = one.fake.hold(Step::Exchange);
    let (finishing, finish_code) = (services.clone(), code());
    let finish = async move { finishing.finish(&slot, pending, None, finish_code).await };
    let finish = one.core.rt.spawn(finish);
    held.reached();
    let (removing, slot) = (services.clone(), second.clone());
    let removal = one
        .core
        .rt
        .spawn(async move { removing.remove_account(&slot).await });
    held.release();
    assert_eq!(one.core.rt.block_on(finish).unwrap(), Ok(()));
    let removed = one.core.rt.block_on(removal).unwrap();
    assert_eq!(removed, Err(NotSet::Connected));
    assert_eq!(names(&one), ["main", "second"]);

    one.core.rt.block_on(services.sign_out(&second)).unwrap();
    let url = one.connect_to(&second, ORIGIN).unwrap();
    let (slot, pending) = services.returned(&state_of(&url), BROWSER).unwrap();
    let exchanges = one.fake.seen(Step::Exchange).len();
    remove(&one, &second).unwrap();
    let code = Returned::Code(Secret(one.fake.authorize(&url)));
    let finish = services.finish(&slot, pending, None, code);
    assert_eq!(one.core.rt.block_on(finish), Err(SignInError::Over));
    assert_eq!(one.fake.seen(Step::Exchange).len(), exchanges);
    assert_eq!(one.connect_to(&second, ORIGIN), Err(SignInError::Over));
    for table in TABLES {
        assert_eq!(one.count(table), 0, "{table}");
    }
}

#[test]
fn removing_while_it_is_renewed() {
    let one = OneService::signed_in();
    add(&one, "second").unwrap();
    one.fake.expire();
    let held = one.fake.hold(Step::Renew);
    let call = one.call_apart();
    held.reached();
    assert_eq!(remove(&one, &one.slot()), Err(NotSet::Connected));
    held.release();
    one.core.rt.block_on(call).unwrap().unwrap();
    let newest = one.fake.newest_refresh_token();
    assert_eq!(one.kept_refresh_token(), Some(newest));
}
