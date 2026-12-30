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
        "toolPrefix": "bb",
        "signInHint": "On the sign-in page, choose only your Bitbucket workspace. Atlassian refuses the sign-in when a Jira site is chosen too.",
        "scopes": [
            "offline_access", "read:me", "read:account", "read:bitbucket:agent-interface",
            "write:bitbucket:agent-interface"
        ],
        "sites": { "tool": "listBitbucketWorkspaces", "show": "/data/values/*/slug" }
    }))
    .unwrap();
    assert_eq!(read, bitbucket());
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
    assert!(read.scopes.is_empty() && read.sites.is_none() && read.account.is_none());
    assert!(read.tool_prefix.is_none() && read.sign_in_hint.is_none());
}
