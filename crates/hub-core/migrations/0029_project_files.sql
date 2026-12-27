-- project_files: what the Hub left in the files of a project for the agents of a kind (PRD-64), so
-- that it can take it out again. Written before the files are changed, too: after a stop halfway it
-- still says what may be the Hub's.
--   kind:        the kind of agent, as in `agents`.
--   project_key: `folders::Project::key`.
--   root:        the folder the files are in.
--   written:     `hub_agent::plugins::Written`, as JSON.
CREATE TABLE project_files (
    kind        TEXT NOT NULL,
    project_key TEXT NOT NULL,
    root        TEXT NOT NULL,
    written     TEXT NOT NULL,
    PRIMARY KEY (kind, project_key)
);
