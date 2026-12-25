-- project_plugins: the plugins turned on or off for one project in one agent (PRD-54). A plugin
-- without a row is as it is for that agent everywhere else.
--   agent_id:    the agent's id.
--   project_key: `folders::Project::key`: the same for a repo and all its worktrees.
--   plugin:      the plugin's name in the store, in any case.
--   is_on:       1 on, 0 off.
CREATE TABLE project_plugins (
    agent_id    TEXT NOT NULL REFERENCES agents (id) ON DELETE CASCADE,
    project_key TEXT NOT NULL,
    plugin      TEXT NOT NULL COLLATE NOCASE,
    is_on       INTEGER NOT NULL,
    PRIMARY KEY (agent_id, project_key, plugin)
);
