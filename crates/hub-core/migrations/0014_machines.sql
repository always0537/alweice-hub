-- machines: the remote machines this Hub manages over SSH (PRD-33).
--   id:             a ULID.
--   name:           the name shown in the machine list.
--   target:         what the user typed to reach it: a Host of their ssh config, or
--                   `[user@]host[:port]`.
--   host_key_alias: the name its host key is pinned under in `<data folder>/ssh/known_hosts`.
--   remote_hub_id:  the remote Hub's `hubId` (its `hub_meta`); NULL until one was read (older
--                   remote versions report none).
--   dedupe_key:     what tells two rows for the same remote Hub apart; the remote `hubId` once
--                   known. One row per remote Hub.
--   os:             `linux` or `windows`; picks the remote command templates.
--   sessions_cache: the remote session list last seen (JSON), shown while it is offline; NULL
--                   until one was read.
--   created_at:     unix milliseconds the row was added; the list is in this order.
CREATE TABLE machines (
    id             TEXT PRIMARY KEY,
    name           TEXT NOT NULL,
    target         TEXT NOT NULL,
    host_key_alias TEXT NOT NULL,
    remote_hub_id  TEXT,
    dedupe_key     TEXT NOT NULL UNIQUE,
    os             TEXT NOT NULL,
    sessions_cache TEXT,
    created_at     INTEGER NOT NULL
);
