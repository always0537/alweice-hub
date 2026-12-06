//! Probes the core every 5 s from a thread of its own (with its own small runtime, never the
//! core's): a core that refuses is restarted; a core that hangs makes the whole app restart
//! itself (ADR-031), since a task stuck in a synchronous loop cannot be stopped from outside.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::Duration;

use hub_core::probe;
use tauri::{AppHandle, Manager};

use crate::core::CoreHandle;
use crate::core_policy::{
    PROBE_INTERVAL, PROBE_TIMEOUT, ProbeCounter, Verdict, classify, is_healthy,
    may_restart_for_hang,
};
use crate::shared::Shared;
use crate::status::Kind;
use crate::{tray, window};

/// The arguments of the copy that replaces this one after a hang.
pub fn restart_args(
    pid: u32,
    started_at: &str,
    hang_restarts: u32,
    port: Option<u16>,
) -> Vec<String> {
    let mut args = vec![
        "--resume".to_string(),
        "--after-pid".to_string(),
        format!("{pid}:{started_at}"),
        "--hang-restarts".to_string(),
        hang_restarts.to_string(),
    ];
    if let Some(port) = port {
        args.push("--port".to_string());
        args.push(port.to_string());
    }
    args
}

/// Ends this process without Tauri's normal exit: a hung thread could keep that from finishing.
/// The tray icon goes first, or Windows would show it until the mouse passes over it.
fn exit_now(app: &AppHandle, shared: &Shared) -> ! {
    let (done_tx, done_rx) = channel();
    let handle = app.clone();
    if app
        .run_on_main_thread(move || {
            tray::remove(&handle, &handle.state::<Arc<Shared>>());
            let _ = done_tx.send(());
        })
        .is_ok()
    {
        let _ = done_rx.recv_timeout(Duration::from_secs(1));
    }
    shared.platform.processes.terminate_self()
}

fn restart_app(app: &AppHandle, shared: &Shared, hang_restarts: u32) {
    let window_open = window::is_open(app);
    shared.update_record(|r| r.window_open = window_open);
    shared.log(&format!(
        "hang detected, restarting app hang-restarts={hang_restarts}"
    ));
    let pid = std::process::id();
    let started_at = shared
        .platform
        .processes
        .start_time(pid)
        .map(hub_core::time::format_time)
        .unwrap_or_else(hub_core::time::now);
    let args = restart_args(pid, &started_at, hang_restarts, shared.launch.port);
    match shared.platform.processes.spawn_detached(&shared.exe, &args) {
        Ok(_) => exit_now(app, shared),
        Err(e) => {
            shared.log(&format!("cannot start a new copy: {e}"));
            shared.set_kind(Kind::StartFailed);
        }
    }
}

fn run(app: AppHandle, shared: Arc<Shared>, core: CoreHandle, wake: Receiver<()>) {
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
    let mut counter = ProbeCounter::default();
    let mut generation = 0;
    let mut hang_restarts = shared.launch.hang_restarts;
    let mut exhausted = false;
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
        if bound.generation != generation {
            counter = ProbeCounter::default();
            generation = bound.generation;
        }
        let answer = rt.block_on(probe(
            &shared.platform,
            bound.port,
            PROBE_TIMEOUT,
            &shared.data_dir,
        ));
        if shared.is_quitting() {
            return;
        }
        // The core restarted while the probe ran; the answer is about the old one.
        if shared.status.bound().map(|b| b.generation) != Some(generation) {
            continue;
        }
        let since_bound = bound.since.elapsed();
        match counter.observe(classify(&answer), since_bound) {
            Verdict::Answered => {
                shared.status.core_answered(generation);
                shared.set_kind(Kind::Running);
                if is_healthy(true, since_bound) {
                    shared.status.with_restarts(|r| r.healthy());
                    hang_restarts = 0;
                }
            }
            Verdict::Wait => {}
            Verdict::RestartCore => core.restart(),
            Verdict::Hung if may_restart_for_hang(hang_restarts) => {
                restart_app(&app, &shared, hang_restarts + 1);
            }
            Verdict::Hung => {
                if !exhausted {
                    exhausted = true;
                    shared.log("hang restarts exhausted");
                }
                shared.set_kind(Kind::StartFailed);
            }
        }
    }
}

pub fn start(app: &AppHandle, shared: Arc<Shared>, core: CoreHandle) {
    let Some(wake) = shared.take_wake_receiver() else {
        return;
    };
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("watchdog".to_string())
        .spawn({
            let shared = shared.clone();
            move || run(app, shared, core, wake)
        });
    if let Err(e) = spawned {
        shared.log(&format!("cannot start the watchdog: {e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_arguments() {
        assert_eq!(
            restart_args(5151, "2026-12-20T08:00:00.000Z", 2, Some(7813)),
            [
                "--resume",
                "--after-pid",
                "5151:2026-12-20T08:00:00.000Z",
                "--hang-restarts",
                "2",
                "--port",
                "7813"
            ]
        );
        let args = restart_args(5151, "2026-12-20T08:00:00.000Z", 1, None);
        let parsed = crate::launch::parse(&args);
        assert_eq!(parsed.intent, crate::launch::Intent::Resume);
        assert_eq!(parsed.hang_restarts, 1);
        assert_eq!(parsed.after_pid.unwrap().pid, 5151);
        assert!(parsed.ignored.is_empty());
    }
}
