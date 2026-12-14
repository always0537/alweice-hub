//! What the connection steps do to a remote machine, behind [`Remote`] so the unit tests can
//! decide when each step ends: SSH commands and the forward (`hub_ssh::Ssh`), and the HTTP
//! requests through the forward (the core's one HTTP client, [`HttpClient`]).

use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::http::{Request, header};
use http_body_util::BodyExt;
use hub_ssh::{Output, Pinned, RemoteCmd, Ssh, SshError, Target, Tunnel};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;

/// Plain HTTP/1.1 to the local ends of the forwards. One for the whole core (ADR-33-6).
pub(crate) type HttpClient = Client<HttpConnector, Body>;

pub(crate) fn http_client() -> HttpClient {
    Client::builder(TokioExecutor::new()).build_http()
}

/// The remote hub's file layout. Always its default data folder: the hub reaches a remote hub
/// only there (ADR-33-4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RemoteKind {
    Linux,
    Windows,
}

impl RemoteKind {
    /// From `machines.os`.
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

    /// Whether the remote hub's executable is there: sh exits 0 or 1, PowerShell prints `True`
    /// or `False`.
    pub(crate) fn has_hub(self) -> RemoteCmd {
        match self {
            RemoteKind::Linux => RemoteCmd::sh(r#"test -x "$HOME/.alweice-hub/bin/alweice-hub""#),
            RemoteKind::Windows => RemoteCmd::powershell(
                r#"Test-Path "$env:USERPROFILE\.alweice-hub\bin\alweice-hub.exe""#,
            ),
        }
    }

    /// The forward's remote command: starts the core when it is not running, then waits until
    /// its stdin closes, which is when the forward ends. Not a `sleep` loop: without a terminal
    /// a lost connection sends it no SIGHUP, and one would be left behind per connection.
    pub(crate) fn hold(self) -> RemoteCmd {
        match self {
            RemoteKind::Linux => RemoteCmd::sh(
                r#""$HOME/.alweice-hub/bin/alweice-hub" start >/dev/null 2>&1; cat >/dev/null"#,
            ),
            RemoteKind::Windows => RemoteCmd::powershell(
                r#"& "$env:USERPROFILE\.alweice-hub\bin\alweice-hub.exe" start *> $null; [void][Console]::In.ReadToEnd()"#,
            ),
        }
    }
}

/// An open forward.
#[async_trait::async_trait]
pub(crate) trait Forward: Send {
    fn local_port(&self) -> u16;
    /// Waits until the forward ends by itself, and says why.
    async fn closed(&mut self) -> SshError;
    /// Ends the forward and waits until it has.
    async fn close(self: Box<Self>);
}

/// An HTTP answer: the status and the body.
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
    /// `GET http://127.0.0.1:<local_port><path>` with `Host: <host>` and, when given, the bearer
    /// token; an `Err` says why there was no answer within `timeout`.
    async fn get(
        &self,
        local_port: u16,
        host: &str,
        path: &str,
        token: Option<&str>,
        timeout: Duration,
    ) -> Result<Answer, String>;
    /// The login name ssh uses for `t` (its config may set it).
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

/// The real machines.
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
        let mut req =
            Request::get(format!("http://127.0.0.1:{local_port}{path}")).header(header::HOST, host);
        if let Some(token) = token {
            req = req.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let req = req.body(Body::empty()).map_err(|e| e.to_string())?;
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

    async fn login_user(&self, t: &Target) -> Option<String> {
        if let Some(user) = &t.user {
            return Some(user.clone());
        }
        self.ssh.resolve(t).await.ok().map(|r| r.user)
    }
}
