//! What a service is to the Hub: a piece of data. No code is for one service only.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Map, Value};

/// Whether the services are offered. Off until all of PRD-72 is there; only tests have some then.
const OPEN: bool = false;

/// An outside service with an MCP endpoint. The tests of the web app read theirs from JSON.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Service {
    pub id: String,
    pub name: String,
    /// What it is for, in a few words.
    pub about: String,
    /// Its MCP endpoint.
    pub url: String,
    /// What the Hub is called there; without one it registers itself.
    pub client_id: Option<String>,
    #[serde(default)]
    pub scopes: Vec<String>,
    /// How to read the addresses the sign-in reaches.
    pub sites: Option<Lookup>,
    /// How to read whose sign-in it is.
    pub account: Option<Lookup>,
}

/// Something to show of a sign-in. MCP has no way to ask who one is, so the data names a tool.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Lookup {
    pub tool: String,
    /// Its arguments; `{name}` as a text is replaced with what an earlier lookup kept.
    #[serde(default)]
    pub args: Map<String, Value>,
    /// Where in the answer it is: a JSON pointer, in which `*` is every item of an array.
    pub show: String,
    /// What later lookups need of the answer: names, each with a pointer.
    #[serde(default)]
    pub keep: BTreeMap<String, String>,
}

/// The services this Hub offers.
pub(crate) fn offered() -> Vec<Service> {
    if OPEN { vec![jira()] } else { Vec::new() }
}

/// The scopes for deleting and administering are left out: companies have those tools off.
pub(crate) fn jira() -> Service {
    Service {
        id: "jira".to_string(),
        name: "Jira".to_string(),
        about: "Read and change Jira issues".to_string(),
        url: "https://mcp.atlassian.com/v2/mcp?tools=all".to_string(),
        client_id: None,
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
    }
}

#[cfg(test)]
mod tests;
