use std::io::{self, BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::os;

const POLL: Duration = Duration::from_millis(10);

/// The group is killed as soon as the process exits, before it is reaped, so its id cannot have
/// been reused: a grandchild that still holds the pipe (a `.cmd`'s children) would keep this
/// waiting.
pub fn first_line(mut cmd: Command, timeout: Duration) -> Option<String> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    os::prepare_group(&mut cmd);
    let deadline = Instant::now() + timeout;
    let mut child = cmd.spawn().ok()?;
    let group = os::ProcessGroup::attach(&child);
    let stdout = child.stdout.take();

    let (tx, rx) = mpsc::channel();
    if let Some(stdout) = stdout {
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            let first = reader.read_line(&mut line).ok().map(|_| line);
            let _ = tx.send(first);
            // Keep the pipe drained so the process never blocks on a full pipe.
            let _ = io::copy(&mut reader, &mut io::sink());
        });
    }

    let exited = loop {
        match os::has_exited(&mut child) {
            Ok(true) => break true,
            Ok(false) if Instant::now() < deadline => std::thread::sleep(POLL),
            _ => break false,
        }
    };
    if let Ok(group) = &group {
        group.kill();
    }
    if !exited {
        let _ = child.kill();
    }
    let succeeded = child.wait().is_ok_and(|s| s.success());
    if !exited || !succeeded {
        return None;
    }
    let wait = deadline
        .saturating_duration_since(Instant::now())
        .max(Duration::from_millis(500));
    let line = rx.recv_timeout(wait).ok().flatten()?;
    let line = line.trim();
    (!line.is_empty()).then(|| line.to_string())
}
