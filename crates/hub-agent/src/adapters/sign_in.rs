//! Runs a CLI's own sign-in command that prints a link and reads a code from stdin.
//!
//! As little as possible of what the CLI prints is relied on: the first `https://` link, and
//! the one sentence that says a code was incomplete. Whether the sign-in worked is the exit
//! code alone. It can end with 0 although no code was sent: the CLI may open a browser on its
//! own machine, and the user can finish there.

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

/// Bytes kept of the end of stdout and of stderr each.
const KEEP_BYTES: usize = 64 * 1024;

const READ_BYTES: usize = 8 * 1024;

const SCHEME: &str = "https://";

/// Runs `cmd` until it ends, or until `link_limit` has passed without a link. `incomplete` is
/// what the CLI prints to stderr when it wants the rest of a code. Dropping the future ends the
/// CLI and everything it started.
///
/// Must be polled on a thread that lives on (a Tokio worker): see `spawn_grouped_tied`.
pub(super) async fn run(
    mut cmd: Command,
    incomplete: Option<&str>,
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
    loop {
        tokio::select! {
            // Not the end of stdout: a browser the CLI opened may hold that for hours.
            status = child.wait() => {
                return match status.ok().and_then(|s| s.code()) {
                    Some(0) => Ok(()),
                    _ if code_written => Err(SignInError::CodeRejected),
                    code => Err(SignInError::Ended { code }),
                };
            }
            () = stdout.read() => {}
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
                }
                // The CLI is ending; its exit code says how.
                None => {
                    stdin = None;
                    to_write.clear();
                }
            },
            () = tokio::time::sleep_until(deadline), if !link_sent => {
                return Err(SignInError::NoLink);
            }
        }

        if !link_sent
            && let Some(url) =
                find_link(&stdout.kept.bytes).or_else(|| find_link(&stderr.kept.bytes))
        {
            let _ = io.steps.send(SignInStep::PasteCode { url });
            link_sent = true;
        }
        stdout.kept.trim(None);
        if let Some(sentence) = incomplete {
            for _ in 0..stderr.kept.count_new(sentence) {
                let _ = io.steps.send(SignInStep::IncompleteCode);
            }
        }
        stderr.kept.trim(incomplete);
    }
}

/// Writes some of `bytes`; `None` when that is no longer possible. Cancel-safe, as `write` is.
async fn write_some(stdin: &mut Option<ChildStdin>, bytes: &[u8]) -> Option<usize> {
    let n = stdin.as_mut()?.write(bytes).await.ok()?;
    (n > 0).then_some(n)
}

/// One of the CLI's outputs.
struct Output<R> {
    /// `None` once it has ended.
    pipe: Option<R>,
    kept: Kept,
}

impl<R: AsyncRead + Unpin> Output<R> {
    fn new(pipe: Option<R>) -> Output<R> {
        Output {
            pipe,
            kept: Kept::default(),
        }
    }

    /// Reads what there is, without waiting for a line end; never returns once the output has
    /// ended. Cancel-safe.
    async fn read(&mut self) {
        if let Some(pipe) = self.pipe.as_mut() {
            self.kept.bytes.reserve(READ_BYTES);
            match pipe.read_buf(&mut self.kept.bytes).await {
                Ok(n) if n > 0 => return,
                _ => self.pipe = None,
            }
        }
        std::future::pending().await
    }
}

/// The end of an output. Bytes, not text: a read can end inside a character or a control
/// sequence, so the text is made anew from all of it each time.
#[derive(Default)]
struct Kept {
    bytes: Vec<u8>,
    /// How many times the looked-for sentence is in `bytes` and was counted before.
    counted: usize,
}

impl Kept {
    fn count(&self, sentence: &str) -> usize {
        plain_text(&self.bytes).matches(sentence).count()
    }

    /// How many times `sentence` was printed since the last call.
    fn count_new(&mut self, sentence: &str) -> usize {
        let now = self.count(sentence);
        let new = now.saturating_sub(self.counted);
        self.counted = now;
        new
    }

    /// Drops all but the last [`KEEP_BYTES`]. `sentence` is the one [`Kept::count_new`] counts:
    /// those dropped here must not hide later ones.
    fn trim(&mut self, sentence: Option<&str>) {
        let Some(extra) = self.bytes.len().checked_sub(KEEP_BYTES).filter(|&n| n > 0) else {
            return;
        };
        self.bytes.drain(..extra);
        self.counted = sentence.map_or(0, |s| self.count(s));
    }
}

fn plain_text(output: &[u8]) -> String {
    strip_controls(&String::from_utf8_lossy(output))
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
