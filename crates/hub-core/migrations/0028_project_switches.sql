-- project_switches: the plugins turned on or off for one project in every agent of a kind (PRD-64),
-- in place of project_plugins, which held them for each agent: accounts of one kind read the same
-- files of a project. A plugin without a row is as it is for each agent everywhere else.
--   kind:        the kind of agent, as in `agents`.
--   project_key: `folders::Project::key`: the same for a repo and all its worktrees.
--   plugin:      the plugin's name in the store, in any case.
--   is_on:       1 on, 0 off.
CREATE TABLE project_switches (
    kind        TEXT NOT NULL,
    project_key TEXT NOT NULL,
    plugin      TEXT NOT NULL COLLATE NOCASE,
    is_on       INTEGER NOT NULL,
    PRIMARY KEY (kind, project_key, plugin)
);

-- Where the accounts of a kind differ, off wins: nobody gets a plugin they turned off.
INSERT INTO project_switches (kind, project_key, plugin, is_on)
SELECT agents.kind, old.project_key, old.plugin, min(old.is_on)
FROM project_plugins AS old JOIN agents ON agents.id = old.agent_id
GROUP BY agents.kind, old.project_key, old.plugin COLLATE NOCASE;

DROP TABLE project_plugins;
