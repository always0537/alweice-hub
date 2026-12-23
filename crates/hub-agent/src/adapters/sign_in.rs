//! Runs a CLI's own sign-in command that prints a link and reads a code from stdin.
//!
//! As little as possible of what the CLI prints is relied on: the first `https://` link, and
//! that a CLI which goes on after a code it cannot use says something on stderr. What it says
//! is not looked at: there are several such sentences, and they change with the CLI. Whether
//! the sign-in worked is the exit code alone. It can end with 0 although no code was sent: the
//! CLI may open a browser on its own machine, and the user can finish there.

use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::{ChildStdin, Command};
use tokio::time::Instant;

use super::kill_on_drop::KillOnDrop;
use crate::quota::strip_controls;
use crate::sign_in::{SignInError, SignInIo, SignInStep};

#[cfg(test)]
pub(super) mod testing;
#[cfg(test)]
mod tests;

/// How long after its start a CLI may take to give the link.
pub(super) const LINK_LIMIT: Duration = Duration::from_secs(60);

/// How long a CLI that says why it refuses a code may take to end after that. One that still
/// runs then waits for another code.
pub(super) const REFUSAL_LIMIT: Duration = Duration::from_secs(1);

/// Bytes kept of the end of stdout and of stderr each.
const KEEP_BYTES: usize = 64 * 1024;

const READ_BYTES: usize = 8 * 1024;

const SCHEME: &str = "https://";

/// Runs `cmd` until it ends, or until `link_limit` has passed without a link. With
/// `refusal_limit`, a line on stderr after a code, and the CLI still running that much later,
/// is a [`SignInStep::IncompleteCode`], once for each code; `None` is for a CLI that ends on
/// any code it cannot use. Dropping the future ends the CLI and everything it started.
///
/// Must be polled on a thread that lives on (a Tokio worker): see `spawn_grouped_tied`.
pub(super) async fn run(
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
    // Where in the kept stderr the answer to the last code starts, until there is one.
    let mut answer_from: Option<usize> = None;
    let mut refused_at: Option<Instant> = None;
    loop {
        tokio::select! {
            // In this order: an exit beats the report of a refused code, and what stderr held
            // before a code is read before the code is written, so it is not taken for the
            // answer.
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
                        // The answer to an earlier code would now look like one to this.
                        refused_at = None;
                    }
                }
                // The CLI is ending; its exit code says how.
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

/// Writes some of `bytes`; `None` when that is no longer possible. Cancel-safe, as `write` is.
async fn write_some(stdin: &mut Option<ChildStdin>, bytes: &[u8]) -> Option<usize> {
    let n = stdin.as_mut()?.write(bytes).await.ok()?;
    (n > 0).then_some(n)
}

struct Output<R> {
    /// `None` once it has ended.
    pipe: Option<R>,
    /// The end of it. Bytes, not text: a read can end inside a character or a control sequence,
    /// so the text is made anew from all of it each time.
    kept: Vec<u8>,
}

impl<R: AsyncRead + Unpin> Output<R> {
    fn new(pipe: Option<R>) -> Output<R> {
        Output {
            pipe,
            kept: Vec::new(),
        }
    }

    /// Reads what there is, without waiting for a line end; never returns once the output has
    /// ended. Cancel-safe.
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

    /// Drops all but the last [`KEEP_BYTES`]; how many that were.
    fn trim(&mut self) -> usize {
        let extra = self.kept.len().saturating_sub(KEEP_BYTES);
        self.kept.drain(..extra);
        extra
    }
}

fn plain_text(output: &[u8]) -> String {
    strip_controls(&String::from_utf8_lossy(output))
}

/// Whether `output` has a finished line that is not blank.
fn has_text_line(output: &[u8]) -> bool {
    let text = plain_text(output);
    text.rsplit_once('\n')
        .is_some_and(|(lines, _)| !lines.trim().is_empty())
}

/// The first `https://` link in `output`. Only one with whitespace after it: without, the rest
/// of it may still be on its way. No other scheme, because the web app makes it a link.
fn find_link(output: &[u8]) -> Option<String> {
    plain_text(output)
        .split_inclusive(char::is_whitespace)
        .filter_map(|word| word.strip_suffix(char::is_whitespace))
        .find(|word| word.len() > SCHEME.len() && word.starts_with(SCHEME))
        .map(str::to_string)
}
