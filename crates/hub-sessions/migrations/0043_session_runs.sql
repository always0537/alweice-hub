CREATE TABLE session_runs (
    id         TEXT PRIMARY KEY,
    session    TEXT NOT NULL,
    given      INTEGER NOT NULL,
    started_at INTEGER NOT NULL
);

ALTER TABLE sessions ADD COLUMN schedule TEXT;
