-- One row per registered agent. `dir` is NULL for the kind's default folder; `dir_key` is ''
-- then, otherwise the normalized folder (lower-cased on Windows). `name_key` is the name
-- case-folded. Status is never stored: it is checked each time agents are listed.
CREATE TABLE agents (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    dir TEXT,
    dir_key TEXT NOT NULL,
    name TEXT NOT NULL,
    name_key TEXT NOT NULL
);

CREATE UNIQUE INDEX agents_kind_dir ON agents (kind, dir_key);
CREATE UNIQUE INDEX agents_name ON agents (name_key);
