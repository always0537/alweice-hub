use hub_base::paths::PathMatch::{Exact, Segments, SegmentsThenAny};
use hub_base::paths::{Forward, Limit, MESSAGE_BODY_LIMIT, PathRule, Upload};

use crate::agent_mcp::MCP_PATH;
use crate::{attachments, pictures, variables};

/// The rules of this part's paths.
pub fn rules() -> Vec<PathRule> {
    let limit = |path, forwarded| PathRule {
        limit: Some(Limit {
            bytes: MESSAGE_BODY_LIMIT,
            forwarded,
        }),
        ..PathRule::new(path)
    };
    let mut rules = vec![
        limit(Exact(MCP_PATH), false),
        limit(Segments(&["api", "agents", "*", "prompt"]), true),
        PathRule {
            upload: Upload::LocalAndForwarded,
            ..PathRule::new(Exact(attachments::api::UPLOAD_PATH))
        },
        // What this core puts on its own content of that kind (PRD-60), and so on another
        // machine's.
        PathRule {
            policy: Some(pictures::api::policy),
            ..PathRule::new(Segments(&["api", "pictures", "*", "view"]))
        },
        PathRule {
            policy: Some(|_| attachments::api::POLICY),
            ..PathRule::new(Segments(&["api", "attachments", "*"]))
        },
    ];
    rules.extend(
        [
            Exact("/api/agents/sign-ins"),
            Exact("/api/agents/prompts"),
            Segments(&["api", "agents", "*", "sign-in"]),
            Segments(&["api", "agents", "*", "prompt"]),
            Segments(&["api", "agents", "*", "sign-in", "code"]),
            Exact(variables::api::LIST_PATH),
            Exact(variables::api::VALUE_PATH),
            Exact(variables::api::REMOVE_PATH),
            Segments(&["api", "quotas", "*", "allow-extra"]),
        ]
        .map(|path| PathRule {
            forward: Forward::BrowserOnly,
            ..PathRule::new(path)
        }),
    );
    rules.extend(
        [
            SegmentsThenAny(&["api", "team-sessions"]),
            SegmentsThenAny(&["api", "sessions", "*", "team"]),
        ]
        .map(|path| PathRule {
            forward: Forward::Refused,
            ..limit(path, false)
        }),
    );
    rules
}
