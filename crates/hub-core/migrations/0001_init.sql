-- Times are unix seconds (UTC).
CREATE TABLE schema_version (
    version INTEGER NOT NULL
);

-- At most one row: the Argon2id hash of the web app password.
CREATE TABLE auth (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    password_hash TEXT NOT NULL
);

-- One row per browser sign-in. Only the SHA-256 of the cookie value is stored.
CREATE TABLE login_sessions (
    id_hash TEXT PRIMARY KEY,
    expires_at INTEGER NOT NULL,
    extended_at INTEGER NOT NULL
);
