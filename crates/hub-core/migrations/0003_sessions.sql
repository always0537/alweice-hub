-- One row per session in the sidebar. The conversation itself stays in the agent's own history.
CREATE TABLE sessions (
    id TEXT PRIMARY KEY,               -- ULID
    agent_id TEXT NOT NULL,
    agent_session_id TEXT NOT NULL,
    cwd TEXT NOT NULL,                 -- the normalized working folder
    title TEXT NOT NULL,
    updated_at INTEGER NOT NULL,       -- unix seconds
    UNIQUE (agent_id, agent_session_id)
);
