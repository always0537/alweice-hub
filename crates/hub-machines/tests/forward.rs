#![cfg(feature = "testing")]

mod common;

use common::machines::connect_to;

#[test]
fn this_cores_sign_in_comes_first() {
    let a = common::start();
    let b = common::start();
    connect_to(&a, "m1", &b);
    let r = a.get("/api/machines/m1/api/hub");
    assert_eq!((r.status, r.code().as_str()), (403, "NO_PASSWORD"));
    a.set_password(common::live::PASSWORD);
    let r = a.get("/api/machines/m1/api/hub");
    assert_eq!((r.status, r.code().as_str()), (401, "UNAUTHORIZED"));
    let cookie = common::sign_in(&a);
    let r = a.req(
        "GET",
        "/api/machines/m1/api/hub",
        &[("Cookie", &cookie)],
        None,
    );
    assert_eq!(r.status, 200, "{}", r.body);
}
