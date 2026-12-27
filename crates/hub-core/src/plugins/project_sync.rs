//! The projects that have sessions here, and what is set for each.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::Serialize;

use super::projects::{self, ProjectPlugins, Switches};

/// A project in `GET /api/plugins/hub`.
#[derive(Debug, Serialize)]
pub(crate) struct ProjectView {
    key: String,
    name: String,
    root: String,
    /// By kind of agent, each plugin with whether it is on.
    set: BTreeMap<String, Switches>,
    /// By kind of agent, why its files there are not as is set.
    problems: BTreeMap<String, Vec<&'static str>>,
}

impl ProjectPlugins {
    /// Has every open page told when the projects change. Call it once.
    pub fn start(&self) {
        let inner = Arc::downgrade(&self.inner);
        self.folders.on_projects(move || {
            if let Some(inner) = inner.upgrade() {
                inner.publish(true);
            }
        });
    }

    /// The projects of the sessions in the list, by name. Runs no git.
    pub async fn projects(&self) -> Result<Vec<ProjectView>, String> {
        let db = &self.inner.settings.db;
        let mut set = db.call(|c| projects::all(c)).await?;
        let listed = self.folders.projects().into_iter();
        let views = listed.map(|project| ProjectView {
            set: set.remove(&project.key).unwrap_or_default(),
            problems: BTreeMap::new(),
            key: project.key,
            name: project.name,
            root: project.root.to_string_lossy().into_owned(),
        });
        Ok(views.collect())
    }
}
