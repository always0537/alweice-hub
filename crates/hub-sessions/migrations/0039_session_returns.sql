CREATE TABLE session_returns (
    session_id   TEXT PRIMARY KEY REFERENCES sessions (id) ON DELETE CASCADE,
    event        TEXT NOT NULL,
    from_version TEXT NOT NULL,
    written_at   INTEGER NOT NULL,
    taken        INTEGER NOT NULL DEFAULT 0,
    stage        TEXT NOT NULL DEFAULT 'return',
    go_on        INTEGER NOT NULL,
    schedules    INTEGER NOT NULL,
    unsaid       INTEGER NOT NULL DEFAULT 0,
    unanswered   INTEGER NOT NULL,
    extra        INTEGER,
    unread       TEXT NOT NULL,
    mode         TEXT,
    model        TEXT,
    effort       TEXT,
    launch       TEXT,
    tools        TEXT
);
