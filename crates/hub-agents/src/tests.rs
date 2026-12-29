use std::path::{Path, PathBuf};
use std::time::Duration;

use hub_agent_base::quota::{BoxFuture, QuotaReader};
use hub_agent_base::session::{AgentCtx, SessionDriver, UNSUPPORTED};
use hub_agent_base::sign_in::{SignInError, SignInIo};
use hub_agent_base::{AgentEnv, AgentKind, Status};

use super::email_within;

/// A kind whose e-mail never comes, or comes at once.
struct Fake {
    slow: bool,
}

impl AgentKind for Fake {
    fn kind(&self) -> &'static str {
        if self.slow { "slow" } else { "quick" }
    }
    fn kind_name(&self) -> &'static str {
        "Fake"
    }
    fn executable(&self) -> &'static str {
        "fake"
    }
    fn custom_dir(&self) -> Option<&'static str> {
        None
    }
    fn default_dir(&self, home: &Path) -> PathBuf {
        home.join(".fake")
    }
    fn prompt_file(&self) -> hub_agent_base::PromptFile {
        hub_agent_base::PromptFile {
            name: "PROMPT.md",
            instead: None,
            max_bytes: None,
        }
    }
    fn variables_file(&self) -> Option<hub_agent_base::VariablesFile> {
        None
    }
    fn candidate_dirs(&self, _home: &Path) -> Vec<PathBuf> {
        Vec::new()
    }
    fn signed_in(&self, _env: &AgentEnv, _dir: Option<&Path>) -> bool {
        true
    }
    fn hint(&self, _status: Status, _dir_path: &Path, _is_default: bool) -> Option<String> {
        None
    }
    fn sessions(&self) -> &dyn SessionDriver {
        &UNSUPPORTED
    }
    fn plugins(&self) -> &dyn hub_agent_base::plugins::PluginDriver {
        &hub_agent_base::plugins::UNSUPPORTED
    }
    fn quota(&self) -> Option<&dyn QuotaReader> {
        None
    }
    fn account_email<'a>(&'a self, _ctx: AgentCtx<'a>) -> BoxFuture<'a, Option<String>> {
        if self.slow {
            Box::pin(std::future::pending())
        } else {
            Box::pin(async { Some("a@example.com".to_string()) })
        }
    }
    fn sign_in<'a>(
        &'a self,
        _ctx: AgentCtx<'a>,
        _io: SignInIo,
    ) -> BoxFuture<'a, Result<(), SignInError>> {
        Box::pin(async { Err(SignInError::Start) })
    }
}

#[tokio::test(start_paused = true)]
async fn email_gives_up_after_the_limit() {
    let env = AgentEnv {
        home: PathBuf::from("/nowhere"),
        search_path: None,
    };
    let ctx = AgentCtx {
        env: &env,
        dir: None,
    };
    let limit = Duration::from_millis(50);
    assert_eq!(email_within(&Fake { slow: true }, ctx, limit).await, None);
    assert_eq!(
        email_within(&Fake { slow: false }, ctx, limit).await,
        Some("a@example.com".to_string())
    );
}
