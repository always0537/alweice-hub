use std::ffi::OsString;
use std::path::Path;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Purpose {
    Exec,
    Probe,
    Password,
    Forward { local_port: u16, remote_port: u16 },
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Fixed<'a> {
    pub config_file: Option<&'a Path>,
    pub known_hosts: &'a Path,
    pub alias: &'a str,
    pub identity: Option<&'a Path>,
}

/// Without quotes a space splits a `UserKnownHostsFile` into several files, and ssh expands a
/// single `%`. Older ssh versions keep the doubled `\`, which Windows reads as one separator.
pub(crate) fn path_value(path: &Path) -> String {
    let text = path.to_string_lossy();
    let escaped = text
        .replace('\\', r"\\")
        .replace('"', "\\\"")
        .replace('%', "%%");
    format!("\"{escaped}\"")
}

fn option(out: &mut Vec<OsString>, value: impl Into<String>) {
    out.push("-o".into());
    out.push(value.into().into());
}

pub(crate) fn options(fixed: &Fixed, purpose: Purpose) -> Vec<OsString> {
    let mut out: Vec<OsString> = Vec::new();
    if let Some(config) = fixed.config_file {
        out.push("-F".into());
        out.push(config.into());
    }
    match purpose {
        Purpose::Password => {
            option(&mut out, "BatchMode=no");
            option(
                &mut out,
                "PreferredAuthentications=password,keyboard-interactive",
            );
            option(&mut out, "NumberOfPasswordPrompts=1");
        }
        _ => option(&mut out, "BatchMode=yes"),
    }
    option(
        &mut out,
        format!("UserKnownHostsFile={}", path_value(fixed.known_hosts)),
    );
    match purpose {
        Purpose::Probe => {
            option(&mut out, "StrictHostKeyChecking=accept-new");
            // The line must keep the alias in clear: `pin` and `forget_host_key` look for it.
            option(&mut out, "HashKnownHosts=no");
        }
        _ => option(&mut out, "StrictHostKeyChecking=yes"),
    }
    option(&mut out, format!("HostKeyAlias={}", fixed.alias));
    if let Some(identity) = fixed.identity {
        option(&mut out, format!("IdentityFile={}", path_value(identity)));
    }
    for fixed_option in [
        "ConnectTimeout=10",
        "ForwardAgent=no",
        "ForwardX11=no",
        "ControlMaster=no",
        "ControlPath=none",
        "RemoteCommand=none",
        "RequestTTY=no",
        "PermitLocalCommand=no",
    ] {
        option(&mut out, fixed_option);
    }
    match purpose {
        Purpose::Forward {
            local_port,
            remote_port,
        } => {
            // ClearAllForwardings would drop this -L too, so a LocalForward of the user's config
            // is set up as well and may fail.
            option(&mut out, "ExitOnForwardFailure=no");
            // Its debug lines tell when the -L is set up (see `forward`).
            option(&mut out, "LogLevel=DEBUG1");
            option(&mut out, "ServerAliveInterval=4");
            option(&mut out, "ServerAliveCountMax=2");
            out.push("-L".into());
            out.push(format!("127.0.0.1:{local_port}:127.0.0.1:{remote_port}").into());
        }
        // A LocalForward in the user's config would take ports on every run otherwise.
        _ => option(&mut out, "ClearAllForwardings=yes"),
    }
    out
}

pub(crate) fn command(
    fixed: &Fixed,
    purpose: Purpose,
    destination: &str,
    remote: &str,
) -> Vec<OsString> {
    let mut out = options(fixed, purpose);
    out.push("--".into());
    out.push(destination.into());
    out.push(remote.into());
    out
}
