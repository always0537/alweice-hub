//! The plugins users installed in their agents themselves, and which of them the Hub's can take
//! the place of: what the lists say of that, and what the job that does it goes by.

use std::collections::BTreeMap;

use hub_agent_base::plugins::Found;
use serde_json::Value;

use super::agents::{Asked, SavedData, saved_data};
use super::folder::same_name;
use super::service::Inner;

/// A plugin that is installed, or would be.
pub(super) struct Target<'a> {
    pub name: &'a str,
    /// The name of its marketplace.
    pub from: &'a str,
    /// `None` when nobody knows its servers yet.
    pub mcp: Option<&'a BTreeMap<String, Value>>,
}

/// Why an agent's own copy is not moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Blocked {
    OtherHub,
    OtherSource,
    /// The agent would not load one of the plugin's MCP servers.
    CantUse,
}

/// A copy the user has of a plugin in an agent.
pub(super) struct OwnCopy<'a> {
    pub found: &'a Found,
    pub blocked: Option<Blocked>,
    /// The Hub's, when the agent has that too.
    pub ours: Option<&'a Found>,
    /// Another copy of the user's, which moving leaves there.
    stays: Option<&'a Found>,
}

/// The copy of `target` that is the user's own in `agent`: the one that can be moved, else any.
pub(super) fn own_copy<'a>(agent: &'a Asked, target: &Target) -> Option<OwnCopy<'a>> {
    let driver = agent.driver.as_ref()?.get();
    let mut own: Vec<&Found> = agent
        .plugins
        .iter()
        .filter(|found| !found.ours && same_name(&found.name, target.name))
        .collect();
    own.sort_by(|a, b| a.marketplace.cmp(&b.marketplace));
    let is_it = |found: &&Found| {
        !found.from_other_hub
            && found.name == target.name
            && (driver.one_per_name() || found.marketplace.as_deref() == Some(target.from))
    };
    let (found, blocked) = match own.iter().copied().find(is_it) {
        Some(found) => {
            let is_usable = target.mcp.is_none_or(|mcp| driver.usable(mcp));
            (found, (!is_usable).then_some(Blocked::CantUse))
        }
        None => match own.iter().copied().find(|found| found.from_other_hub) {
            Some(found) => (found, Some(Blocked::OtherHub)),
            None => (*own.first()?, Some(Blocked::OtherSource)),
        },
    };
    let mut others = own.into_iter().filter(|other| !std::ptr::eq(*other, found));
    Some(OwnCopy {
        found,
        blocked,
        ours: agent.plugin(target.name, true),
        stays: others.next().filter(|_| blocked.is_none()),
    })
}

/// The copy of the plugin `name` in `agent` that is to go, by what its row says it is `from`.
pub(super) fn leaving<'a>(agent: &'a Asked, name: &str, from: &str) -> Option<&'a Found> {
    let is_it = |found: &&Found| {
        let is_from = from.is_empty() || found.marketplace.as_deref() == Some(from);
        !found.ours && !found.from_other_hub && found.name == name && is_from
    };
    agent.plugins.iter().find(is_it)
}

/// The agents that get `target` too when moving puts it in the store, turned on unless it is moved
/// for one project: those that can have it and have no copy of the user's own, or of anyone else.
pub(super) fn others<'a>(agents: &'a [Asked], target: &Target) -> impl Iterator<Item = &'a Asked> {
    let takes =
        |agent: &&Asked| agent.view.error.is_none() && agent.can_take(target.name, target.mcp);
    agents.iter().filter(takes)
}

/// What moving a plugin to the Hub does.
pub(super) struct MoveView {
    /// What the agents would have then; `None` when nobody knows.
    pub version: Option<String>,
    /// Whether nobody has looked into the plugin yet.
    pub unchecked: bool,
    pub agents: Vec<OwnView>,
    /// The ids of the [`others`]; none when the store has the plugin already.
    pub others: Vec<String>,
}

/// A copy of a plugin that is the user's own, in one agent.
pub(super) struct OwnView {
    /// The agent's.
    id: String,
    blocked: Option<Blocked>,
    /// Its marketplace.
    from: Option<String>,
    /// Whether the agent does not say where it came from.
    pub unknown_source: bool,
    /// Whether it has saved data, which the Hub's does not get.
    pub saved_data: bool,
    pub also_hub: bool,
    /// The marketplace of another copy, which stays.
    pub stays: Option<String>,
}

impl OwnView {
    /// Of `found`, which `agent` has for one project only and which can be moved.
    pub fn in_project(agent: &Asked, found: &Found) -> OwnView {
        OwnView {
            id: agent.view.id.clone(),
            blocked: None,
            from: found.marketplace.clone(),
            unknown_source: false,
            saved_data: false,
            also_hub: agent.plugin(&found.name, true).is_some(),
            stays: None,
        }
    }
}

/// Every agent with a copy of `target` that is the user's own; [`look_for_saved_data`] is still
/// to be called.
pub(super) fn own_views(agents: &[Asked], target: &Target) -> Vec<OwnView> {
    let own = agents.iter().filter_map(|agent| {
        let own = own_copy(agent, target)?;
        let is_untold = agent.driver.as_ref()?.get().one_per_name();
        Some(OwnView {
            id: agent.view.id.clone(),
            blocked: own.blocked,
            from: own.found.marketplace.clone().filter(|_| !is_untold),
            unknown_source: is_untold,
            saved_data: false,
            also_hub: own.ours.is_some(),
            stays: own.stays.and_then(|other| other.marketplace.clone()),
        })
    });
    own.collect()
}

/// Asks, for each of `rows` (a plugin's name and its [`MoveView`]), the agents it can be moved
/// in.
pub(super) async fn look_for_saved_data(
    inner: &Inner,
    agents: &[Asked],
    mut rows: Vec<(String, &mut MoveView)>,
) -> Result<(), String> {
    fn data_of(plugin: &str, own: &OwnView) -> Option<SavedData> {
        let marketplace = own.from.clone().filter(|_| own.blocked.is_none())?;
        Some(SavedData {
            agent: own.id.clone(),
            plugin: plugin.to_string(),
            marketplace,
        })
    }
    let mut asked = Vec::new();
    for (name, row) in &rows {
        asked.extend(row.agents.iter().filter_map(|own| data_of(name, own)));
    }
    let there = saved_data(inner, agents, asked).await?;
    for (name, row) in &mut rows {
        for own in &mut row.agents {
            own.saved_data = data_of(name, own).is_some_and(|data| there.contains(&data));
        }
    }
    Ok(())
}
