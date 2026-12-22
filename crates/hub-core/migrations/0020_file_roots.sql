-- file_roots: the folders last made the root of the file panel on this machine (PRD-43), at most
-- the 10 most recent. Only `files/roots.rs` writes it: it records a folder made root, and gives a
-- folder renamed or moved in Hub its new path. A folder deleted from the disk stays.
--   folder_key: dir_key of the folder; what tells two folders apart (case-insensitive on Windows).
--   path:       the folder as it was written the last time it was made root.
--   used:       a number that only grows across the table; the higher, the more recent.
CREATE TABLE file_roots (
    folder_key TEXT PRIMARY KEY,
    path       TEXT NOT NULL,
    used       INTEGER NOT NULL
);
