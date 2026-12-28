-- At most one row: the agent New conversation picks first. An `agent_id` whose agent was
-- removed counts as no default (GET /api/agents reports null), so removing an agent needs no
-- clean-up here.
CREATE TABLE default_agent (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    agent_id TEXT NOT NULL
);
