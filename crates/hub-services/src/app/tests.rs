use serde_json::{Value, json};

use super::*;
use crate::service::{Service, jira};
use crate::testing::one_service::{CLIENT_SECRET, OneService, app_with_secret, own_app};
use crate::testing::{Reply, Step};

fn app(client_id: &str, client_secret: Option<&str>) -> OwnApp {
    OwnApp {
        client_id: client_id.to_string(),
        client_secret: client_secret.map(|secret| Secret(secret.to_string())),
    }
}

#[test]
fn which_secrets_are_valid() {
    let longest = "a".repeat(200);
    for (text, secret) in [
        ("me", "me"),
        (" \tme\n", "me"),
        (CLIENT_SECRET, CLIENT_SECRET),
        (&longest, &longest),
    ] {
        let read = valid_client_secret(text).unwrap();
        assert_eq!(read.0, secret);
    }
    let too_long = "a".repeat(201);
    for text in ["", " \n", &too_long, "12 34", "12\u{7f}34", "12中文"] {
        let refused = valid_client_secret(text).unwrap_err();
        assert_eq!(refused.status.as_u16(), 400, "{text}");
        assert_eq!(
            refused.message,
            "The client secret must be 1 to 200 letters, digits or symbols, without spaces."
        );
    }
}

#[test]
fn the_client_secret_is_kept() {
    let mut one = OneService::with_app_secret();
    let bus = one.services().0.bus.upgrade().unwrap();
    let before = bus.seq();

    assert_eq!(one.enter("12.34", None), Err(NotSet::NoClientSecret));
    assert_eq!((one.kept_app(), bus.seq()), (None, before));

    one.enter("12.34", Some("first")).unwrap();
    let first = Some(app("12.34", Some("first")));
    assert_eq!((one.kept_app(), bus.seq()), (first.clone(), before + 1));

    one.enter("12.34", Some("first")).unwrap();
    one.enter("12.34", None).unwrap();
    assert_eq!(one.enter("56.78", None), Err(NotSet::NoClientSecret));
    assert_eq!((one.kept_app(), bus.seq()), (first, before + 1));

    one.enter("12.34", Some("second")).unwrap();
    assert_eq!(bus.seq(), before + 2);
    one.core.restart();
    assert_eq!(one.kept_app(), Some(app("12.34", Some("second"))));
}

#[test]
fn only_whether_there_is_a_secret_is_told() {
    let told = |service: Service, kept: Option<OwnApp>| {
        let known = Known {
            app: kept,
            ..Known::default()
        };
        let slot = Slot::new(service, Known::default());
        serde_json::to_value(slot.app(&known)).unwrap()
    };
    let expected = |client_id: Option<&str>, has_secret: Option<bool>| json!({ "hint": "There.", "clientId": client_id, "hasSecret": has_secret });
    let needs_secret = || app_with_secret(jira());
    let id = Some("12.34");
    assert_eq!(told(jira(), None), Value::Null);
    assert_eq!(
        told(own_app(jira()), Some(app("12.34", None))),
        expected(id, None)
    );
    assert_eq!(told(needs_secret(), None), expected(None, Some(false)));
    assert_eq!(
        told(needs_secret(), Some(app("12.34", None))),
        expected(id, Some(false))
    );
    assert_eq!(
        told(needs_secret(), Some(app("12.34", Some(CLIENT_SECRET)))),
        expected(id, Some(true))
    );
}

#[test]
fn connect_needs_the_secret_too() {
    let one = OneService::with_app_secret();
    for kept in [None, Some(app("12.34", None))] {
        lock(&one.slot().known).app = kept;
        assert_eq!(one.connect(), Err(SignInError::NoClientIdAndSecret));
    }
    assert!(one.fake.seen(Step::Probe).is_empty());
}

#[test]
fn signing_in_with_the_secret() {
    let one = OneService::with_app_secret();
    one.enter("12.34", Some(CLIENT_SECRET)).unwrap();
    let url = one.connect().unwrap();
    assert!(!url.contains("client_secret"), "{url}");
    one.enter("56.78", Some("another")).unwrap();
    one.come_back(&url).unwrap();
    let form = &one.fake.seen(Step::Exchange)[0].body;
    assert_eq!(form["client_id"], "12.34");
    assert_eq!(form["client_secret"], CLIENT_SECRET);

    let one = OneService::start(|fake| own_app(fake.service()));
    one.enter("12.34", None).unwrap();
    one.sign_in();
    let form = &one.fake.seen(Step::Exchange)[0].body;
    assert_eq!(form["client_id"], "12.34");
    assert!(form.get("client_secret").is_none());
}

#[test]
fn a_wrong_client_secret() {
    let one = OneService::with_app_secret();
    one.enter("12.34", Some("wrong")).unwrap();
    let url = one.connect().unwrap();
    let reply = json!({ "error": "incorrect_client_credentials" });
    one.fake.answer_next(Step::Exchange, Reply::Result(reply));
    assert_eq!(one.come_back(&url), Err(SignInError::WrongClientIdOrSecret));
    assert_eq!(one.kept_app(), Some(app("12.34", Some("wrong"))));
    assert_eq!(one.slot().sign_in(), None);

    one.enter("12.34", Some(CLIENT_SECRET)).unwrap();
    one.sign_in();
    assert!(lock(&one.slot().known).is_connected());
}

#[test]
fn which_client_ids_are_valid() {
    let longest = "a".repeat(200);
    for (text, client_id) in [("12.34", "12.34"), (" \t56.78\n", "56.78")] {
        assert_eq!(valid_client_id(text).unwrap(), client_id);
    }
    assert_eq!(valid_client_id(&longest).unwrap(), longest);
    let too_long = "a".repeat(201);
    for text in [
        "",
        " \n",
        &too_long,
        "12 34",
        "12\t34",
        "12.34中文",
        "12\u{7f}34",
    ] {
        let refused = valid_client_id(text).unwrap_err();
        assert_eq!(refused.status.as_u16(), 400, "{text}");
        assert_eq!(
            refused.message,
            "The Client ID must be 1 to 200 letters, digits or symbols, without spaces."
        );
    }
}

#[test]
fn the_client_id_is_kept() {
    let mut one = OneService::with_own_app();
    assert_eq!((one.kept_app(), one.told()), (None, 0));
    for (at, client_id) in ["12.34", "56.78"].into_iter().enumerate() {
        one.enter(client_id, None).unwrap();
        assert_eq!(one.kept_app(), Some(app(client_id, None)));
        assert_eq!(one.told(), at as u64 + 1);
    }
    one.core.restart();
    assert_eq!(one.kept_app(), Some(app("56.78", None)));
}

#[test]
fn the_client_id_stays_while_connected() {
    let one = OneService::with_own_app();
    one.enter("56.78", None).unwrap();
    one.sign_in_and_list();
    let before = one.told();
    assert_eq!(one.enter("12.34", None), Err(NotSet::Connected));
    assert_eq!(one.kept_app(), Some(app("56.78", None)));
    assert_eq!(one.told(), before);

    one.end_sign_in();
    one.enter("12.34", None).unwrap();
    assert_eq!(one.kept_app(), Some(app("12.34", None)));
}

#[test]
fn connect_needs_the_client_id() {
    let one = OneService::with_own_app();
    assert_eq!(one.connect(), Err(SignInError::NoClientId));
    assert!(one.fake.seen(Step::Probe).is_empty());
}
