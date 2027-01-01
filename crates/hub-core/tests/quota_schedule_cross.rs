#![cfg(feature = "test-hooks")]

mod common;

use common::live::*;
use common::quota::*;
use hub_core::clock::Clock;
use serde_json::{Value, json};

#[test]
fn a_browser_connecting_reads_quota() {
    let c = quota_core(|_| {});
    let agent = add_agent(&c, None, "work");
    write_quotas(&c, json!({ &agent: {"quota": quota(1500)} }));
    first_session(&c, &agent);

    std::thread::sleep(QUIET);
    assert_eq!(entry(&c, &agent).unwrap()["quota"], Value::Null);
    assert!(quota_lines(&c).is_empty(), "{:?}", quota_lines(&c));

    let mut socket = browser(&c);
    let sent = until(&mut socket, |e| e["type"] == "agent.quota")
        .pop()
        .unwrap();
    assert_eq!(
        sent["data"],
        json!({"agentId": agent, "quota": quota(1500), "updatedAt": c.clock.now(),
               "error": null})
    );
    assert_eq!(
        wait_lines(&c, 1),
        [format!("quota {agent} claude connect ok")]
    );

    close(socket);
    let _socket = browser(&c);
    assert_eq!(
        wait_lines(&c, 2),
        [
            format!("quota {agent} claude connect ok"),
            format!("quota {agent} claude connect ok"),
        ]
    );
}
