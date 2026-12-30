//! A core with the sessions part and the agents part, served in-process on a free port, and the
//! helpers of `hub_base::testing`. Every kind of agent is there; there are no plugins, so a session
//! starts without those of its project, and `/mcp` has the tools of the sessions part only.

// No test file uses all of it.
#![allow(dead_code, unused_imports)]

pub mod live;
pub mod quota;

pub use hub_base::testing::*;

use std::net::TcpStream;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use hub_agent::{Kinds, adapters};
use hub_agents::{AgentChanges, ChangeError};
use hub_base::Part;
use hub_base::paths::PathRules;
use hub_sessions::agent_mcp::LaunchTicket;
use hub_sessions::sessions::SessionError;
use hub_sessions::{Hooks, SessionsState};
use serde_json::Value;
use tokio_tungstenite::tungstenite;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;

/// Named as in `tests/common` of hub-core, so a test moved from there keeps its `use` lines.
pub mod machines {
    pub use hub_base::testing::{browser, eventually, with_token};
}

pub type TestCore = PartCore<SessionsState, Hooks>;

/// What the whole core does for the sessions when an agent is removed.
struct SessionsChanges(SessionsState);

#[async_trait]
impl AgentChanges for SessionsChanges {
    async fn removing(&self, id: &str) -> Result<(), ChangeError> {
        let removed = self.0.sessions.remove_agent(id).await;
        removed.map_err(|err| match err {
            SessionError::Internal(detail) => ChangeError::Internal(detail),
            other => ChangeError::Refused {
                status: other.status(),
                code: other.code(),
                message: other.to_string(),
            },
        })?;
        self.0.sign_ins.forget(id);
        Ok(())
    }

    fn changed(&self) {}
}

/// The key and guide of an agent that starts for `session` in `cwd`.
pub fn launch(core: &TestCore, session: &str, cwd: &Path) -> LaunchTicket {
    let agent_mcp = &core.state().agent_mcp;
    core.rt
        .block_on(agent_mcp.prepare_launch(asker(session, cwd), None, None))
}

/// No password is set.
pub fn start() -> TestCore {
    let migrations = [
        hub_sessions::testing::migrations(),
        hub_agents::MIGRATIONS.to_vec(),
    ];
    PartCore::start(
        PathRules::new([hub_sessions::rules(), hub_agents::rules()].concat()),
        migrations.concat(),
        Hooks::default(),
        |env, hooks| {
            let env = env.clone();
            Box::pin(async move {
                let deps = hub_sessions::Deps {
                    kinds: Kinds::new(adapters::ALL),
                    ..hub_sessions::Deps::for_test(&env).await
                };
                let sessions = hub_sessions::assemble(&env, deps, hooks).await?;
                sessions.state.sessions.folders().forget_unused().await;
                let deps = hub_agents::Deps {
                    kinds: Kinds::new(adapters::ALL),
                    changes: Arc::new(SessionsChanges(sessions.state.clone())),
                    ..hub_agents::Deps::for_test(&env)
                };
                let agents = hub_agents::assemble(&env, deps, ()).await?;
                Ok(Part {
                    router: sessions.router.merge(agents.router),
                    state: sessions.state,
                    stop: Box::new(move || {
                        Box::pin(async move {
                            (sessions.stop)().await;
                            (agents.stop)().await;
                        })
                    }),
                })
            })
        },
    )
}

/// `/api/events?since=0` with the CLI's token, its `hello` read.
pub fn connect(c: &TestCore) -> Socket {
    let url = format!("ws://127.0.0.1:{}/api/events?since=0", c.port);
    let mut request = url.into_client_request().unwrap();
    request
        .headers_mut()
        .insert("Authorization", HeaderValue::from_str(&c.bearer()).unwrap());
    let stream = TcpStream::connect(("127.0.0.1", c.port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    let (mut socket, _) = tungstenite::client::client(request, stream).unwrap();
    assert_eq!(next(&mut socket)["type"], "hello");
    socket
}

/// The messages up to and including the first for which `pick` holds.
pub fn until(socket: &mut Socket, pick: impl Fn(&Value) -> bool) -> Vec<Value> {
    let mut seen = Vec::new();
    loop {
        let event = next(socket);
        let done = pick(&event);
        seen.push(event);
        if done {
            return seen;
        }
    }
}
