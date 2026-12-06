//! The core, served in this process on a thread of its own with its own tokio runtime (ADR-030):
//! a hung core leaves Tauri's commands and the tray responsive.

use std::sync::Arc;
use std::sync::mpsc as std_mpsc;
use std::time::Duration;

use hub_core::{ServeError, ServeOptions, serve};
use hub_platform::DEFAULT_PORT;
use tokio::sync::mpsc;

use crate::shared::Shared;
use crate::status::Kind;

/// How long a stopping server may take before it is left behind.
pub const SHUTDOWN_WAIT: Duration = Duration::from_secs(3);

pub enum CoreCommand {
    /// The watchdog saw the core refuse connections.
    Restart,
    /// Stop serving and end the thread; the sender learns when the server has stopped.
    Quit(std_mpsc::Sender<()>),
}

#[derive(Clone)]
pub struct CoreHandle(mpsc::UnboundedSender<CoreCommand>);

impl CoreHandle {
    pub fn restart(&self) {
        let _ = self.0.send(CoreCommand::Restart);
    }

    /// Stops the core, waiting at most `SHUTDOWN_WAIT` (plus a little) for it.
    pub fn quit(&self) {
        let (tx, rx) = std_mpsc::channel();
        if self.0.send(CoreCommand::Quit(tx)).is_ok() {
            let _ = rx.recv_timeout(SHUTDOWN_WAIT + Duration::from_millis(500));
        }
    }
}

/// The port tried first: 7800, or HUB_TEST_DEFAULT_PORT in test builds.
pub fn default_port() -> u16 {
    #[cfg(feature = "test-hooks")]
    if let Some(port) = crate::hooks::default_port() {
        return port;
    }
    DEFAULT_PORT
}

fn options(shared: &Shared, port: u16) -> ServeOptions {
    ServeOptions {
        port,
        data_dir: shared.data_dir.clone(),
        // Any program or web page on this machine can reach 127.0.0.1; the app ends only
        // through Quit.
        allow_stop: false,
        update_check: false,
    }
}

/// Measured on Windows 11 (see hub-cli `run`): binding 127.0.0.1:<port> succeeds while another
/// program listens on 0.0.0.0:<port>, and the two then split loopback traffic. So a port that
/// accepts a connection is taken. Only connects; sends nothing.
fn taken(shared: &Shared, port: u16) -> bool {
    let connect = || {
        shared
            .platform
            .net
            .connect_loopback(port, Duration::from_secs(1))
    };
    !matches!(
        tokio::task::block_in_place(connect),
        Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused
    )
}

/// `--port`: only that port. Otherwise the default port, and a port the OS picks when something
/// holds it.
async fn bind(shared: &Arc<Shared>) -> Result<hub_core::RunningServer, String> {
    if let Some(port) = shared.launch.port {
        if taken(shared, port) {
            return Err(format!("cannot listen on port {port}: it is taken"));
        }
        return serve(options(shared, port), shared.platform.clone())
            .await
            .map_err(|e| format!("cannot listen on port {port}: {e}"));
    }
    let port = default_port();
    if !taken(shared, port) {
        match serve(options(shared, port), shared.platform.clone()).await {
            Ok(server) => return Ok(server),
            Err(ServeError::AddrInUse) => {}
            Err(e) => return Err(format!("cannot listen on port {port}: {e}")),
        }
    }
    shared.log(&format!("port {port} is taken; letting the system choose"));
    serve(options(shared, 0), shared.platform.clone())
        .await
        .map_err(|e| format!("cannot listen on a port the system chooses: {e}"))
}

/// Waits for a cancelled server to stop; one that does not within `SHUTDOWN_WAIT` is aborted, so
/// it lets go of its port before the next bind.
async fn stop_within(task: &mut tokio::task::JoinHandle<()>) {
    if tokio::time::timeout(SHUTDOWN_WAIT, &mut *task)
        .await
        .is_err()
    {
        task.abort();
        let _ = task.await;
    }
}

/// Waits `delay`, or less when Quit arrives. `true` when the thread must end.
async fn backoff(delay: Duration, rx: &mut mpsc::UnboundedReceiver<CoreCommand>) -> bool {
    let sleep = tokio::time::sleep(delay);
    tokio::pin!(sleep);
    loop {
        tokio::select! {
            () = &mut sleep => return false,
            cmd = rx.recv() => match cmd {
                Some(CoreCommand::Restart) => {}
                Some(CoreCommand::Quit(done)) => {
                    let _ = done.send(());
                    return true;
                }
                None => return true,
            },
        }
    }
}

async fn run(shared: Arc<Shared>, mut rx: mpsc::UnboundedReceiver<CoreCommand>) {
    let mut first = true;
    loop {
        if shared.is_quitting() {
            // Quit is on its way; answer it right away.
            if let Some(CoreCommand::Quit(done)) = rx.recv().await {
                let _ = done.send(());
            }
            return;
        }
        let was_restart = !first;
        first = false;
        let (answered, ran, reason) = match bind(&shared).await {
            Ok(server) => {
                shared.core_bound(server.port);
                let shutdown = server.shutdown.clone();
                let mut task = server.task;
                let reason = tokio::select! {
                    ended = &mut task => {
                        if ended.is_err_and(|e| e.is_panic()) { "panic" } else { "refused" }
                    }
                    cmd = rx.recv() => match cmd {
                        Some(CoreCommand::Restart) => {
                            shutdown.cancel();
                            stop_within(&mut task).await;
                            "refused"
                        }
                        Some(CoreCommand::Quit(done)) => {
                            shutdown.cancel();
                            stop_within(&mut task).await;
                            shared.core_unbound();
                            let _ = done.send(());
                            return;
                        }
                        None => return,
                    },
                };
                let (answered, ran) = shared.core_unbound();
                (answered, ran, Some(reason))
            }
            Err(message) => {
                shared.log(&format!("core {message}"));
                (false, None, None)
            }
        };
        if shared.is_quitting() {
            continue;
        }
        let (delay, failed) = shared.status.with_restarts(|r| {
            let delay = r.attempt_ended(was_restart, answered, ran);
            (delay, r.start_failed())
        });
        if let Some(reason) = reason {
            let failures = shared.status.with_restarts(|r| r.failures());
            shared.log(&format!("core restart reason={reason} failures={failures}"));
        }
        shared.set_kind(if failed {
            Kind::StartFailed
        } else {
            Kind::Stopped
        });
        if backoff(delay, &mut rx).await {
            return;
        }
    }
}

/// Starts the core thread.
pub fn start(shared: Arc<Shared>) -> CoreHandle {
    let (tx, rx) = mpsc::unbounded_channel();
    let spawned = std::thread::Builder::new().name("core".to_string()).spawn({
        let shared = shared.clone();
        move || {
            let rt = match tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_name("core-worker")
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    shared.log(&format!("core cannot start a runtime: {e}"));
                    shared.set_kind(Kind::StartFailed);
                    return;
                }
            };
            rt.block_on(run(shared, rx));
            // A request handler stuck in a test hook would make dropping the runtime wait
            // forever.
            rt.shutdown_background();
        }
    });
    if let Err(e) = spawned {
        shared.log(&format!("cannot start the core thread: {e}"));
        shared.set_kind(Kind::StartFailed);
    }
    CoreHandle(tx)
}
