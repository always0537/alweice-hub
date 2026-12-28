-- plugin_settings: whether each plugin the Hub installed is on in each agent (PRD-64). This is what
-- counts: an agent that says otherwise is changed to it. A plugin without a row is one nobody knows
-- of yet.
--   agent_id: the agent's id.
--   plugin:   the plugin's name in the store, in any case.
--   is_on:    1 on, 0 off.
CREATE TABLE plugin_settings (
    agent_id TEXT NOT NULL REFERENCES agents (id) ON DELETE CASCADE,
    plugin   TEXT NOT NULL COLLATE NOCASE,
    is_on    INTEGER NOT NULL,
    PRIMARY KEY (agent_id, plugin)
);
