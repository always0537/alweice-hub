//! `GET /api/plugins/outside/{agent}`: the plugins in one agent that are not the Hub's, and which of
//! them can be moved to it. Only this agent is asked. What it says also tells whether the Hub's
//! are there as they are set, so that is seen to as well ([`super::fill`]).

use std::slice;

use hub_agent::plugins::Found;
use serde::Serialize;

use super::agents::{Asked, agents, ask};
use super::fill;
use super::list::{Folders, Install, Offered, Whose, outside_of, read_folders};
use super::own_copies::{MoveView, Target, look_for_saved_data, others, own_views};
use super::package::Installed;
use super::pending;
use super::service::Plugins;

/// The body.
#[derive(Default, Serialize)]
pub(crate) struct Outside {
    /// Why the agent's plugins could not be read.
    error: Option<String>,
    plugins: Vec<PluginView>,
}

/// Either `to_move` or `blocked` is set.
#[derive(Serialize)]
struct PluginView {
    name: String,
    marketplace: Option<String>,
    version: Option<String>,
    enabled: bool,
    kind: Whose,
    /// Whether it is there for one project only.
    project: bool,
    #[serde(rename = "move")]
    to_move: Option<ToMove>,
    blocked: Option<Blocked>,
    /// What it has that the Hub does not install, when that is what stops it.
    extras: Vec<String>,
}

/// What `POST /api/plugins/move` needs, and what is to be told before.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ToMove {
    /// The marketplace's id.
    marketplace: String,
    plugin: String,
    version: Option<String>,
    unchecked: bool,
    saved_data: bool,
    unknown_source: bool,
    also_hub: bool,
    stays: Option<String>,
    /// The ids of the agents that get it too. They were not asked, so one that has a copy of its
    /// own is among them; the job leaves that one out.
    others: Vec<String>,
}

/// Why a plugin cannot be moved, the first reason that holds.
#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Blocked {
    Leftover,
    OtherHub,
    /// The agent does not say where it is from, and no marketplace offers one of its name.
    UnknownSource,
    NoMarketplace,
    NotOffered,
    /// The agent would not load one of its MCP servers. Looked at last.
    CantUse,
    #[serde(untagged)]
    CantInstall(Install),
}

/// The plugin of a marketplace that can take the place of the user's own.
struct Match<'a> {
    offered: &'a Offered,
    /// What the store has of it.
    own: Option<&'a Installed>,
    install: Install,
}

impl<'a> Match<'a> {
    fn new(offered: &'a Offered, installed: &'a [Installed]) -> Match<'a> {
        let own = offered.installed(installed);
        // In another case it is another plugin to the store.
        let own = own.filter(|own| own.marker.plugin == offered.name);
        Match {
            offered,
            own,
            install: offered.install(own, installed),
        }
    }

    fn can_be_had(&self) -> bool {
        self.own.is_some() || matches!(self.install, Install::Yes | Install::Unchecked)
    }
}

impl Plugins {
    /// `None` when there is no agent with the id `agent`. Poll this on a Tokio worker: it runs the
    /// agent's CLI, which ends when it is dropped.
    pub(crate) async fn outside(&self, agent: &str) -> Result<Option<Outside>, String> {
        let inner = &self.0;
        let mut rest = agents(inner, None).await?;
        let Some(at) = rest.iter().position(|other| other.view.id == agent) else {
            return Ok(None);
        };
        let mut agent = rest.remove(at);
        if agent.driver.is_none() {
            return Ok(Some(Outside {
                error: Some(agent.view.reason.unwrap_or_default()),
                ..Outside::default()
            }));
        }
        // Before it is asked, as in every look.
        let left = inner.settings.db.call(|c| pending::all(c)).await?;
        let (asked, folders) =
            tokio::join!(ask(inner, slice::from_mut(&mut agent)), read_folders(inner));
        asked?;
        let mut folders = folders?;
        if agent.view.error.is_some() {
            return Ok(Some(Outside {
                error: agent.view.error,
                ..Outside::default()
            }));
        }
        let agent = slice::from_ref(&agent);
        fill::see_to(inner, agent, &folders.installed, &left).await?;

        let movable = folders.movable();
        let found = outside_of(&agent[0], &folders.installed);
        let mut rows: Vec<Row> = found
            .into_iter()
            .map(|(found, whose)| row(&agent[0], &rest, found, whose, &folders, &movable))
            .collect();
        let to_move = rows.iter_mut().filter_map(|row| {
            let (_, to_move) = row.to_move.as_mut()?;
            Some((row.found.name.clone(), to_move))
        });
        look_for_saved_data(inner, agent, to_move.collect()).await?;
        Ok(Some(Outside {
            error: None,
            plugins: rows.into_iter().map(view).collect(),
        }))
    }
}

struct Row<'a> {
    found: &'a Found,
    whose: Whose,
    /// With the id of the marketplace.
    to_move: Option<(String, MoveView)>,
    blocked: Option<Blocked>,
    extras: Vec<String>,
}

/// `rest` are the other agents, which were not asked.
fn row<'a>(
    agent: &Asked,
    rest: &[Asked],
    found: &'a Found,
    whose: Whose,
    folders: &Folders,
    movable: &[Offered],
) -> Row<'a> {
    let mut row = Row {
        found,
        whose,
        to_move: None,
        blocked: None,
        extras: Vec::new(),
    };
    let matching = match whose {
        Whose::Leftover => Err(Blocked::Leftover),
        Whose::OtherHub => Err(Blocked::OtherHub),
        Whose::Own => find(agent, found, folders, movable),
    };
    let there = match matching {
        Ok(there) => there,
        Err(why) => {
            row.blocked = Some(why);
            return row;
        }
    };
    if !there.can_be_had() {
        if let (Install::Extras, Ok(content)) = (there.install, &there.offered.content) {
            row.extras = content.extras.clone();
        }
        row.blocked = Some(Blocked::CantInstall(there.install));
        return row;
    }
    let mcp = there.offered.mcp(there.own);
    let driver = agent.driver.as_ref();
    if driver.is_some_and(|driver| mcp.is_some_and(|mcp| !driver.get().usable(mcp))) {
        row.blocked = Some(Blocked::CantUse);
        return row;
    }
    let id = &there.offered.marketplace;
    let mut marketplaces = folders.marketplaces.iter();
    let from = marketplaces.find(|from| from.id == *id);
    let target = Target {
        name: &found.name,
        from: from.map_or("", |from| &from.name),
        mcp,
    };
    let others = others(rest, &target).filter(|_| there.own.is_none());
    let to_move = MoveView {
        version: there.offered.version(there.own),
        unchecked: there.own.is_none() && there.install == Install::Unchecked,
        others: others.map(|agent| agent.view.id.clone()).collect(),
        agents: own_views(slice::from_ref(agent), &target),
    };
    row.to_move = Some((id.clone(), to_move));
    row
}

/// The plugin that `found` in `agent` is a copy of, by names that have to be exactly the same.
fn find<'a>(
    agent: &Asked,
    found: &Found,
    folders: &'a Folders,
    movable: &'a [Offered],
) -> Result<Match<'a>, Blocked> {
    let same = movable.iter().filter(|row| row.name == found.name);
    let mut same = same.map(|offered| Match::new(offered, &folders.installed));
    let driver = agent.driver.as_ref();
    if driver.is_some_and(|driver| driver.get().one_per_name()) {
        let mut same: Vec<Match> = same.collect();
        let best = same.iter().position(|there| there.own.is_some());
        let best = best.or_else(|| same.iter().position(Match::can_be_had));
        if same.is_empty() {
            return Err(Blocked::UnknownSource);
        }
        return Ok(same.swap_remove(best.unwrap_or(0)));
    }
    let mut marketplaces = folders.marketplaces.iter();
    let from = marketplaces.find(|from| Some(&from.name) == found.marketplace.as_ref());
    let from = from.ok_or(Blocked::NoMarketplace)?;
    same.find(|there| there.offered.marketplace == from.id)
        .ok_or(Blocked::NotOffered)
}

fn view(row: Row) -> PluginView {
    let found = row.found;
    let to_move = row.to_move.and_then(|(marketplace, mut to_move)| {
        let own = to_move.agents.pop()?;
        Some(ToMove {
            marketplace,
            plugin: found.name.clone(),
            version: to_move.version,
            unchecked: to_move.unchecked,
            saved_data: own.saved_data,
            unknown_source: own.unknown_source,
            also_hub: own.also_hub,
            stays: own.stays,
            others: to_move.others,
        })
    });
    PluginView {
        name: found.name.clone(),
        marketplace: found.marketplace.clone(),
        version: found.version.clone(),
        enabled: found.enabled,
        kind: row.whose,
        project: false,
        to_move,
        blocked: row.blocked,
        extras: row.extras,
    }
}
