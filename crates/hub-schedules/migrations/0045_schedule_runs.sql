CREATE TABLE schedule_runs (
    id TEXT PRIMARY KEY,
    schedule TEXT NOT NULL,
    config TEXT NOT NULL,
    stage TEXT NOT NULL CHECK (stage IN ('script', 'starting', 'working', 'waiting_user')),
    output TEXT,
    session TEXT,
    due_at INTEGER NOT NULL,
    by_hand INTEGER NOT NULL,
    started_at INTEGER NOT NULL,
    given_up INTEGER NOT NULL DEFAULT 0
);
