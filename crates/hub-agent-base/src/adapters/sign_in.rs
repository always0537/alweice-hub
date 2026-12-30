//! What a CLI says changes with its version: only the first link and the exit code are relied on.
//! It can end with 0 although no code was sent: it may open a browser on its own machine.

use std::process::Stdio;
use std::time::Duration;

use hub_mask::strip_controls;
use hub_platform::KillOnDrop;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::{ChildStdin, Command};
use tokio::time::Instant;

use crate::sign_in::{SignInError, SignInIo, SignInStep};

#[cfg(any(test, feature = "testing"))]
pub mod testing;
#[cfg(test)]
mod tests;

pub const LINK_LIMIT: Duration = Duration::from_secs(60);

pub const REFUSAL_LIMIT: Duration = Duration::from_secs(1);

const KEEP_BYTES: usize = 64 * 1024;

const READ_BYTES: usize = 8 * 1024;

const SCHEME: &str = "https://";

/// Must be polled on a Tokio worker: on Linux the CLI ends with the thread that started it.
pub async fn run(
    mut cmd: Command,
    refusal_limit: Option<Duration>,
    mut io: SignInIo,
    link_limit: Duration,
) -> Result<(), SignInError> {
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let deadline = Instant::now() + link_limit;
    let (mut child, group) =
        hub_platform::spawn_grouped_tied(cmd).map_err(|_| SignInError::Start)?;
    let _group = KillOnDrop(group);
    let mut stdin = child.stdin.take();
    let mut stdout = Output::new(child.stdout.take());
    let mut stderr = Output::new(child.stderr.take());

    let mut link_sent = false;
    let mut codes_open = true;
    let mut to_write: Vec<u8> = Vec::new();
    let mut code_written = false;
    let mut answer_from: Option<usize> = None;
    let mut refused_at: Option<Instant> = None;
    loop {
        tokio::select! {
            biased;
            // Not the end of stdout: a browser the CLI opened may hold that for hours.
            status = child.wait() => {
                return match status.ok().and_then(|s| s.code()) {
                    Some(0) => Ok(()),
                    _ if code_written => Err(SignInError::CodeRejected),
                    code => Err(SignInError::Ended { code }),
                };
            }
            () = tokio::time::sleep_until(deadline), if !link_sent => {
                return Err(SignInError::NoLink);
            }
            () = tokio::time::sleep_until(refused_at.unwrap_or(deadline)),
                if refused_at.is_some() =>
            {
                let _ = io.steps.send(SignInStep::IncompleteCode);
                refused_at = None;
            }
            () = stderr.read() => {}
            code = io.codes.recv(), if codes_open => match code {
                Some(code) => {
                    to_write.extend(code.bytes().filter(|b| !matches!(b, b'\r' | b'\n')));
                    to_write.push(b'\n');
                }
                None => codes_open = false,
            },
            written = write_some(&mut stdin, &to_write), if !to_write.is_empty() => match written {
                Some(n) => {
                    to_write.drain(..n);
                    code_written = true;
                    if to_write.is_empty() {
                        answer_from = Some(stderr.kept.len());
                        refused_at = None;
                    }
                }
                None => {
                    stdin = None;
                    to_write.clear();
                }
            },
            () = stdout.read() => {}
        }

        if !link_sent && let Some(url) = find_link(&stdout.kept).or_else(|| find_link(&stderr.kept))
        {
            let _ = io.steps.send(SignInStep::PasteCode { url });
            link_sent = true;
        }
        if let Some(limit) = refusal_limit
            && let Some(from) = answer_from
            && has_text_line(&stderr.kept[from..])
        {
            refused_at = Some(Instant::now() + limit);
            answer_from = None;
        }
        stdout.trim();
        let dropped = stderr.trim();
        answer_from = answer_from.map(|from| from.saturating_sub(dropped));
    }
}

async fn write_some(stdin: &mut Option<ChildStdin>, bytes: &[u8]) -> Option<usize> {
    let n = stdin.as_mut()?.write(bytes).await.ok()?;
    (n > 0).then_some(n)
}

struct Output<R> {
    pipe: Option<R>,
    kept: Vec<u8>,
}

impl<R: AsyncRead + Unpin> Output<R> {
    fn new(pipe: Option<R>) -> Output<R> {
        Output {
            pipe,
            kept: Vec::new(),
        }
    }

    async fn read(&mut self) {
        if let Some(pipe) = self.pipe.as_mut() {
            self.kept.reserve(READ_BYTES);
            match pipe.read_buf(&mut self.kept).await {
                Ok(n) if n > 0 => return,
                _ => self.pipe = None,
            }
        }
        std::future::pending().await
    }

    fn trim(&mut self) -> usize {
        let extra = self.kept.len().saturating_sub(KEEP_BYTES);
        self.kept.drain(..extra);
        extra
    }
}

fn plain_text(output: &[u8]) -> String {
    strip_controls(&String::from_utf8_lossy(output))
}

fn has_text_line(output: &[u8]) -> bool {
    let text = plain_text(output);
    text.rsplit_once('\n')
        .is_some_and(|(lines, _)| !lines.trim().is_empty())
}

fn find_link(output: &[u8]) -> Option<String> {
    plain_text(output)
        .split_inclusive(char::is_whitespace)
        .filter_map(|word| word.strip_suffix(char::is_whitespace))
        .find(|word| word.len() > SCHEME.len() && word.starts_with(SCHEME))
        .map(str::to_string)
}
