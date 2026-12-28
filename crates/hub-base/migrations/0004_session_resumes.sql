-- Where a session was resumed through the Hub: one row per resume, holding how many items the
-- agent's history had then. No longer used: 0008 drops the table (PRD-13). This upgrade stays
-- because the upgrades run in order; an older database goes through both and ends the same as
-- a newer one.
CREATE TABLE session_resumes (
    session_id TEXT NOT NULL,
    position INTEGER NOT NULL
);
CREATE INDEX session_resumes_session_id ON session_resumes (session_id);
