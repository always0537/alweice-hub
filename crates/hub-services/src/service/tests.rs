use serde_json::json;

use super::*;

#[test]
fn a_service_reads_from_json() {
    let read: Service = serde_json::from_value(json!({
        "id": "jira",
        "name": "Jira",
        "about": "Read and change Jira issues",
        "url": "https://mcp.atlassian.com/v2/mcp?tools=all",
        "scopes": [
            "offline_access", "read:me", "read:account", "read:jira:agent-interface",
            "write:jira:agent-interface", "search:jira:agent-interface"
        ],
        "sites": {
            "tool": "getAccessibleAtlassianResources",
            "show": "/data/resources/*/url",
            "keep": { "cloudId": "/data/resources/0/cloudId" }
        },
        "account": {
            "tool": "getJiraCurrentUser",
            "args": { "cloudId": "{cloudId}" },
            "show": "/data/displayName"
        },
        "identity": {
            "tool": "getJiraCurrentUser",
            "args": { "cloudId": "{cloudId}" },
            "show": "/data/accountId"
        }
    }))
    .unwrap();
    assert_eq!(read, jira());
}

#[test]
fn bitbucket_reads_from_json() {
    let read: Service = serde_json::from_value(json!({
        "id": "bitbucket",
        "name": "Bitbucket",
        "about": "Read, review and merge pull requests",
        "url": "https://mcp.atlassian.com/v2/mcp?tools=all",
        "api": "https://api.bitbucket.org/2.0",
        "toolPrefix": "bb",
        "signInHint": "On the sign-in page, choose only your Bitbucket workspace. Atlassian refuses the sign-in when a Jira site is chosen too.",
        "scopes": [
            "offline_access", "read:me", "read:account", "read:bitbucket:agent-interface",
            "write:bitbucket:agent-interface"
        ],
        "sites": { "tool": "listBitbucketWorkspaces", "show": "/data/values/*/slug" },
        "identity": { "tool": "atlassianUserInfo", "show": "/data/accountId" }
    }))
    .unwrap();
    assert_eq!(read, bitbucket());
}

#[test]
fn slack_reads_from_json() {
    let read: Service = serde_json::from_value(json!({
        "id": "slack",
        "name": "Slack",
        "about": "Search, read and send messages",
        "url": "https://mcp.slack.com/mcp",
        "appHint": "In your Slack app's settings: Basic Information, App Credentials. The app needs PKCE and MCP turned on.",
        "revokeUrl": "https://slack.com/api/auth.revoke",
        "scopes": [
            "search:read.public", "search:read.private", "search:read.mpim", "search:read.im",
            "search:read.users", "channels:read", "groups:read", "mpim:read", "im:read",
            "channels:history", "groups:history", "mpim:history", "im:history", "users:read",
            "users:read.email", "chat:write", "search:read.files", "files:read", "files:write",
            "emoji:read", "reactions:read", "reactions:write", "channels:write", "groups:write",
            "im:write", "mpim:write", "canvases:read", "canvases:write", "lists:read",
            "lists:write"
        ],
        "account": {
            "tool": "slack_read_user_profile",
            "args": {
                "response_format": "concise"
            },
            "show": "/result"
        },
        "identity": {
            "tool": "slack_read_user_profile",
            "args": { "response_format": "detailed" },
            "show": "/result"
        }
    }))
    .unwrap();
    assert_eq!(read, slack());
}

#[test]
fn github_reads_from_json() {
    let read: Service = serde_json::from_value(json!({
        "id": "github",
        "name": "GitHub",
        "about": "Read and change repositories, issues and pull requests",
        "url": "https://api.githubcopilot.com/mcp/x/all",
        "api": "https://api.github.com",
        "appHint": "In your GitHub App's settings: add the address of this Hub followed by /services/callback as a Callback URL, copy the Client ID, and generate a client secret. Install the app on each account whose repositories the agents may use.",
        "appSecret": true,
        "revokeGrantUrl": "https://api.github.com/applications/{clientId}/grant",
        "scopes": ["offline_access"],
        "account": { "tool": "get_me", "show": "/login" },
        "identity": { "tool": "get_me", "show": "/login" }
    }))
    .unwrap();
    assert_eq!(read, github());
}

#[test]
fn a_service_may_lack_most_fields() {
    let read: Service = serde_json::from_value(json!({
        "id": "x", "name": "X", "about": "Y", "url": "https://x.example/mcp", "appHint": "There."
    }))
    .unwrap();
    assert_eq!(
        (read.app_hint.as_deref(), read.revoke_url),
        (Some("There."), None)
    );
    assert!(!read.app_secret && read.revoke_grant_url.is_none());
    assert!(read.scopes.is_empty() && read.sites.is_none());
    assert!(read.account.is_none() && read.identity.is_none());
    assert!(read.api.is_none() && read.tool_prefix.is_none() && read.sign_in_hint.is_none());
}
