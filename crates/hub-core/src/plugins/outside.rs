//! `GET /api/plugins/outside/{agent}`: the plugins in one agent that are not the Hub's, and which of
//! them can be moved to it; with `?project=` also those that agent has for this one project only. Only
//! this agent is asked. What it says also tells whether the Hub's
//! are there as they are set, so that is seen to as well ([`super::fill`]).

use std::slice;
use std::sync::Arc;

use hub_agent::plugins::{Found, ProjectCopy, ProjectProblem};
use serde::{Serialize, Serializer};

use super::agents::{Asked, agents, ask, list_project};
use super::fill;
use super::installed::failure;
use super::list::{Folders, Install, Offered, Whose, outside_of, read_folders};
use super::moves::{NO_AGENT, NOT_THERE};
use super::own_copies::{MoveView, OwnView, Target, look_for_saved_data, others, own_views};
use super::package::Installed;
use super::pending::{self, Pending};
use super::project_moves::why_not_written;
use super::project_place::Place;
use super::project_sync::Tried;
use super::service::{AgentFailure, Inner, Plugins};
use super::settle::OTHER_HUB;
use crate::error::ApiError;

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
    /// It is a folder in the project, not something that was installed.
    AgentFolder,
    /// The user's own plugin of the name in the account keeps the Hub's from being installed.
    OwnCopy,
    #[serde(untagged)]
    CantInstall(Install),
    /// Git tracks a file that says it is there, or the Hub's cannot be turned on in the project.
    #[serde(untagged)]
    InProject(#[serde(serialize_with = "in_project")] ProjectProblem),
}

impl Blocked {
    /// For a move that was asked for before this came in its way.
    fn message(&self) -> String {
        match self {
            Blocked::OtherHub => OTHER_HUB.to_string(),
            Blocked::CantUse => ApiError::agent_cant_use_plugin().message,
            Blocked::AgentFolder => "It is a folder of the project.".to_string(),
            Blocked::OwnCopy => {
                "This agent has a plugin of this name for all projects. Move that one first."
                    .to_string()
            }
            Blocked::InProject(problem) => why_not_written(problem).to_string(),
            Blocked::CantInstall(Install::SameName) => ApiError::plugin_same_name().message,
            Blocked::Leftover
            | Blocked::UnknownSource
            | Blocked::NoMarketplace
            | Blocked::NotOffered
            | Blocked::CantInstall(_) => ApiError::cant_install_plugin().message,
        }
    }
}

fn in_project<S: Serializer>(problem: &ProjectProblem, to: S) -> Result<S::Ok, S::Error> {
    to.serialize_str(match problem {
        // The other one is a plugin that cannot be read in its marketplace.
        ProjectProblem::Unreadable => "project_unreadable",
        problem => problem.code(),
    })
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

/// An agent that was asked, with all its rows are made from.
struct Looked {
    agent: Asked,
    /// The other agents, which were not asked.
    rest: Vec<Asked>,
    folders: Folders,
    movable: Vec<Offered>,
    /// What was still to be done before the agent was asked.
    left: Vec<Pending>,
    /// What it has for the project only, by name.
    copies: Vec<ProjectCopy>,
    /// What would come of turning those on in the project.
    tried: Tried,
}

/// Asks the agent with the id `agent` what it has, and what it has for the project in `place` only;
/// the inner error is why it cannot tell. `None` when there is no such agent.
async fn look(
    inner: &Arc<Inner>,
    agent: &str,
    place: Option<&Place>,
) -> Result<Option<Result<Looked, AgentFailure>>, String> {
    let mut rest = agents(inner, None).await?;
    let Some(at) = rest.iter().position(|other| other.view.id == agent) else {
        return Ok(None);
    };
    let mut agent = rest.remove(at);
    if agent.driver.is_none() {
        let why = agent.view.reason.clone().unwrap_or_default();
        return Ok(Some(Err(failure(&agent, why))));
    }
    // Before it is asked, as in every look.
    let left = inner.settings.db.call(|c| pending::all(c)).await?;
    let in_project = place.map(|place| list_project(inner, &agent, place.root()));
    let in_project = async {
        match in_project {
            Some(listed) => listed.await,
            None => Ok(Vec::new()),
        }
    };
    let (asked, copies, folders) = tokio::join!(
        ask(inner, slice::from_mut(&mut agent)),
        in_project,
        read_folders(inner)
    );
    asked?;
    let mut folders = folders?;
    if let Some(why) = agent.view.error.clone() {
        return Ok(Some(Err(failure(&agent, why))));
    }
    let mut copies = match copies {
        Ok(copies) => copies,
        Err(why) => return Ok(Some(Err(failure(&agent, why)))),
    };
    copies.sort_by_key(|ProjectCopy { found, .. }| {
        (found.name.to_lowercase(), found.marketplace.clone())
    });
    let tried = match place {
        Some(place) => try_on(inner, agent.kind(), place, &copies).await?,
        None => Tried::default(),
    };
    Ok(Some(Ok(Looked {
        movable: folders.movable(),
        agent,
        rest,
        folders,
        left,
        copies,
        tried,
    })))
}

async fn try_on(
    inner: &Arc<Inner>,
    kind: &str,
    place: &Place,
    copies: &[ProjectCopy],
) -> Result<Tried, String> {
    // A folder of the project is never moved: nothing has to be known of it.
    let installed = copies.iter().filter(|copy| !copy.files.is_empty());
    let plugins = installed.clone().map(|copy| copy.found.name.clone());
    let files = installed.flat_map(|copy| copy.files.iter().cloned());
    let (files, plugins) = (files.collect(), plugins.collect::<Vec<String>>());
    match inner.project_plugins().filter(|_| !plugins.is_empty()) {
        Some(projects) => {
            let plugins = plugins.into_iter().collect();
            projects.try_on(kind, place, files, plugins).await
        }
        None => Ok(Tried::default()),
    }
}

/// A plugin an agent has for one project only, that can be moved to the Hub.
pub(super) struct Movable {
    pub agent: Asked,
    pub copy: ProjectCopy,
}

/// The plugin `plugin` of the marketplace with the id `marketplace` that the agent with the id
/// `agent` has for the project in `place` only; the inner error is why there is none to move. Changes
/// nothing.
pub(super) async fn movable_copy(
    inner: &Arc<Inner>,
    agent: &str,
    place: &Place,
    marketplace: &str,
    plugin: &str,
) -> Result<Result<Movable, AgentFailure>, String> {
    let looked = match look(inner, agent, Some(place)).await? {
        Some(Ok(looked)) => looked,
        Some(Err(failed)) => return Ok(Err(failed)),
        None => {
            return Ok(Err(AgentFailure {
                agent: agent.to_string(),
                name: agent.to_string(),
                message: NO_AGENT.to_string(),
            }));
        }
    };
    let mut why = NOT_THERE.to_string();
    let mut at = None;
    for (i, row) in looked.project_rows().into_iter().enumerate() {
        if row.found.name != plugin {
            continue;
        }
        match (row.to_move, row.blocked) {
            (Some((from, _)), _) if from == marketplace => at = Some(i),
            (_, Some(blocked)) => why = blocked.message(),
            _ => {}
        }
    }
    let Looked {
        agent, mut copies, ..
    } = looked;
    Ok(match at {
        Some(at) => Ok(Movable {
            copy: copies.swap_remove(at),
            agent,
        }),
        None => Err(failure(&agent, why)),
    })
}

impl Looked {
    fn rows(&self) -> Vec<Row<'_>> {
        let found = outside_of(&self.agent, &self.folders.installed).into_iter();
        found
            .map(|(found, whose)| row(self, found, whose))
            .collect()
    }

    fn project_rows(&self) -> Vec<Row<'_>> {
        let copies = self.copies.iter();
        copies.map(|copy| self.project_row(copy)).collect()
    }

    fn project_row<'a>(&'a self, copy: &'a ProjectCopy) -> Row<'a> {
        let found = &copy.found;
        let whose = match found.from_other_hub {
            true => Whose::OtherHub,
            false => Whose::Own,
        };
        let is_tracked = |file: &String| self.tried.tracked.contains(file);
        let stopped = if copy.files.is_empty() {
            Some(Blocked::AgentFolder)
        } else if !found.from_other_hub && copy.files.iter().any(is_tracked) {
            Some(Blocked::InProject(ProjectProblem::Tracked))
        } else {
            None
        };
        if stopped.is_some() {
            return Row {
                project: true,
                blocked: stopped,
                ..Row::new(found, whose)
            };
        }
        let mut row = Row {
            project: true,
            ..row(self, found, whose)
        };
        let Some((_, to_move)) = &mut row.to_move else {
            return row;
        };
        to_move.agents = vec![OwnView::in_project(&self.agent, found)];
        let has = |ours: bool| self.agent.plugin(&found.name, ours).is_some();
        let problem = self.tried.problems.get(&found.name).cloned();
        row.blocked = match has(false) && !has(true) {
            true => Some(Blocked::OwnCopy),
            false => problem.map(Blocked::InProject),
        };
        if row.blocked.is_some() {
            row.to_move = None;
        }
        row
    }
}

impl Plugins {
    /// `None` when there is no agent with the id `agent`, or no project with the key `project`.
    /// Poll this on a Tokio worker: it runs the agent's CLI, which ends when it is dropped, and git
    /// for a project's plugins.
    pub(crate) async fn outside(
        &self,
        agent: &str,
        project: Option<&str>,
    ) -> Result<Option<Outside>, String> {
        let inner = &self.0;
        let place = project.map(|key| inner.place(key));
        if let Some(None) = place {
            return Ok(None);
        }
        let looked = match look(inner, agent, place.flatten().as_ref()).await? {
            None => return Ok(None),
            Some(Err(failed)) => {
                return Ok(Some(Outside {
                    error: Some(failed.message),
                    ..Outside::default()
                }));
            }
            Some(Ok(looked)) => looked,
        };
        let agent = slice::from_ref(&looked.agent);
        fill::see_to(inner, agent, &looked.folders.installed, &looked.left).await?;

        let mut rows = looked.rows();
        rows.extend(looked.project_rows());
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
    /// Whether it is there for one project only.
    project: bool,
    /// With the id of the marketplace.
    to_move: Option<(String, MoveView)>,
    blocked: Option<Blocked>,
    extras: Vec<String>,
}

impl<'a> Row<'a> {
    fn new(found: &'a Found, whose: Whose) -> Row<'a> {
        Row {
            found,
            whose,
            project: false,
            to_move: None,
            blocked: None,
            extras: Vec::new(),
        }
    }
}

fn row<'a>(looked: &Looked, found: &'a Found, whose: Whose) -> Row<'a> {
    let Looked {
        agent,
        rest,
        folders,
        movable,
        ..
    } = looked;
    let mut row = Row::new(found, whose);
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
        project: row.project,
        to_move,
        blocked: row.blocked,
        extras: row.extras,
    }
}
