//! What the sign-in tests of the runner and of each adapter share: a sign-in that runs while
//! the test looks on.

use std::time::{Duration, Instant};

use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::sign_in::{SignInError, SignInIo, SignInStep};

/// How long a test waits for a process to do something. Windows PowerShell, which runs the fake
/// CLI there, can take seconds to start on a busy machine.
pub const WAIT: Duration = Duration::from_secs(30);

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
