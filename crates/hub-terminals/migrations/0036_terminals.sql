CREATE TABLE terminals (
    id            TEXT PRIMARY KEY,
    name          TEXT NOT NULL,
    shell         TEXT NOT NULL,
    cwd           TEXT NOT NULL,
    created_at    INTEGER NOT NULL,
    last_typed_at INTEGER,
    pinned_at     INTEGER,
    end_reason    TEXT
);

CREATE TABLE terminal_folders (
    folder_key TEXT PRIMARY KEY,
    path       TEXT NOT NULL,
    used       INTEGER NOT NULL
);

CREATE TABLE terminal_settings (
    id         INTEGER PRIMARY KEY CHECK (id = 1),
    last_shell TEXT NOT NULL
);
