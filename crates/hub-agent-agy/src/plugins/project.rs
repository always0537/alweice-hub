//! The Hub's plugins in a project's `.agents`, which agy reads: a copy of each that is on, and the
//! names of those that are off in `exclude` of `plugins.json`.
//!
//! agy goes by name alone, so nothing is said there about a name that someone else's plugin has,
//! in the project or in the user's agy: it would be theirs that is turned on or off.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use hub_agent_base::adapters::project_files::{Changed, Project, change_names, names};
use hub_agent_base::plugins::{
    Found, MARKER_FILE, Marker, NotWritten, Plan, PluginError, ProjectAt, ProjectCopy,
    ProjectProblem, Written,
};
use serde_json::Value;

use super::{CONVERTED, copy_all, is_someone_elses};

const FOLDER: &str = ".agents";
const FILE: &str = ".agents/plugins.json";
const EXCLUDE: &str = "exclude";
const COPIES: &str = ".agents/plugins";

/// What there is to do in a project.
struct Look {
    /// Whether the file is there.
    has_file: bool,
    /// Which names go into `exclude`, and which out of it.
    add: Vec<String>,
    take: Vec<String>,
    /// The plugins to copy, and the copies to delete.
    copy: Vec<String>,
    delete: Vec<String>,
    /// What the Hub has there now, of what an earlier call wrote down.
    now: Ours,
    /// What it has there once all is done.
    then: Ours,
    /// The first reason why a part of what is set cannot be done.
    problem: Option<ProjectProblem>,
}

#[derive(Clone, Default)]
struct Ours {
    excluded: BTreeSet<String>,
    copies: BTreeSet<String>,
}

/// Whose a plugin in the project is.
enum Whose {
    /// This Hub's, from the packing the store holds now or another.
    Ours { is_current: bool },
    /// Someone else's, or something the Hub cannot look into; what that means for the Hub's.
    Other(ProjectProblem),
}

fn copy_of(name: &str) -> String {
    format!("{COPIES}/{name}")
}

/// [`copy_of`] as the caller is told it.
fn path_of(name: &str) -> String {
    copy_of(name) + "/"
}

fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// The marker the plugin `name` has in the store.
fn packed(at: ProjectAt<'_>, name: &str) -> Option<Marker> {
    Marker::read(&at.hub.store.join("plugins").join(name))
}

/// The plugins in the project at `root` that the Hub with the id `hub` did not put there. Whoever
/// wrote the project made them: no link is followed.
pub(super) fn others(root: &Path, hub: &str) -> Result<Vec<ProjectCopy>, PluginError> {
    let project = Project::new(root, root);
    if !project.has_folder(COPIES) {
        return Ok(Vec::new());
    }
    let mut there = project
        .names_in(COPIES)
        .map_err(|_| PluginError::new(&format!("cannot read {COPIES} of the project")))?;
    there.sort();
    there.retain(|name| project.has_folder(&copy_of(name)));
    let excluded = project.read(FILE);
    let excluded = excluded.and_then(|text| names(text.as_deref(), EXCLUDE));
    let excluded = excluded.unwrap_or_default();
    let copies = there.into_iter().filter_map(|name| {
        let text = |file: &str| {
            let text = project.read(&format!("{}/{file}", copy_of(&name)));
            text.ok().flatten()
        };
        let marker = text(MARKER_FILE);
        let packed = marker.and_then(|text| serde_json::from_str::<Marker>(&text).ok());
        if packed.as_ref().is_some_and(|marker| marker.hub == hub) {
            return None;
        }
        let manifest = text(CONVERTED);
        let manifest = manifest.and_then(|text| serde_json::from_str::<Value>(&text).ok());
        let version = manifest.as_ref().and_then(|json| json.get("version"));
        let found = Found {
            version: version.and_then(Value::as_str).map(str::to_string),
            enabled: !excluded.contains(&name),
            ours: false,
            from_other_hub: packed.is_some(),
            marketplace: None,
            packed,
            error: None,
            name,
        };
        Some(ProjectCopy {
            found,
            files: Vec::new(),
        })
    });
    Ok(copies.collect())
}

fn whose(at: ProjectAt<'_>, project: &Project<'_>, name: &str) -> Whose {
    let marker = match project.read(&format!("{}/{MARKER_FILE}", copy_of(name))) {
        Ok(text) => text.and_then(|text| serde_json::from_str::<Marker>(&text).ok()),
        Err(ProjectProblem::Link) => return Whose::Other(ProjectProblem::Link),
        Err(_) => None,
    };
    match marker.filter(|marker| marker.hub == at.hub.id) {
        Some(marker) => Whose::Ours {
            is_current: packed(at, name).as_ref() == Some(&marker),
        },
        None => Whose::Other(ProjectProblem::SameName),
    }
}

fn look(
    at: ProjectAt<'_>,
    switches: &BTreeMap<String, bool>,
    before: &Written,
) -> Result<Look, ProjectProblem> {
    let project = Project::new(at.root, at.hub.work);
    let there = project.names_in(COPIES)?.into_iter();
    let there: Vec<(String, Whose)> = there
        .map(|name| {
            let whose = whose(at, &project, &name);
            (name, whose)
        })
        .collect();
    let (has_file, excluded) = match project.read(FILE) {
        Ok(text) => (text.is_some(), names(text.as_deref(), EXCLUDE)),
        Err(problem) => (true, Err(problem)),
    };
    let mut problem = None;
    let is_excluded = |name: &String| match &excluded {
        Ok(excluded) => excluded.contains(name),
        // Nobody can tell: what was written down counts.
        Err(_) => true,
    };
    let is_ours = |(_, whose): &&(String, Whose)| matches!(whose, Whose::Ours { .. });
    let now = Ours {
        excluded: before
            .excluded
            .iter()
            .filter(|name| is_excluded(name))
            .cloned()
            .collect(),
        copies: there
            .iter()
            .filter(is_ours)
            .map(|(name, _)| name.clone())
            .collect(),
    };

    let mut then = Ours::default();
    let mut copy = Vec::new();
    for (name, on) in switches {
        let mut note = |why: ProjectProblem| {
            problem.get_or_insert(why);
        };
        let mut accounts = at.accounts.iter();
        if accounts.any(|account| is_someone_elses(&account.env.home, name, at.hub.id)) {
            note(ProjectProblem::SameName);
            continue;
        }
        let others = there.iter().filter(|(other, _)| same_name(other, name));
        let mut others = others.filter_map(|(_, whose)| match whose {
            Whose::Other(why) => Some(why),
            Whose::Ours { .. } => None,
        });
        if let Some(why) = others.next() {
            note(why.clone());
            continue;
        }
        let is_mine = now.excluded.contains(name);
        match (&excluded, on) {
            (Err(why), false) => {
                note(why.clone());
                if is_mine {
                    then.excluded.insert(name.clone());
                }
            }
            // One that is there and not the Hub's is the user's: it does what is wanted.
            (Ok(excluded), false) => {
                if is_mine || !excluded.contains(name) {
                    then.excluded.insert(name.clone());
                }
            }
            (_, true) => {
                let all = excluded.iter().flatten();
                let all = all.filter(|excluded| same_name(excluded, name)).count();
                if all > usize::from(is_mine) {
                    note(ProjectProblem::SameName);
                    continue;
                }
                if let Err(why) = &excluded {
                    note(why.clone());
                }
                then.copies.insert(name.clone());
                let is_there = there.iter().any(|(there, whose)| {
                    there == name && matches!(whose, Whose::Ours { is_current: true })
                });
                if !is_there {
                    copy.push(name.clone());
                }
            }
        }
    }
    if let Err(why) = excluded {
        // It stays as it is, whatever is in it.
        if now
            .excluded
            .iter()
            .any(|name| !then.excluded.contains(name))
        {
            problem.get_or_insert(why);
        }
        then.excluded = now.excluded.clone();
    }
    let but = |all: &BTreeSet<String>, those: &BTreeSet<String>| {
        let left = all.iter().filter(|name| !those.contains(*name));
        left.cloned().collect::<Vec<String>>()
    };
    Ok(Look {
        has_file,
        add: but(&then.excluded, &now.excluded),
        take: but(&now.excluded, &then.excluded),
        copy,
        delete: but(&now.copies, &then.copies),
        now,
        then,
        problem,
    })
}

/// What the Hub left in the project, when `ours` is what it has there. `has_made_file`: it made
/// the file just now. `folders` are those it made now.
fn written(
    ours: Ours,
    before: &Written,
    has_made_file: bool,
    folders: impl IntoIterator<Item = String>,
) -> Written {
    let mut written = Written {
        hidden: before.hidden.clone(),
        plugins: ours.excluded.union(&ours.copies).cloned().collect(),
        ..Written::default()
    };
    if !ours.excluded.is_empty() {
        let is_ours = has_made_file || before.files.get(FILE) == Some(&true);
        written.files.insert(FILE.to_string(), is_ours);
    }
    let folders = before.folders.iter().cloned().chain(folders);
    written.folders = folders
        .filter(|folder| match folder.as_str() {
            COPIES => !ours.copies.is_empty(),
            _ => !written.plugins.is_empty(),
        })
        .collect();
    written.excluded = ours.excluded;
    written.copies = ours.copies.iter().map(|name| path_of(name)).collect();
    written
}

pub(super) fn plan(
    at: ProjectAt<'_>,
    switches: &BTreeMap<String, bool>,
    before: &Written,
) -> Result<Plan, ProjectProblem> {
    let look = look(at, switches, before)?;
    let copies = look.copy.iter().chain(&look.delete);
    let mut paths: BTreeSet<String> = copies.map(|name| path_of(name)).collect();
    if !look.add.is_empty() || !look.take.is_empty() {
        paths.insert(FILE.to_string());
    }
    let project = Project::new(at.root, at.hub.work);
    let folders = project.missing_folders(COPIES)?;
    Ok(Plan {
        paths,
        written: written(look.then, before, !look.has_file, folders),
        problem: look.problem,
    })
}

pub(super) fn write(
    at: ProjectAt<'_>,
    switches: &BTreeMap<String, bool>,
    before: &Written,
) -> Result<Written, NotWritten> {
    let look = look(at, switches, before).map_err(|problem| NotWritten {
        problem,
        written: Box::new(before.clone()),
    })?;
    let project = Project::new(at.root, at.hub.work);
    let mut ours = look.now;
    let mut problem = look.problem;
    let mut folders = Vec::new();
    let mut has_made_file = false;
    let is_tracked = |path: &str| match at.tracked.contains(path) {
        true => Err(ProjectProblem::Tracked),
        false => Ok(()),
    };

    let delete = |name: &String, ours: &mut Ours, problem: &mut Option<ProjectProblem>| {
        let deleted =
            is_tracked(&path_of(name)).and_then(|()| project.remove_folder(&copy_of(name), FOLDER));
        match deleted {
            Ok(()) => {
                ours.copies.remove(name);
            }
            Err(why) => {
                problem.get_or_insert(why);
            }
        }
    };

    // A plugin that goes off is excluded before its copy goes: in between it must not be as it is
    // everywhere else. The others go first: one can be in the way of a copy, called the same but
    // for the case.
    let (goes_off, goes): (Vec<&String>, Vec<&String>) = look
        .delete
        .iter()
        .partition(|name| switches.contains_key(*name));
    for name in goes {
        delete(name, &mut ours, &mut problem);
    }
    for name in &look.copy {
        let copied = is_tracked(&path_of(name)).and_then(|()| {
            folders.extend(project.make_folder(COPIES)?);
            copy(at, &project, name)
        });
        match copied {
            Ok(()) => {
                ours.copies.insert(name.clone());
            }
            Err(why) => {
                problem.get_or_insert(why);
            }
        }
    }
    if !look.add.is_empty() || !look.take.is_empty() {
        let changed = is_tracked(FILE).and_then(|()| {
            if !look.add.is_empty() {
                folders.extend(project.make_folder(FOLDER)?);
            }
            project.change(FILE, &|text| {
                // Someone may have changed it since it was looked at.
                let there = names(text, EXCLUDE)?;
                let has = |name: &&String| there.contains(name);
                let add: Vec<String> = look.add.iter().filter(|n| !has(n)).cloned().collect();
                let take: Vec<String> = look.take.iter().filter(has).cloned().collect();
                change_names(text, EXCLUDE, &add, &take)
            })
        });
        match changed {
            Ok(changed) => {
                has_made_file = changed == Changed::Written(true);
                ours.excluded = look.then.excluded;
            }
            Err(why) => {
                problem.get_or_insert(why);
            }
        }
    }
    for name in goes_off {
        delete(name, &mut ours, &mut problem);
    }

    let made: BTreeSet<String> = before.folders.iter().cloned().chain(folders).collect();
    project.remove_empty_ones(&made);
    let written = written(ours, before, has_made_file, made);
    match problem {
        None => Ok(written),
        Some(problem) => Err(NotWritten {
            problem,
            written: Box::new(written),
        }),
    }
}

/// Puts a copy of the folder that turns `name` on in place of the one the Hub has there.
fn copy(at: ProjectAt<'_>, project: &Project<'_>, name: &str) -> Result<(), ProjectProblem> {
    let from = at.folders.join("on").join(name).join(COPIES).join(name);
    let marker = packed(at, name);
    if marker.is_none() || Marker::read(&from) != marker {
        let why = format!("the Hub's folder for {name} is not ready");
        return Err(ProjectProblem::failed(&why));
    }
    let make = |to: &Path| copy_all(&from, to).map_err(|e| ProjectProblem::Failed(e.message));
    project.place_folder(&copy_of(name), FOLDER, &make)
}
