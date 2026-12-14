use base64::Engine;

use crate::SshError;

#[cfg(test)]
mod tests;

/// The remote machine's system, as `detect_os` found it. `arch` is the remote's own word
/// (`uname -m`: `x86_64`, `aarch64`; Windows `PROCESSOR_ARCHITECTURE`: `AMD64`, `ARM64`); the
/// caller decides what it supports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteOs {
    Linux { arch: String },
    Windows { build: u32, arch: String },
}

/// See [`RemoteCmd::detect`].
pub(crate) const DETECT_LINE: &str = "echo hub-detect %OS% $PSHOME";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    Sh,
    PowerShell,
    /// [`RemoteCmd::detect`]: sent as it is.
    Detect,
}

/// A command for the remote machine: a template written in the program, with `{name}`
/// placeholders that only the checked methods below fill in. There is no way to put free text
/// in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteCmd {
    form: Form,
    text: String,
}

impl RemoteCmd {
    /// A POSIX sh template; sent as `sh -c '<template>'`, so the remote user's login shell (fish,
    /// zsh, ...) only has to read one quoted word.
    pub fn sh(template: &'static str) -> RemoteCmd {
        RemoteCmd {
            form: Form::Sh,
            text: template.to_string(),
        }
    }

    /// A PowerShell template; sent as `-EncodedCommand`, so neither cmd nor PowerShell as the
    /// remote's default shell expands anything in it.
    pub fn powershell(template: &'static str) -> RemoteCmd {
        RemoteCmd {
            form: Form::PowerShell,
            text: template.to_string(),
        }
    }

    /// The one command `detect_os` sends before it knows the remote shell, so it is sent as it
    /// is: no `sh -c`, no `-EncodedCommand`, and nothing can be filled in (the fill methods
    /// panic on it). sh prints `hub-detect %OS%`, cmd `hub-detect Windows_NT $PSHOME`,
    /// PowerShell three lines: `hub-detect`, `%OS%` and its `$PSHOME` folder.
    pub fn detect() -> RemoteCmd {
        RemoteCmd {
            form: Form::Detect,
            text: DETECT_LINE.to_string(),
        }
    }

    fn fill(mut self, name: &'static str, value: &str) -> RemoteCmd {
        assert!(
            self.form != Form::Detect,
            "the detect command takes no parameters"
        );
        let placeholder = format!("{{{name}}}");
        assert!(
            self.text.contains(&placeholder),
            "the template has no {placeholder}"
        );
        self.text = self.text.replace(&placeholder, value);
        self
    }

    /// A number needs no quoting in either shell. Panics when the template has no `{name}`.
    pub fn port(self, name: &'static str, value: u16) -> RemoteCmd {
        self.fill(name, &value.to_string())
    }

    /// As [`RemoteCmd::port`].
    pub fn pid(self, name: &'static str, value: u32) -> RemoteCmd {
        self.fill(name, &value.to_string())
    }

    /// Replaces `{name}` with a URL made only of `A-Z a-z 0-9 : / . _ -`; anything else is
    /// [`SshError::InvalidTarget`].
    pub fn url(self, name: &'static str, value: &str) -> Result<RemoteCmd, SshError> {
        let ok = |c: char| c.is_ascii_alphanumeric() || matches!(c, ':' | '/' | '.' | '_' | '-');
        if value.is_empty() || !value.chars().all(ok) {
            return Err(SshError::InvalidTarget);
        }
        Ok(self.fill(name, value))
    }

    /// Replaces `{name}` with one line of a public key file, made only of
    /// `A-Z a-z 0-9 + / = @ . _ -` and spaces; anything else is [`SshError::InvalidTarget`].
    pub fn line(self, name: &'static str, value: &str) -> Result<RemoteCmd, SshError> {
        let ok = |c: char| {
            c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=' | '@' | '.' | '_' | '-' | ' ')
        };
        if value.is_empty() || !value.chars().all(ok) {
            return Err(SshError::InvalidTarget);
        }
        Ok(self.fill(name, value))
    }

    /// The one argument given to `ssh` after the destination.
    pub fn to_ssh_arg(&self) -> String {
        match self.form {
            Form::Detect => self.text.clone(),
            Form::Sh => format!("sh -c '{}'", self.text.replace('\'', r"'\''")),
            Form::PowerShell => {
                let utf16: Vec<u8> = self
                    .text
                    .encode_utf16()
                    .flat_map(|unit| unit.to_le_bytes())
                    .collect();
                let encoded = base64::engine::general_purpose::STANDARD.encode(utf16);
                format!("powershell -NoProfile -NonInteractive -EncodedCommand {encoded}")
            }
        }
    }
}
