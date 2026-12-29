//! What the agents call the tools of the services.

use std::collections::HashMap;

use hub_base::tool::ToolDef;
use serde::Serialize;
use serde_json::{Value, json};

use crate::service::Service;

/// What some agents put before the name of each of the Hub's tools: `mcp__`, the name of its MCP
/// server (`SERVER_NAME` in hub-agent-base, which this crate may not use) and `__`.
const AGENT_PREFIX: &str = "mcp__alweice-hub__";

/// The most characters a name may have, that prefix included.
const NAME_CHARS: usize = 64;

/// Why no agent can use a tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Unusable {
    /// Its name is too long, or has something else than ASCII letters, digits, `_` and `-`: not
    /// every agent takes more.
    BadName,
    /// The agents would call another tool the same.
    SameName,
}

/// One tool of a service's list.
pub(crate) struct Tool<'a> {
    described: &'a Value,
    /// What the service calls it.
    pub(crate) own_name: &'a str,
    /// What the agents call it.
    pub(crate) name: String,
    pub(crate) unusable: Option<Unusable>,
}

/// Whether the agents may know a tool of the service `id` as `name`.
pub(crate) fn is_of(id: &str, name: &str) -> bool {
    name.strip_prefix(id)
        .is_some_and(|rest| rest.starts_with('_'))
}

fn is_valid(name: &str) -> bool {
    let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
    AGENT_PREFIX.len() + name.len() <= NAME_CHARS && name.chars().all(allowed)
}

/// The tools in `list`, the list of the service `id`.
pub(crate) fn named<'a>(id: &str, list: &'a [Value]) -> Vec<Tool<'a>> {
    let mut tools: Vec<Tool> = list
        .iter()
        .filter_map(|described| {
            let own_name = described["name"].as_str()?;
            let name = if is_of(id, own_name) {
                own_name.to_string()
            } else {
                format!("{id}_{own_name}")
            };
            Some(Tool {
                described,
                own_name,
                name,
                unusable: None,
            })
        })
        .collect();
    let mut times = HashMap::<String, usize>::new();
    for tool in &tools {
        *times.entry(tool.name.clone()).or_default() += 1;
    }
    for tool in &mut tools {
        tool.unusable = if !is_valid(&tool.name) {
            Some(Unusable::BadName)
        } else {
            (times[&tool.name] > 1).then_some(Unusable::SameName)
        };
    }
    tools
}

impl Tool<'_> {
    pub(crate) fn title(&self) -> Option<&str> {
        let title = self.described["title"].as_str();
        title.or_else(|| self.described["annotations"]["title"].as_str())
    }

    pub(crate) fn description(&self) -> &str {
        self.described["description"].as_str().unwrap_or_default()
    }

    pub(crate) fn is_read_only(&self) -> bool {
        self.described["annotations"]["readOnlyHint"] == true
    }

    pub(crate) fn def(&self, service: &Service) -> ToolDef {
        let object = |key: &str| self.described.get(key).filter(|v| v.is_object()).cloned();
        ToolDef {
            service: service.name.clone(),
            name: self.name.clone(),
            title: self.title().map(str::to_string),
            description: self.description().to_string(),
            // An agent may refuse the whole list for one tool without a schema.
            input_schema: object("inputSchema").unwrap_or_else(|| json!({ "type": "object" })),
            annotations: object("annotations"),
        }
    }
}
