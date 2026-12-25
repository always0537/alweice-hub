-- plugin_pending: what a plugin is still to become in one agent (PRD-55). The row is written
-- before the agent is changed and deleted once the agent is so: whatever stops in between, it
-- can be gone on with.
--   agent_id: the agent's id.
--   plugin:   the plugin's name in the store, in any case.
--   is_on:    1 on, 0 off: how it is to end, whatever the agent says meanwhile.
--   own:      NULL when the Hub's copy is updated. When the user's own copy is moved to the Hub,
--             the marketplace that is from; '' for an agent that goes by name alone.
--   had_ours: 1 when the agent had the Hub's copy as the row was written.
--   error:    why it failed the last time; NULL when it was not tried yet.
CREATE TABLE plugin_pending (
    agent_id TEXT NOT NULL REFERENCES agents (id) ON DELETE CASCADE,
    plugin   TEXT NOT NULL COLLATE NOCASE,
    is_on    INTEGER NOT NULL,
    own      TEXT,
    had_ours INTEGER NOT NULL,
    error    TEXT,
    PRIMARY KEY (agent_id, plugin)
);
