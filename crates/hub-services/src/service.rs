use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Map, Value};

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Service {
    pub id: String,
    pub name: String,
    pub about: String,
    pub url: String,
    pub api: Option<String>,
    pub tool_prefix: Option<String>,
    pub sign_in_hint: Option<String>,
    pub app_hint: Option<String>,
    #[serde(default)]
    pub app_secret: bool,
    pub revoke_url: Option<String>,
    pub revoke_grant_url: Option<String>,
    #[serde(default)]
    pub scopes: Vec<String>,
    pub sites: Option<Lookup>,
    pub account: Option<Lookup>,
    pub identity: Option<Lookup>,
}

impl Service {
    pub(crate) fn agent_prefix(&self) -> &str {
        self.tool_prefix.as_deref().unwrap_or(&self.id)
    }
}

/// MCP has no way to ask who one is, so the data names a tool.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Lookup {
    pub tool: String,
    #[serde(default)]
    pub args: Map<String, Value>,
    pub show: String,
    #[serde(default)]
    pub keep: BTreeMap<String, String>,
}

pub(crate) fn offered() -> Vec<Service> {
    vec![jira(), bitbucket(), slack(), github()]
}

pub(crate) fn jira() -> Service {
    Service {
        id: "jira".to_string(),
        name: "Jira".to_string(),
        about: "Read and change Jira issues".to_string(),
        url: "https://mcp.atlassian.com/v2/mcp?tools=all".to_string(),
        api: None,
        tool_prefix: None,
        sign_in_hint: None,
        app_hint: None,
        app_secret: false,
        revoke_url: None,
        revoke_grant_url: None,
        scopes: [
            "offline_access",
            "read:me",
            "read:account",
            "read:jira:agent-interface",
            "write:jira:agent-interface",
            "search:jira:agent-interface",
        ]
        .map(str::to_string)
        .to_vec(),
        sites: Some(Lookup {
            tool: "getAccessibleAtlassianResources".to_string(),
            args: Map::new(),
            show: "/data/resources/*/url".to_string(),
            keep: BTreeMap::from([(
                "cloudId".to_string(),
                "/data/resources/0/cloudId".to_string(),
            )]),
        }),
        account: Some(Lookup {
            tool: "getJiraCurrentUser".to_string(),
            args: Map::from_iter([("cloudId".to_string(), Value::from("{cloudId}"))]),
            show: "/data/displayName".to_string(),
            keep: BTreeMap::new(),
        }),
        identity: Some(Lookup {
            tool: "getJiraCurrentUser".to_string(),
            args: Map::from_iter([("cloudId".to_string(), Value::from("{cloudId}"))]),
            show: "/data/accountId".to_string(),
            keep: BTreeMap::new(),
        }),
    }
}

pub(crate) fn bitbucket() -> Service {
    Service {
        id: "bitbucket".to_string(),
        name: "Bitbucket".to_string(),
        about: "Read, review and merge pull requests".to_string(),
        url: "https://mcp.atlassian.com/v2/mcp?tools=all".to_string(),
        api: Some("https://api.bitbucket.org/2.0".to_string()),
        tool_prefix: Some("bb".to_string()),
        sign_in_hint: Some(
            "On the sign-in page, choose only your Bitbucket workspace. \
             Atlassian refuses the sign-in when a Jira site is chosen too."
                .to_string(),
        ),
        app_hint: None,
        app_secret: false,
        revoke_url: None,
        revoke_grant_url: None,
        scopes: [
            "offline_access",
            "read:me",
            "read:account",
            "read:bitbucket:agent-interface",
            "write:bitbucket:agent-interface",
        ]
        .map(str::to_string)
        .to_vec(),
        sites: Some(Lookup {
            tool: "listBitbucketWorkspaces".to_string(),
            args: Map::new(),
            show: "/data/values/*/slug".to_string(),
            keep: BTreeMap::new(),
        }),
        account: None,
        identity: Some(Lookup {
            tool: "atlassianUserInfo".to_string(),
            args: Map::new(),
            show: "/data/accountId".to_string(),
            keep: BTreeMap::new(),
        }),
    }
}

pub(crate) fn slack() -> Service {
    Service {
        id: "slack".to_string(),
        name: "Slack".to_string(),
        about: "Search, read and send messages".to_string(),
        url: "https://mcp.slack.com/mcp".to_string(),
        api: None,
        tool_prefix: None,
        sign_in_hint: None,
        app_hint: Some(
            "In your Slack app's settings: Basic Information, App Credentials. \
             The app needs PKCE and MCP turned on."
                .to_string(),
        ),
        app_secret: false,
        revoke_url: Some("https://slack.com/api/auth.revoke".to_string()),
        revoke_grant_url: None,
        scopes: [
            "search:read.public",
            "search:read.private",
            "search:read.mpim",
            "search:read.im",
            "search:read.users",
            "channels:read",
            "groups:read",
            "mpim:read",
            "im:read",
            "channels:history",
            "groups:history",
            "mpim:history",
            "im:history",
            "users:read",
            "users:read.email",
            "chat:write",
            "search:read.files",
            "files:read",
            "files:write",
            "emoji:read",
            "reactions:read",
            "reactions:write",
            "channels:write",
            "groups:write",
            "im:write",
            "mpim:write",
            "canvases:read",
            "canvases:write",
            "lists:read",
            "lists:write",
        ]
        .map(str::to_string)
        .to_vec(),
        sites: None,
        account: Some(Lookup {
            tool: "slack_read_user_profile".to_string(),
            args: Map::from_iter([("response_format".to_string(), Value::from("concise"))]),
            show: "/result".to_string(),
            keep: BTreeMap::new(),
        }),
        identity: Some(Lookup {
            tool: "slack_read_user_profile".to_string(),
            args: Map::from_iter([("response_format".to_string(), Value::from("detailed"))]),
            show: "/result".to_string(),
            keep: BTreeMap::new(),
        }),
    }
}

pub(crate) fn github() -> Service {
    Service {
        id: "github".to_string(),
        name: "GitHub".to_string(),
        about: "Read and change repositories, issues and pull requests".to_string(),
        url: "https://api.githubcopilot.com/mcp/x/all".to_string(),
        api: Some("https://api.github.com".to_string()),
        tool_prefix: None,
        sign_in_hint: None,
        app_hint: Some(
            "In your GitHub App's settings: add the address of this Hub followed by \
             /services/callback as a Callback URL, copy the Client ID, and generate a client \
             secret. Install the app on each account whose repositories the agents may use."
                .to_string(),
        ),
        app_secret: true,
        revoke_url: None,
        revoke_grant_url: Some("https://api.github.com/applications/{clientId}/grant".to_string()),
        scopes: vec!["offline_access".to_string()],
        sites: None,
        account: Some(Lookup {
            tool: "get_me".to_string(),
            args: Map::new(),
            show: "/login".to_string(),
            keep: BTreeMap::new(),
        }),
        identity: Some(Lookup {
            tool: "get_me".to_string(),
            args: Map::new(),
            show: "/login".to_string(),
            keep: BTreeMap::new(),
        }),
    }
}

#[cfg(test)]
mod tests;
