-- transfer_placed: the files a transfer from another machine (PRD-39) has put at their names
-- here, one row per file id, so a finish sent again answers as the first one did instead of
-- placing the file a second time. Deleted with the file's parts (I7) or after 8 days.
--   id: the file's id, "<transfer ULID>-<file number>".
--   path: where the item was put, the absolute path answered.
--   sha256: the file's SHA-256 in hex; empty for a link or a folder.
--   at: when it was put there, milliseconds since 1970.
CREATE TABLE transfer_placed (
    id TEXT PRIMARY KEY,
    path TEXT NOT NULL,
    sha256 TEXT NOT NULL,
    at INTEGER NOT NULL
);
