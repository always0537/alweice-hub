//! `run`: the core in the foreground. This is also what the login item and `start` launch.

use std::any::Any;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use hub_core::files::{self, CoreFile};
use hub_core::{PROBE_TIMEOUT, Probe, ServeOptions, log, probe, serve, time, version};
use hub_platform::Platform;

use crate::out::{err, out};

/// A handler stuck forever must not keep `run` from exiting after a stop request.
const SHUTDOWN_WAIT: Duration = Duration::from_secs(3);

fn panic_message(payload: &(dyn Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".to_string())
}

fn write_record(platform: &Platform, data_dir: &std::path::Path, port: u16) {
    let pid = std::process::id();
    let started_at = match platform.processes.start_time(pid) {
        Some(t) => time::format_time(t),
        None => {
            log::append(
                platform,
                "core",
                "cannot read this process's start time; recording the current time",
            );
            time::now()
        }
    };
    let record = CoreFile {
        pid,
        port,
        started_at,
    };
    if let Err(e) = files::write_core_file(data_dir, &record) {
        log::append(platform, "core", &format!("cannot write core.json: {e}"));
    }
}

pub async fn run(platform: Arc<Platform>, data_dir: PathBuf, port: u16, update_check: bool) -> i32 {
    // Measured on Windows 11: binding 127.0.0.1:<port> succeeds while another program listens
    // on 0.0.0.0:<port>, and the two would then split loopback traffic. Anything that already
    // answers on 127.0.0.1:<port> means the port is taken.
    if probe(&platform, port, PROBE_TIMEOUT, &data_dir).await != Probe::Stopped {
        log::append(
            &platform,
            "core",
            &format!("port {port} already answers on 127.0.0.1; not listening"),
        );
        err(&format!("Port {port} is used by another program."));
        return 1;
    }
    let server = match serve(
        ServeOptions {
            port,
            data_dir: data_dir.clone(),
            allow_stop: true,
            update_check,
        },
        platform.clone(),
    )
    .await
    {
        Ok(server) => server,
        Err(e) => {
            log::append(
                &platform,
                "core",
                &format!("cannot listen on port {port}: {e}"),
            );
            err(&format!("Port {port} is used by another program."));
            return 1;
        }
    };
    let url = format!("http://127.0.0.1:{}", server.port);
    write_record(&platform, &data_dir, server.port);
    out(&format!(
        "Alweice Hub {} (pid {}): {url}",
        version(),
        std::process::id()
    ));

    let shutdown = server.shutdown.clone();
    let mut task = server.task;
    let ended = tokio::select! {
        () = platform.signals.wait_for_stop_signal() => None,
        () = shutdown.cancelled() => None,
        result = &mut task => Some(result),
    };
    let pid = std::process::id();
    match ended {
        // A task that ended after a stop request (the token is cancelled) stopped as asked.
        Some(result) if !shutdown.is_cancelled() => {
            let detail = match result {
                Err(e) if e.is_panic() => format!(": {}", panic_message(&*e.into_panic())),
                Err(e) => format!(": {e}"),
                Ok(()) => String::new(),
            };
            log::append(
                &platform,
                "core",
                &format!("server task ended unexpectedly{detail}"),
            );
            files::remove_core_file_if(&data_dir, pid);
            1
        }
        Some(_) => {
            files::remove_core_file_if(&data_dir, pid);
            log::append(&platform, "core", "stopped");
            0
        }
        None => {
            shutdown.cancel();
            let _ = tokio::time::timeout(SHUTDOWN_WAIT, &mut task).await;
            files::remove_core_file_if(&data_dir, pid);
            log::append(&platform, "core", "stopped");
            0
        }
    }
}
