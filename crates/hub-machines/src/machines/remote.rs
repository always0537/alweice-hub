use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::http::{Request, header};
use http_body_util::BodyExt;
use hub_ssh::{Output, Pinned, RemoteCmd, Ssh, SshError, Target, Tunnel};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;

pub(crate) type HttpClient = Client<HttpConnector, Body>;

pub(crate) fn http_client() -> HttpClient {
    Client::builder(TokioExecutor::new()).build_http()
}

/// Five steps up are enough: between sshd and this shell is only the remote's default shell.
macro_rules! windows_find_sshd {
    () => {
        r#"$sshd = $null; try { $id = $PID; for ($i = 0; ($i -lt 5) -and -not $sshd; $i++) { $p = [wmi]"Win32_Process.Handle=$id"; if ($p.Name -like 'sshd*') { $s = Get-Process -Id $id -ErrorAction Stop; [void]$s.Handle; $sshd = $s } else { $id = $p.ParentProcessId } } } catch { }; "#
    };
}

/// Windows' sshd does not close stdin for the command, neither when the client does nor when the
/// connection is lost, and one PowerShell would be left behind per connection: so the sshd
/// process is watched too. Another SSH server has none; then only stdin is left.
macro_rules! windows_wait {
    () => {
        r#"$in = [Console]::OpenStandardInput().CopyToAsync([IO.Stream]::Null); while (-not $in.Wait(1000)) { if ($sshd -and $sshd.HasExited) { exit 0 } }"#
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RemoteKind {
    Linux,
    Windows,
}

impl RemoteKind {
    pub(crate) fn of(os: &str) -> RemoteKind {
        if os == "windows" {
            RemoteKind::Windows
        } else {
            RemoteKind::Linux
        }
    }

    pub(crate) fn status(self) -> RemoteCmd {
        match self {
            RemoteKind::Linux => {
                RemoteCmd::sh(r#""$HOME/.alweice-hub/bin/alweice-hub" status --json"#)
            }
            RemoteKind::Windows => RemoteCmd::powershell(
                r#"& "$env:USERPROFILE\.alweice-hub\bin\alweice-hub.exe" status --json"#,
            ),
        }
    }

    pub(crate) fn token(self) -> RemoteCmd {
        match self {
            RemoteKind::Linux => RemoteCmd::sh(r#"cat "$HOME/.alweice-hub/token""#),
            RemoteKind::Windows => {
                RemoteCmd::powershell(r#"Get-Content -Raw "$env:USERPROFILE\.alweice-hub\token""#)
            }
        }
    }

    pub(crate) fn has_hub(self) -> RemoteCmd {
        match self {
            RemoteKind::Linux => RemoteCmd::sh(r#"test -x "$HOME/.alweice-hub/bin/alweice-hub""#),
            RemoteKind::Windows => RemoteCmd::powershell(
                r#"Test-Path "$env:USERPROFILE\.alweice-hub\bin\alweice-hub.exe""#,
            ),
        }
    }

    pub(crate) fn has_data(self) -> RemoteCmd {
        match self {
            RemoteKind::Linux => RemoteCmd::sh(r#"test -d "$HOME/.alweice-hub""#),
            RemoteKind::Windows => {
                RemoteCmd::powershell(r#"Test-Path "$env:USERPROFILE\.alweice-hub""#)
            }
        }
    }

    pub(crate) fn uninstall(self) -> RemoteCmd {
        match self {
            RemoteKind::Linux => RemoteCmd::sh(r#""$HOME/.alweice-hub/bin/alweice-hub" uninstall"#),
            RemoteKind::Windows => RemoteCmd::powershell(
                r#"& "$env:USERPROFILE\.alweice-hub\bin\alweice-hub.exe" uninstall"#,
            ),
        }
    }

    pub(crate) fn purge(self) -> RemoteCmd {
        match self {
            RemoteKind::Linux => {
                RemoteCmd::sh(r#""$HOME/.alweice-hub/bin/alweice-hub" uninstall --purge"#)
            }
            RemoteKind::Windows => RemoteCmd::powershell(
                r#"& "$env:USERPROFILE\.alweice-hub\bin\alweice-hub.exe" uninstall --purge"#,
            ),
        }
    }

    /// `setsid` gives the install a process group of its own, so all of it can be ended at once.
    /// Without `-w` it returns at once when it has to fork, and ssh would say the install is done.
    /// The script is read whole before it runs: in `curl | sh` a failed download ends `sh` with 0.
    pub(crate) fn install(self, base: &str) -> Result<RemoteCmd, SshError> {
        let cmd = match self {
            RemoteKind::Linux => RemoteCmd::sh(
                r#"setsid -w sh -c 'echo $$ > "$HOME/.alweice-hub-install.pid"; if command -v curl >/dev/null 2>&1; then s=$(curl -fsSL {base}/install.sh); else s=$(wget -qO- {base}/install.sh); fi && printf "%s\n" "$s" | sh -s -- --port auto; code=$?; rm -f "$HOME/.alweice-hub-install.pid"; exit $code'"#,
            ),
            RemoteKind::Windows => RemoteCmd::powershell(
                r#"Set-Content -Path "$env:USERPROFILE\.alweice-hub-install.pid" -Value $PID; $env:ALWEICE_HUB_PORT = 'auto'; try { irm {base}/install.ps1 | iex; $code = 0 } catch { Write-Error $_; $code = 1 } finally { Remove-Item -Force "$env:USERPROFILE\.alweice-hub-install.pid" -ErrorAction SilentlyContinue }; exit $code"#,
            ),
        };
        cmd.url("base", base)
    }

    pub(crate) fn stop_install(self) -> RemoteCmd {
        match self {
            RemoteKind::Linux => RemoteCmd::sh(
                r#"f="$HOME/.alweice-hub-install.pid"; i=0; while [ ! -s "$f" ] && [ $i -lt 5 ]; do sleep 1; i=$((i+1)); done; [ -s "$f" ] || exit 0; g=$(cat "$f"); case "$g" in ""|*[!0-9]*) exit 0;; esac; kill -TERM -"$g" 2>/dev/null; i=0; while kill -0 -"$g" 2>/dev/null; do if [ $i -ge 10 ]; then kill -KILL -"$g" 2>/dev/null; break; fi; sleep 1; i=$((i+1)); done; rm -f "$f"; exit 0"#,
            ),
            RemoteKind::Windows => RemoteCmd::powershell(
                r#"$f = "$env:USERPROFILE\.alweice-hub-install.pid"; for ($i = 0; ($i -lt 5) -and -not (Test-Path $f); $i++) { Start-Sleep -Seconds 1 }; if (-not (Test-Path $f)) { exit 0 }; $root = [int](Get-Content -Raw $f).Trim(); function Stop-Tree([int]$Id) { Get-CimInstance Win32_Process -Filter "ParentProcessId=$Id" | ForEach-Object { Stop-Tree $_.ProcessId }; Stop-Process -Id $Id -Force -ErrorAction SilentlyContinue }; Stop-Tree $root; Remove-Item -Force $f -ErrorAction SilentlyContinue; exit 0"#,
            ),
        }
    }

    /// Another program, such as a proxy, may use the same port at an address of the network.
    ///
    /// Linux: `/proc/<pid>/exe` is the running program even when its file was replaced since.
    /// Windows knows only the path it was started from; a program that runs cannot be opened for
    /// writing, so a file that can be is another one put there since.
    pub(crate) fn running_build(self, port: u16) -> RemoteCmd {
        match self {
            RemoteKind::Linux => RemoteCmd::sh(
                r#"h=$(printf ":%04X" {port}); for i in $(awk -v h="$h" '$4 == "0A" && ($2 == "0100007F" h || $2 == "00000000" h) { print $10 }' /proc/net/tcp); do p=$(ls -l /proc/[0-9]*/fd 2>/dev/null | awk -v s="socket:[$i]" '/^\/proc\// { split($0, a, "/"); p = a[3] } $NF == s { print p; exit }'); if [ -n "$p" ]; then s=$(sha256sum "/proc/$p/exe") && echo "${s%% *}" || echo unknown; else echo unknown; fi; done; exit 0"#,
            ),
            RemoteKind::Windows => RemoteCmd::powershell(
                r#"$ids = @(netstat -ano -p TCP | ForEach-Object { $f = -split $_; if ($f.Count -eq 5 -and $f[2] -eq '0.0.0.0:0' -and ($f[1] -eq '127.0.0.1:{port}' -or $f[1] -eq '0.0.0.0:{port}')) { $f[4] } } | Select-Object -Unique); foreach ($i in $ids) { try { $path = (Get-Process -Id $i -ErrorAction Stop).Path; $runs = $false; try { [IO.File]::Open($path, 'Open', 'ReadWrite', 'ReadWrite, Delete').Dispose() } catch { $runs = $true }; if (-not $runs) { 'unknown'; continue }; $s = [IO.File]::Open($path, 'Open', 'Read', 'ReadWrite, Delete'); try { ([BitConverter]::ToString([Security.Cryptography.SHA256]::Create().ComputeHash($s)) -replace '-').ToLower() } finally { $s.Dispose() } } catch { 'unknown' } }; exit 0"#,
            ),
        }
        .port("port", port)
    }

    pub(crate) fn update_result(self) -> RemoteCmd {
        match self {
            RemoteKind::Linux => RemoteCmd::sh(r#"cat "$HOME/.alweice-hub/update-result.json""#),
            RemoteKind::Windows => RemoteCmd::powershell(
                r#"Get-Content -Raw "$env:USERPROFILE\.alweice-hub\update-result.json""#,
            ),
        }
    }

    /// Not a `sleep` loop: without a terminal a lost connection sends it no SIGHUP, and one would
    /// be left behind per connection.
    ///
    /// `update --recover` first: a remote core that lived only as long as the last forward may have
    /// been ended in the middle of swapping versions.
    ///
    /// Windows looks for sshd first: the connection may be gone by the time the core is started.
    pub(crate) fn hold(self) -> RemoteCmd {
        match self {
            RemoteKind::Linux => RemoteCmd::sh(
                r#""$HOME/.alweice-hub/bin/alweice-hub" update --recover >/dev/null 2>&1; "$HOME/.alweice-hub/bin/alweice-hub" start >/dev/null 2>&1; cat >/dev/null"#,
            ),
            RemoteKind::Windows => RemoteCmd::powershell(concat!(
                windows_find_sshd!(),
                r#"& "$env:USERPROFILE\.alweice-hub\bin\alweice-hub.exe" update --recover *> $null; & "$env:USERPROFILE\.alweice-hub\bin\alweice-hub.exe" start *> $null; "#,
                windows_wait!()
            )),
        }
    }
}

impl RemoteKind {
    pub(crate) fn data_hold(self) -> RemoteCmd {
        match self {
            RemoteKind::Linux => RemoteCmd::sh("cat >/dev/null"),
            RemoteKind::Windows => {
                RemoteCmd::powershell(concat!(windows_find_sshd!(), windows_wait!()))
            }
        }
    }
}

#[async_trait::async_trait]
pub(crate) trait Forward: Send {
    fn local_port(&self) -> u16;
    async fn closed(&mut self) -> SshError;
    async fn close(self: Box<Self>);
}

pub(crate) type Answer = (u16, Bytes);

#[async_trait::async_trait]
pub(crate) trait Remote: Send + Sync {
    async fn exec(&self, p: &Pinned, cmd: &RemoteCmd) -> Result<Output, SshError>;
    async fn forward(
        &self,
        p: &Pinned,
        remote_port: u16,
        cmd: &RemoteCmd,
    ) -> Result<Box<dyn Forward>, SshError>;
    async fn get(
        &self,
        local_port: u16,
        host: &str,
        path: &str,
        token: Option<&str>,
        timeout: Duration,
    ) -> Result<Answer, String>;
    async fn post(
        &self,
        local_port: u16,
        host: &str,
        path: &str,
        token: Option<&str>,
        timeout: Duration,
    ) -> Result<Answer, String>;
    async fn login_user(&self, t: &Target) -> Option<String>;
}

#[async_trait::async_trait]
impl Forward for Tunnel {
    fn local_port(&self) -> u16 {
        self.local_port
    }

    async fn closed(&mut self) -> SshError {
        Tunnel::closed(self).await
    }

    async fn close(self: Box<Self>) {
        Tunnel::close(*self).await
    }
}

pub(crate) struct SshRemote {
    pub ssh: Ssh,
    pub http: HttpClient,
}

#[async_trait::async_trait]
impl Remote for SshRemote {
    async fn exec(&self, p: &Pinned, cmd: &RemoteCmd) -> Result<Output, SshError> {
        self.ssh.exec(p, cmd, hub_ssh::DEFAULT_TIMEOUT).await
    }

    async fn forward(
        &self,
        p: &Pinned,
        remote_port: u16,
        cmd: &RemoteCmd,
    ) -> Result<Box<dyn Forward>, SshError> {
        let tunnel = self.ssh.forward(p, remote_port, cmd).await?;
        Ok(Box::new(tunnel))
    }

    async fn get(
        &self,
        local_port: u16,
        host: &str,
        path: &str,
        token: Option<&str>,
        timeout: Duration,
    ) -> Result<Answer, String> {
        let req = Request::get(format!("http://127.0.0.1:{local_port}{path}"));
        self.send(req, host, token, Body::empty(), timeout).await
    }

    async fn post(
        &self,
        local_port: u16,
        host: &str,
        path: &str,
        token: Option<&str>,
        timeout: Duration,
    ) -> Result<Answer, String> {
        let req = Request::post(format!("http://127.0.0.1:{local_port}{path}"))
            .header(header::CONTENT_TYPE, "application/json");
        self.send(req, host, token, Body::from("{}"), timeout).await
    }

    async fn login_user(&self, t: &Target) -> Option<String> {
        if let Some(user) = &t.user {
            return Some(user.clone());
        }
        self.ssh.resolve(t).await.ok().map(|r| r.user)
    }
}

impl SshRemote {
    async fn send(
        &self,
        req: axum::http::request::Builder,
        host: &str,
        token: Option<&str>,
        body: Body,
        timeout: Duration,
    ) -> Result<Answer, String> {
        let mut req = req.header(header::HOST, host);
        if let Some(token) = token {
            req = req.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let req = req.body(body).map_err(|e| e.to_string())?;
        let answer = async {
            let resp = self.http.request(req).await.map_err(|e| e.to_string())?;
            let status = resp.status().as_u16();
            let body = resp
                .into_body()
                .collect()
                .await
                .map_err(|e| e.to_string())?
                .to_bytes();
            Ok((status, body))
        };
        tokio::time::timeout(timeout, answer)
            .await
            .unwrap_or_else(|_| Err("no answer in time".to_string()))
    }
}
