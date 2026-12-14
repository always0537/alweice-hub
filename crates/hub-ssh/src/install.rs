//! Putting the hub's public key on a machine: the remote commands, and which ssh can do the
//! password login (`SSH_ASKPASS_REQUIRE` came with OpenSSH 8.4).

use crate::{RemoteCmd, RemoteOs, SshError};

#[cfg(test)]
mod tests;

/// Linux: appended to `~/.ssh/authorized_keys` unless the same line is there (a last line
/// without a line end gets one first); the folder and file are made private when new.
const LINUX: &str = "umask 077; mkdir -p ~/.ssh && touch ~/.ssh/authorized_keys && \
f=~/.ssh/authorized_keys; grep -qxF '{key}' \"$f\" && exit 0; \
if [ -s \"$f\" ] && [ -n \"$(tail -c 1 \"$f\")\" ]; then echo >> \"$f\"; fi; \
printf '%s\\n' '{key}' >> \"$f\"";

/// Windows: an account in Administrators (S-1-5-32-544, checked by SID, so any system language
/// works) reads `%ProgramData%\ssh\administrators_authorized_keys`, which must then be left to
/// SYSTEM and Administrators only; any other account its own `.ssh\authorized_keys`. Appended
/// unless the same line is there; nothing else in the file changes.
const WINDOWS: &str = r#"$ErrorActionPreference = 'Stop'
$key = '{key}'
$me = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
$admin = $me.IsInRole([Security.Principal.SecurityIdentifier]'S-1-5-32-544')
if ($admin) {
    $file = Join-Path $env:ProgramData 'ssh\administrators_authorized_keys'
} else {
    $dir = Join-Path $env:USERPROFILE '.ssh'
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    $file = Join-Path $dir 'authorized_keys'
}
$lines = @()
if (Test-Path -LiteralPath $file) { $lines = @(Get-Content -LiteralPath $file) }
if ($lines -notcontains $key) {
    $text = $key + "`r`n"
    if ((Test-Path -LiteralPath $file) -and (Get-Item -LiteralPath $file).Length -gt 0) {
        if (-not [IO.File]::ReadAllText($file).EndsWith("`n")) { $text = "`r`n" + $text }
    }
    [IO.File]::AppendAllText($file, $text, (New-Object Text.UTF8Encoding $false))
}
if ($admin) {
    icacls $file /inheritance:r /grant '*S-1-5-18:F' /grant '*S-1-5-32-544:F' | Out-Null
    if ($LASTEXITCODE -ne 0) { exit 1 }
}"#;

/// The command that adds `public_key` (one line of `id_ed25519.pub`) for the login account.
pub(crate) fn add_key_command(os: &RemoteOs, public_key: &str) -> Result<RemoteCmd, SshError> {
    let template = match os {
        RemoteOs::Linux { .. } => RemoteCmd::sh(LINUX),
        RemoteOs::Windows { .. } => RemoteCmd::powershell(WINDOWS),
    };
    template.line("key", public_key.trim())
}

/// `(major, minor)` of what `ssh -V` prints (`OpenSSH_9.6p1 Ubuntu-...`,
/// `OpenSSH_for_Windows_9.5p2, LibreSSL 3.8.2`).
pub(crate) fn openssh_version(text: &str) -> Option<(u32, u32)> {
    let rest = &text[text.find("OpenSSH_")? + "OpenSSH_".len()..];
    let rest = rest.strip_prefix("for_Windows_").unwrap_or(rest);
    let (major, rest) = rest.split_once('.')?;
    let minor: String = rest.chars().take_while(char::is_ascii_digit).collect();
    Some((major.parse().ok()?, minor.parse().ok()?))
}

/// Whether this ssh can take a password from askpass with no terminal.
pub(crate) fn has_askpass_require(text: &str) -> bool {
    openssh_version(text).is_some_and(|v| v >= (8, 4))
}
