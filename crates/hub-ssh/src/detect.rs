use crate::{RemoteCmd, RemoteOs};

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RemoteShell {
    /// A POSIX-style shell (sh, bash, dash, zsh, fish): `%OS%` stays, `$PSHOME` is empty.
    Sh,
    /// Windows cmd: `%OS%` is `Windows_NT`, `$PSHOME` stays.
    Cmd,
    /// PowerShell: each word of `echo` on a line of its own, `$PSHOME` its folder.
    PowerShell,
}

fn lines(stdout: &str) -> Vec<&str> {
    stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect()
}

pub(crate) fn shell(stdout: &str) -> Option<RemoteShell> {
    match lines(stdout).as_slice() {
        ["hub-detect %OS%"] => Some(RemoteShell::Sh),
        [line] if line.starts_with("hub-detect Windows_NT") => Some(RemoteShell::Cmd),
        ["hub-detect", "%OS%", _home] => Some(RemoteShell::PowerShell),
        _ => None,
    }
}

pub(crate) fn question(shell: RemoteShell) -> RemoteCmd {
    match shell {
        RemoteShell::Sh => RemoteCmd::sh("uname -sm"),
        RemoteShell::Cmd | RemoteShell::PowerShell => RemoteCmd::powershell(
            "[Environment]::OSVersion.Version.Build; $env:PROCESSOR_ARCHITECTURE",
        ),
    }
}

pub(crate) fn os(shell: RemoteShell, stdout: &str) -> Option<RemoteOs> {
    match (shell, lines(stdout).as_slice()) {
        (RemoteShell::Sh, [line]) => {
            let (system, arch) = line.split_once(' ')?;
            (system == "Linux" && !arch.trim().is_empty()).then(|| RemoteOs::Linux {
                arch: arch.trim().to_string(),
            })
        }
        (RemoteShell::Cmd | RemoteShell::PowerShell, [build, arch]) => Some(RemoteOs::Windows {
            build: build.parse().ok()?,
            arch: arch.to_string(),
        }),
        _ => None,
    }
}
