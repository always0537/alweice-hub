pub mod agent_mcp;
pub mod attachments;
mod auto_compact_api;
mod errors;
mod hooks;
mod launch_plugins;
pub mod pictures;
pub mod prompts;
pub mod quotas;
mod rules;
mod runs_api;
pub mod sessions;
pub mod sessions_api;
pub mod sign_ins;
mod state;
#[cfg(test)]
mod store;
mod teams_api;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
mod variables;

use std::collections::HashSet;
use std::sync::Arc;

use axum::Router;
use axum::routing::post;
use hub_agent_base::{AgentEnv, Kinds};
use hub_base::store::Migration;
use hub_base::{Part, PartEnv};
use hub_files::FilesState;
use hub_live::tool::AgentTool;
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::watch;

use agent_mcp::AgentMcp;
use pictures::RenderHtml;
use quotas::QuotaSettings;
use sessions::{Installing, Notice, Sessions};
use sign_ins::SignIns;
use variables::Syncing;

pub use hooks::Hooks;
pub use launch_plugins::LaunchPlugins;
pub use rules::rules;
pub use state::SessionsState;

pub const MIGRATIONS: &[Migration] = &[
    Migration {
        number: 3,
        sql: include_str!("../migrations/0003_sessions.sql"),
    },
    Migration {
        number: 4,
        sql: include_str!("../migrations/0004_session_resumes.sql"),
    },
    Migration {
        number: 6,
        sql: include_str!("../migrations/0006_session_marks.sql"),
    },
    Migration {
        number: 8,
        sql: include_str!("../migrations/0008_drop_session_resumes.sql"),
    },
    Migration {
        number: 9,
        sql: include_str!("../migrations/0009_pictures.sql"),
    },
    Migration {
        number: 12,
        sql: include_str!("../migrations/0012_session_title_by_user.sql"),
    },
    Migration {
        number: 15,
        sql: include_str!("../migrations/0015_recent_folders.sql"),
    },
    Migration {
        number: 32,
        sql: include_str!("../migrations/0032_agent_variables.sql"),
    },
    Migration {
        number: 34,
        sql: include_str!("../migrations/0034_teams.sql"),
    },
    Migration {
        number: 37,
        sql: include_str!("../migrations/0037_last_report_no.sql"),
    },
    Migration {
        number: 39,
        sql: include_str!("../migrations/0039_session_returns.sql"),
    },
    Migration {
        number: 43,
        sql: include_str!("../migrations/0043_session_runs.sql"),
    },
    Migration {
        number: 46,
        sql: include_str!("../migrations/0046_auto_compact.sql"),
    },
];

pub struct Deps {
    pub kinds: Kinds,
    pub agent_env: Option<AgentEnv>,
    pub files: FilesState,
    pub tools: Vec<Arc<dyn AgentTool>>,
    pub browsers: watch::Receiver<usize>,
    pub notices: Option<UnboundedSender<Notice>>,
    pub installing: Installing,
}

pub async fn assemble(
    env: &PartEnv,
    deps: Deps,
    hooks: Hooks,
) -> Result<Part<SessionsState>, String> {
    let data_dir = &env.config.data_dir;
    let mut tools: Vec<Arc<dyn AgentTool>> = vec![Arc::new(RenderHtml::new(
        env.db.clone(),
        env.clock.clone(),
        hooks.picture_save_fail(),
    ))];
    tools.extend(deps.tools);
    let agent_mcp = Arc::new(AgentMcp::new(
        data_dir.clone(),
        env.auth.port,
        env.hooks.version().to_string(),
        env.log.clone(),
        tools,
    ));
    if let Err(e) = pictures::cleanup_once(&env.db, &*env.clock, data_dir, &HashSet::new()).await {
        env.log.error(&e);
    }
    pictures::start_cleanup(
        env.db.clone(),
        env.clock.clone(),
        data_dir.clone(),
        agent_mcp.clone(),
        env.log.clone(),
    );
    let mut sessions = Sessions::new(
        env.db.clone(),
        env.log.clone(),
        env.clock.clone(),
        deps.agent_env.clone(),
        hooks.session_driver(),
        hooks.git(),
        data_dir.clone(),
        deps.kinds.clone(),
        env.bus.clone(),
    )
    .with_agent_mcp(agent_mcp.clone())
    .with_tool_wait(hooks.tool_wait())
    .with_computer_name(env.config.computer_name.clone())
    .with_version(env.hooks.version().to_string())
    .with_installing(deps.installing)
    .with_stopped_after(hooks.stopped_after());
    if let Some(notices) = deps.notices {
        sessions = sessions.with_notices(notices);
    }
    let sessions = Arc::new(sessions);
    agent_mcp.set_sessions(&sessions);
    sessions.start_quotas(QuotaSettings {
        probe_dir: data_dir.join("quota-probe"),
        reader_override: hooks.quota_reader(),
        idle: hooks.quota_idle(),
        browsers: deps.browsers,
        #[cfg(feature = "test-hooks")]
        read_starts: None,
    });
    sessions.forget_requests_cut_off().await;
    sessions
        .start_folders(hooks.folders_poll())
        .await
        .map_err(|e| e.to_string())?;
    sessions.expect_returns(data_dir).await;
    sessions.count_cut_off_workers().await;
    sessions.forget_old_runs().await;
    let sign_ins = {
        let weak = Arc::downgrade(&sessions);
        SignIns::new(
            env.log.clone(),
            sign_ins::Settings {
                limit: hooks.sign_in_limit(),
                keep: hooks.sign_in_keep(),
                on_success: Arc::new(move |agent_id: &str| {
                    if let Some(sessions) = weak.upgrade() {
                        sessions.quotas().account_changed(agent_id);
                        let data = serde_json::json!({ "agentId": agent_id });
                        sessions.publish("agent.account", None, data);
                    }
                }),
            },
        )
    };
    let state = SessionsState {
        sessions,
        agent_mcp,
        sign_ins: sign_ins.clone(),
        variables: Arc::default(),
        log: env.log.clone(),
        config: env.config.clone(),
        db: env.db.clone(),
        clock: env.clock.clone(),
        auth: env.auth.clone(),
        files: deps.files,
        kinds: deps.kinds,
        agent_env: deps.agent_env,
    };
    let syncing = Syncing::start(&state, hooks.variables_every());
    Ok(Part {
        router: routes().with_state(state.clone()),
        state,
        stop: Box::new(move || {
            Box::pin(async move {
                tokio::join!(sign_ins.shutdown(), syncing.stop());
            })
        }),
    })
}

fn routes() -> Router<SessionsState> {
    Router::new()
        .route(agent_mcp::MCP_PATH, post(agent_mcp::handle))
        .merge(sessions_api::routes())
        .merge(auto_compact_api::routes())
        .merge(teams_api::routes())
        .merge(runs_api::routes())
        .merge(quotas::api::routes())
        .merge(pictures::api::routes())
        .merge(attachments::api::routes())
        .merge(prompts::routes())
        .merge(variables::api::routes())
        .merge(sign_ins::api::routes())
}
