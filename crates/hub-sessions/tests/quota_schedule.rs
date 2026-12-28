//! When the quota service reads an agent's quota (DESIGN-17 C3) with no browser connected; the
//! tests with an event socket are in hub-core. Nothing here reads a real quota: every read goes
//! through the quota script (`Hooks::quota_script`).

#![cfg(feature = "testing")]

mod common;

use common::live::*;
use common::quota::*;
use serde_json::json;

/// PRD-58: a turn may run for long without telling how much is used, with nobody looking.
#[test]
fn a_working_agent_that_may_spend_extra_usage_is_read_without_a_browser() {
    let extra = |available| json!({"available": available, "spendingUntil": null});
    for available in [true, false] {
        let c = quota_core(|c| {
            c.hooks_mut().quota_idle = Some(IDLE);
            let mut known = quota(1500);
            known["extra"] = extra(available);
            let windows = known["groups"][0]["windows"].clone();
            let told = ev(
                "quota",
                json!({"windows": windows, "extra": extra(available)}),
            );
            write_script(c, live(json!({}), on_prompt(json!([told]))));
        });
        let agent = add_agent(&c, None, "work");
        let mut read = quota(1600);
        read["extra"] = extra(available);
        write_quotas(&c, json!({ &agent: {"quota": read} }));
        first_session(&c, &agent);
        if available {
            assert_eq!(
                wait_lines(&c, 1)[0],
                format!("quota {agent} claude busy ok")
            );
        } else {
            std::thread::sleep(QUIET);
            assert!(quota_lines(&c).is_empty(), "{:?}", quota_lines(&c));
        }
    }
}
