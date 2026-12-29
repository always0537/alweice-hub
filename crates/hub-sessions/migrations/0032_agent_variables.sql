-- agent_variables: the environment variables the user gives the agents (PRD-68). An agent uses its own
-- value of a name, else the shared one. The values can be secrets and are kept as they are: whoever
-- has a copy of the database has them (docs/security.md). Only `variables/` reads and writes it.
--   name:     the variable's name, compared as written: names that differ in case are two variables.
--   agent_id: the agent whose own value it is (`agents.id`); NULL for the value all agents share.
--             Removing the agent removes its values.
--   value:    the value, which may be empty.
-- The index is on an expression because SQLite takes two NULLs for different values: a name could
-- otherwise have two shared ones.
CREATE TABLE agent_variables (
    name     TEXT NOT NULL,
    agent_id TEXT REFERENCES agents (id) ON DELETE CASCADE,
    value    TEXT NOT NULL
);
CREATE UNIQUE INDEX agent_variables_key ON agent_variables (name, ifnull(agent_id, ''));
