use base64::Engine;

use crate::SshError;

#[cfg(test)]
mod tests;

/// `arch` is the remote's own word: `x86_64`, `aarch64`; on Windows `AMD64`, `ARM64`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteOs {
    Linux { arch: String },
    Windows { build: u32, arch: String },
}

pub(crate) const DETECT_LINE: &str = "echo hub-detect %OS% $PSHOME";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    Sh,
    PowerShell,
    Detect,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteCmd {
    form: Form,
    text: String,
}

impl RemoteCmd {
    /// The remote login shell may be fish or zsh: it only has to read one quoted word.
    pub fn sh(template: &'static str) -> RemoteCmd {
        RemoteCmd {
            form: Form::Sh,
            text: template.to_string(),
        }
    }

    /// With `-EncodedCommand` neither cmd nor PowerShell expands anything in it.
    pub fn powershell(template: &'static str) -> RemoteCmd {
        RemoteCmd {
            form: Form::PowerShell,
            text: template.to_string(),
        }
    }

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

    pub fn port(self, name: &'static str, value: u16) -> RemoteCmd {
        self.fill(name, &value.to_string())
    }

    pub fn pid(self, name: &'static str, value: u32) -> RemoteCmd {
        self.fill(name, &value.to_string())
    }

    pub fn url(self, name: &'static str, value: &str) -> Result<RemoteCmd, SshError> {
        let ok = |c: char| c.is_ascii_alphanumeric() || matches!(c, ':' | '/' | '.' | '_' | '-');
        if value.is_empty() || !value.chars().all(ok) {
            return Err(SshError::InvalidTarget);
        }
        Ok(self.fill(name, value))
    }

    pub fn line(self, name: &'static str, value: &str) -> Result<RemoteCmd, SshError> {
        let ok = |c: char| {
            c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=' | '@' | '.' | '_' | '-' | ' ')
        };
        if value.is_empty() || !value.chars().all(ok) {
            return Err(SshError::InvalidTarget);
        }
        Ok(self.fill(name, value))
    }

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
