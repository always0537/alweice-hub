use hub_base::store::open_partial;
use hub_base::testing::part_env;
use hub_base::{BaseHooks, Db};

use super::*;
use crate::Hooks;
use crate::service::jira;
use crate::testing::migrations;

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
