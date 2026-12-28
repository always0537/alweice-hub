-- trash_items: what is in the trash (PRD-38), one row per item deleted or replaced from Hub. The
-- item itself is at <root>/files/<id>, moved there whole (ADR-38-2: the index lives here, not in
-- the trash folder).
--   id: a ULID whose time is when the item was put in the trash; also its name in the trash.
--   root: the trash folder it is in (one of trash_roots).
--   original: where it was, the absolute path it is put back to.
--   name: the last part of original.
--   kind: 'file' or 'dir' (a link is a 'file').
--   size: bytes in it all; NULL while it is being counted.
--   at: when it was put in the trash, milliseconds since 1970.
--   reason: 'deleted' or 'replaced'.
CREATE TABLE trash_items (
    id TEXT PRIMARY KEY,
    root TEXT NOT NULL,
    original TEXT NOT NULL,
    name TEXT NOT NULL,
    kind TEXT NOT NULL,
    size INTEGER,
    at INTEGER NOT NULL,
    reason TEXT NOT NULL
);
CREATE INDEX trash_items_at ON trash_items (at);
