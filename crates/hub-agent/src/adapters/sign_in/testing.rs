//! What the sign-in tests of the runner and of each adapter share: a home folder and a PATH of
//! their own, and a sign-in that runs while the test looks on.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hub_platform::testing::{CliScript, read_recording, write_failing_cli, write_recording_cli};
use tempfile::TempDir;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::session::AgentCtx;
use crate::sign_in::{SignInError, SignInIo, SignInStep};
use crate::{AgentEnv, AgentKind};

/// How long a test waits for a process to do something. Windows PowerShell, which runs the fake
/// CLI there, can take seconds to start on a busy machine.
pub const WAIT: Duration = Duration::from_secs(30);

/// A temporary home folder, and an empty `bin` that is the whole PATH, so no real CLI is found.
pub struct Fake {
    pub dir: TempDir,
    pub home: PathBuf,
    pub bin: PathBuf,
}

impl Fake {
    pub fn new() -> Fake {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        Fake { dir, home, bin }
    }

    pub fn cli(&self, kind: &dyn AgentKind, script: &CliScript) -> PathBuf {
        write_recording_cli(&self.bin, kind.executable(), script).unwrap()
    }

    pub fn env(&self) -> AgentEnv {
        AgentEnv {
            home: self.home.clone(),
            search_path: Some(self.bin.clone().into_os_string()),
        }
    }

    pub fn sign_in(&self, kind: &'static dyn AgentKind, dir: Option<&Path>) -> Running {
        let env = self.env();
        let dir = dir.map(Path::to_path_buf);
        Running::start(|io| async move {
            let ctx = AgentCtx {
                env: &env,
                dir: dir.as_deref(),
            };
            kind.sign_in(ctx, io).await
        })
    }
}

/// A sign-in in a task of its own.
pub struct Running {
    pub steps: mpsc::UnboundedReceiver<SignInStep>,
    pub codes: mpsc::UnboundedSender<String>,
    task: JoinHandle<Result<(), SignInError>>,
}

impl Running {
    pub fn start<F>(sign_in: impl FnOnce(SignInIo) -> F) -> Running
    where
        F: Future<Output = Result<(), SignInError>> + Send + 'static,
    {
        let (step_tx, steps) = mpsc::unbounded_channel();
        let (codes, code_rx) = mpsc::unbounded_channel();
        let task = tokio::spawn(sign_in(SignInIo {
            steps: step_tx,
            codes: code_rx,
        }));
        Running { steps, codes, task }
    }

    pub async fn step(&mut self) -> SignInStep {
        tokio::time::timeout(WAIT, self.steps.recv())
            .await
            .expect("a step in time")
            .expect("a step before the end")
    }

    pub fn send(&self, code: &str) {
        self.codes.send(code.to_string()).unwrap();
    }

    /// The result, and the steps not taken with [`Running::step`].
    pub async fn end(mut self) -> (Result<(), SignInError>, Vec<SignInStep>) {
        let result = tokio::time::timeout(WAIT, &mut self.task)
            .await
            .expect("the end in time")
            .unwrap();
        let mut rest = Vec::new();
        while let Ok(step) = self.steps.try_recv() {
            rest.push(step);
        }
        (result, rest)
    }

    /// Drops the sign-in's future where it is.
    pub async fn cancel(self) {
        self.task.abort();
        assert!(self.task.await.unwrap_err().is_cancelled());
    }
}

pub fn is_alive(pid: u32) -> bool {
    hub_platform::native().is_alive(pid)
}

/// Waits for `pid` to be gone. The fakes sleep for 60 seconds or wait for stdin, so one gone
/// within 10 was ended.
pub async fn assert_gone(pid: u32) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while is_alive(pid) {
        assert!(Instant::now() < deadline, "{pid} still runs");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Which account folder a sign-in of `kind` makes: the default one, and only when there is a
/// CLI to sign in with.
pub async fn check_folders(kind: &'static dyn AgentKind) {
    let fake = Fake::new();
    let default = kind.default_dir(&fake.home);
    let missing = fake.dir.path().join("missing");

    let (result, _) = fake.sign_in(kind, None).end().await;
    assert_eq!(result, Err(SignInError::CliNotFound));
    assert!(!default.exists());

    // How the sign-in of a CLI that only exits ends is not what this is about.
    write_failing_cli(&fake.bin, kind.executable(), "bye", 0).unwrap();
    let _ = fake.sign_in(kind, Some(&missing)).end().await;
    assert!(!missing.exists());
    assert!(!default.exists());

    let _ = fake.sign_in(kind, None).end().await;
    assert!(default.is_dir());

    std::fs::remove_dir(&default).unwrap();
    std::fs::write(&default, "a file").unwrap();
    let (result, _) = fake.sign_in(kind, None).end().await;
    assert_eq!(result, Err(SignInError::Start));
}

/// Cancels a sign-in of `kind` at its first step; `script` must get there and then wait.
pub async fn check_dropping(kind: &'static dyn AgentKind, script: CliScript) {
    let fake = Fake::new();
    let script = CliScript {
        grandchild: true,
        ..script
    };
    let cli = fake.cli(kind, &script);
    let mut running = fake.sign_in(kind, None);
    running.step().await;
    let recording = read_recording(&cli).unwrap();
    let pids = [recording.pid, recording.grandchild_pid.unwrap()];
    assert!(pids.into_iter().all(is_alive));
    running.cancel().await;
    for pid in pids {
        assert_gone(pid).await;
    }
}
