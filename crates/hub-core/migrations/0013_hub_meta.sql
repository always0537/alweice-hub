-- hub_meta: facts about this Hub install itself (PRD-33). At most one row.
--   hub_id: a ULID made the first time the database is opened after this upgrade
--           (`store::open_with`; SQL cannot make a ULID) and never changed. Tells this install
--           apart from others when another Hub adds it as a remote machine.
CREATE TABLE hub_meta (
    id     INTEGER PRIMARY KEY CHECK (id = 1),
    hub_id TEXT NOT NULL
);
