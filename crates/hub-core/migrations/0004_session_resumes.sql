-- Where a session was resumed through the Hub: one row per resume, holding how many items the
-- agent's history had then. Reading a session's items puts a "Resumed this conversation." notice
-- at each position; rows with the same position go in rowid order. The rows of a session are
-- deleted together with it (foreign keys are not enforced).
CREATE TABLE session_resumes (
    session_id TEXT NOT NULL,
    position INTEGER NOT NULL
);
CREATE INDEX session_resumes_session_id ON session_resumes (session_id);
