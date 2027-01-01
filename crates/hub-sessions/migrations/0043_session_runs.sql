CREATE TABLE session_runs (
    id         TEXT PRIMARY KEY,
    session    TEXT NOT NULL,
    state      TEXT NOT NULL DEFAULT 'working',
    why        TEXT,
    is_read    INTEGER NOT NULL DEFAULT 0,
    started_at INTEGER NOT NULL,
    ended_at   INTEGER
);

ALTER TABLE sessions ADD COLUMN schedule TEXT;
