//! An agent that reads a project's plugins from one file.

use std::collections::BTreeMap;

use super::{Changed, Edited, Project, folder_of};
use crate::plugins::{NotWritten, Plan, ProjectAt, ProjectProblem, Written};

/// Leaves in a file's text, of the plugins whose id has this ending, those of the map.
type Edit = fn(Option<&str>, &str, &BTreeMap<String, bool>) -> Result<Edited, ProjectProblem>;

pub(crate) struct SingleFile {
    /// Where it is in the project.
    pub path: &'static str,
    pub edit: Edit,
}

impl SingleFile {
    fn edited(
        &self,
        at: ProjectAt<'_>,
        text: Option<&str>,
        switches: &BTreeMap<String, bool>,
    ) -> Result<Edited, ProjectProblem> {
        let ending = format!("@{}", at.hub.market);
        let wanted = switches.iter();
        let wanted = wanted.map(|(name, on)| (format!("{name}{ending}"), *on));
        (self.edit)(text, &ending, &wanted.collect())
    }

    /// See [`crate::plugins::PluginDriver::plan_project`].
    pub fn plan(
        &self,
        at: ProjectAt<'_>,
        switches: &BTreeMap<String, bool>,
        before: &Written,
    ) -> Result<Plan, ProjectProblem> {
        let project = Project::new(at.root, at.hub.work);
        let text = project.read(self.path)?;
        let is_same = self.edited(at, text.as_deref(), switches)? == Edited::Same;
        let folders = project.missing_folders(folder_of(self.path))?;
        Ok(Plan {
            paths: (!is_same)
                .then(|| self.path.to_string())
                .into_iter()
                .collect(),
            written: self.written(switches, before, text.is_none(), folders),
            problem: None,
        })
    }

    /// See [`crate::plugins::PluginDriver::write_project`].
    pub fn write(
        &self,
        at: ProjectAt<'_>,
        switches: &BTreeMap<String, bool>,
        before: &Written,
    ) -> Result<Written, NotWritten> {
        let not_written = |problem| NotWritten {
            problem,
            written: Box::new(before.clone()),
        };
        let plan = self.plan(at, switches, before).map_err(not_written)?;
        if plan.paths.is_empty() {
            return Ok(plan.written);
        }
        if at.tracked.contains(self.path) {
            return Err(not_written(ProjectProblem::Tracked));
        }
        let project = Project::new(at.root, at.hub.work);
        let mut made = Vec::new();
        if !switches.is_empty() {
            made = project
                .make_folder(folder_of(self.path))
                .map_err(not_written)?;
        }
        let changed = project.change(self.path, &|text| self.edited(at, text, switches));
        if changed.is_err() {
            project.remove_empty_ones(&made);
        }
        let changed = changed.map_err(not_written)?;
        if changed == Changed::Gone {
            project.remove_empty_ones(&before.folders);
        }
        let is_new = changed == Changed::Written(true);
        Ok(self.written(switches, before, is_new, made))
    }

    /// What of the Hub's is there when the file says `switches`. `is_new`: the Hub makes it, and
    /// `folders`.
    fn written(
        &self,
        switches: &BTreeMap<String, bool>,
        before: &Written,
        is_new: bool,
        folders: Vec<String>,
    ) -> Written {
        let mut written = Written {
            hidden: before.hidden.clone(),
            ..Written::default()
        };
        if !switches.is_empty() {
            let is_ours = is_new || before.files.get(self.path) == Some(&true);
            written.plugins = switches.keys().cloned().collect();
            written.files = [(self.path.to_string(), is_ours)].into();
            written.folders = before.folders.iter().cloned().chain(folders).collect();
        }
        written
    }
}
