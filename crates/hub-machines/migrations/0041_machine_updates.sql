CREATE TABLE machine_updates (
    machine_id TEXT PRIMARY KEY REFERENCES machines (id) ON DELETE CASCADE,
    started_at INTEGER NOT NULL
);
