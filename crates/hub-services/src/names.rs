use std::collections::HashMap;

use hub_base::tool::ToolDef;
use serde::Serialize;
use serde_json::{Value, json};

use crate::service::Service;

/// Some agents put `mcp__`, the name of the MCP server (`SERVER_NAME` in hub-agent-base) and
/// `__` before the name of each tool.
const AGENT_PREFIX: &str = "mcp__alweice-hub__";

/// The most characters a name may have, that prefix included.
const NAME_CHARS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Unusable {
    /// Too long, or has something else than ASCII letters, digits, `_` and `-`: not every agent
    /// takes more.
    BadName,
    SameName,
}

pub(crate) struct Tool<'a> {
    described: &'a Value,
    pub(crate) own_name: &'a str,
    pub(crate) name: String,
    pub(crate) unusable: Option<Unusable>,
}

pub(crate) fn has_prefix(prefix: &str, name: &str) -> bool {
    name.strip_prefix(prefix)
        .is_some_and(|rest| rest.starts_with('_'))
}

fn is_valid(name: &str) -> bool {
    let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
    AGENT_PREFIX.len() + name.len() <= NAME_CHARS && name.chars().all(allowed)
}

pub(crate) fn named<'a>(prefix: &str, list: &'a [Value]) -> Vec<Tool<'a>> {
    let mut tools: Vec<Tool> = list
        .iter()
        .filter_map(|described| {
            let own_name = described["name"].as_str()?;
            let name = if has_prefix(prefix, own_name) {
                own_name.to_string()
            } else {
                format!("{prefix}_{own_name}")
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

#[cfg(test)]
mod tests;
