-- Marks the sidebar shows on each session, kept so every browser and a restarted core see them.
-- Only the session marks (`sessions/marks.rs`) write them, each in one statement.
--   attention:    a result not seen yet: 'done' (a turn ended), 'failed' (a turn ended with an
--                 error, or the CLI ended by itself with a reason); NULL once seen. 'failed'
--                 wins: a later 'done' does not replace it.
--   pinned_at:    unix seconds when the session was pinned; NULL when it is not.
--   last_sent_at: unix seconds when a message typed in the Hub last reached the agent.
ALTER TABLE sessions ADD COLUMN attention TEXT NULL CHECK (attention IN ('done', 'failed'));
ALTER TABLE sessions ADD COLUMN pinned_at INTEGER NULL;
ALTER TABLE sessions ADD COLUMN last_sent_at INTEGER NULL;
