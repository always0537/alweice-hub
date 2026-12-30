use crate::{RemoteCmd, RemoteOs, SshError};

#[cfg(test)]
mod tests;

const LINUX: &str = "umask 077; mkdir -p ~/.ssh && touch ~/.ssh/authorized_keys && \
f=~/.ssh/authorized_keys; grep -qxF '{key}' \"$f\" && exit 0; \
if [ -s \"$f\" ] && [ -n \"$(tail -c 1 \"$f\")\" ]; then echo >> \"$f\"; fi; \
printf '%s\\n' '{key}' >> \"$f\"";

/// For an account in Administrators sshd reads `administrators_authorized_keys`, which only
/// SYSTEM and Administrators may access. The SID works in any system language.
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

pub(crate) fn add_key_command(os: &RemoteOs, public_key: &str) -> Result<RemoteCmd, SshError> {
    let template = match os {
        RemoteOs::Linux { .. } => RemoteCmd::sh(LINUX),
        RemoteOs::Windows { .. } => RemoteCmd::powershell(WINDOWS),
    };
    template.line("key", public_key.trim())
}

/// `OpenSSH_9.6p1 Ubuntu-...` or `OpenSSH_for_Windows_9.5p2, LibreSSL 3.8.2`.
pub(crate) fn openssh_version(text: &str) -> Option<(u32, u32)> {
    let rest = &text[text.find("OpenSSH_")? + "OpenSSH_".len()..];
    let rest = rest.strip_prefix("for_Windows_").unwrap_or(rest);
    let (major, rest) = rest.split_once('.')?;
    let minor: String = rest.chars().take_while(char::is_ascii_digit).collect();
    Some((major.parse().ok()?, minor.parse().ok()?))
}

/// `SSH_ASKPASS_REQUIRE` came with OpenSSH 8.4.
pub(crate) fn has_askpass_require(text: &str) -> bool {
    openssh_version(text).is_some_and(|v| v >= (8, 4))
}
