//! Probes the core every 5 s from a thread of its own (with its own small runtime, never the
//! core's).

use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};

use hub_core::probe;

use crate::core::CoreHandle;
use crate::core_policy::{PROBE_INTERVAL, PROBE_TIMEOUT};
use crate::shared::Shared;
use crate::status::Kind;

fn run(shared: Arc<Shared>, _core: CoreHandle, wake: Receiver<()>) {
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            shared.log(&format!("watchdog cannot start a runtime: {e}"));
            return;
        }
    };
    loop {
        match wake.recv_timeout(PROBE_INTERVAL) {
            Ok(()) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if shared.is_quitting() {
            return;
        }
        let Some(bound) = shared.status.bound() else {
            continue;
        };
        let answer = rt.block_on(probe(
            &shared.platform,
            bound.port,
            PROBE_TIMEOUT,
            &shared.data_dir,
        ));
        if shared.is_quitting() {
            return;
        }
        if let hub_core::Probe::Running(_) = answer {
            shared.status.core_answered(bound.generation);
            shared.set_kind(Kind::Running);
        }
    }
}

pub fn start(shared: Arc<Shared>, core: CoreHandle) {
    let Some(wake) = shared.take_wake_receiver() else {
        return;
    };
    let spawned = std::thread::Builder::new()
        .name("watchdog".to_string())
        .spawn({
            let shared = shared.clone();
            move || run(shared, core, wake)
        });
    if let Err(e) = spawned {
        shared.log(&format!("cannot start the watchdog: {e}"));
    }
}
