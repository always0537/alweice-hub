-- recent_folders: the folders each agent last opened a session in, successfully (PRD-36). A new
-- session and a session added from the agent's own list both count; resuming one and sending a
-- prompt do not. Only `sessions/db.rs` writes it: `insert` records a row in the transaction that
-- adds the session and keeps the 30 most recent per agent; `remove_agent` deletes an agent's rows.
--   agent_id:   the agent (`agents.id`).
--   folder_key: dir_key of the folder; what tells two folders apart (case-insensitive on Windows).
--   path:       the folder as it was written the last time it was used.
--   used:       a number that only grows across the whole table; the higher, the more recent.
CREATE TABLE recent_folders (
    agent_id   TEXT NOT NULL,
    folder_key TEXT NOT NULL,
    path       TEXT NOT NULL,
    used       INTEGER NOT NULL,
    PRIMARY KEY (agent_id, folder_key)
);
