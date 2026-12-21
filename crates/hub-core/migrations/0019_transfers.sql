-- transfers: the file transfers between machines this core runs (PRD-39), one row each, queued
-- or done. Deleted 7 days after they ended, or when the user clears them.
--   id: a ULID; its files' ids are "<id>-<seq>".
--   op: 'copy' or 'move'.
--   from_machine, to_machine: 'local' or a machine's id.
--   dest: the folder on to_machine the items go into, an absolute path.
--   name: the name of the first top item; count: how many top items there are.
--   state: 'queued', 'running', 'waiting', 'done', 'partial', 'failed' or 'cancelled'.
--   wait: while waiting, why, as JSON {"machine": <id or "local">, "why": "offline" |
--     "updating" | "incompatible" | "link", "need": <version or null>}; NULL otherwise.
--   files, bytes: the files and links, and the bytes of the files, in the plan.
--   done_files, done_bytes: how many of those are done with (sent or failed), and the bytes
--     of the files done with plus what is written of the file being sent.
--   failed: how many items failed.
--   no_trash: for a move, what to do with an original whose drive has no trash: 'delete' or
--     'keep'; NULL for a copy or when no top lacks a trash.
--   seq: the order in the queue, the smallest first.
--   at: when it was asked for; ended: when it ended, NULL before. Milliseconds since 1970.
CREATE TABLE transfers (
    id TEXT PRIMARY KEY,
    op TEXT NOT NULL,
    from_machine TEXT NOT NULL,
    to_machine TEXT NOT NULL,
    dest TEXT NOT NULL,
    name TEXT NOT NULL,
    count INTEGER NOT NULL,
    state TEXT NOT NULL,
    wait TEXT,
    files INTEGER NOT NULL,
    done_files INTEGER NOT NULL,
    bytes INTEGER NOT NULL,
    done_bytes INTEGER NOT NULL,
    failed INTEGER NOT NULL,
    no_trash TEXT,
    seq INTEGER NOT NULL,
    at INTEGER NOT NULL,
    ended INTEGER
);
CREATE INDEX transfers_state ON transfers (state);
CREATE INDEX transfers_ended ON transfers (ended);
-- transfer_items: every item of a transfer's plan, in the plan's order (a folder before what is
-- in it). Deleted with its transfer.
--   transfer: the transfer's id; seq: the item's number in the plan, from 0.
--   top: the absolute path on from_machine of the top item it is under.
--   rel: its path under top, '/' between parts; '' for the top itself.
--   kind: 'file', 'dir' or 'link'; NULL when the plan could not read it.
--   size, mtime, mode: a file's size, the modification time in milliseconds and the Linux mode
--     bits (NULL where there are none), as planned.
--   target: a link's target.
--   dest_rel: its path under the transfer's dest, the top's name and new names included.
--   answer: what to do when its name is taken there: 'replace', 'keep' or 'fail'.
--   state: 'todo', 'started', 'finishing', 'placed', 'done' or 'failed'.
--   error: why it failed, as JSON {"code", "message"}; NULL otherwise.
--   saved_as: its path under dest when it was put under another name than dest_rel.
--   entry: on a top's row only, the trash item its originals went into (a move).
--   trash: on a top's row only, whether its drive has a trash, 1 or 0.
CREATE TABLE transfer_items (
    transfer TEXT NOT NULL,
    seq INTEGER NOT NULL,
    top TEXT NOT NULL,
    rel TEXT NOT NULL,
    kind TEXT,
    size INTEGER,
    mtime INTEGER,
    mode INTEGER,
    target TEXT,
    dest_rel TEXT NOT NULL,
    answer TEXT NOT NULL,
    state TEXT NOT NULL,
    error TEXT,
    saved_as TEXT,
    entry TEXT,
    trash INTEGER,
    PRIMARY KEY (transfer, seq)
);
-- transfer_discards: parts left on a machine that could not be reached when a transfer was
-- cancelled, to drop (I7) once it can. Deleted once they were.
--   machine: the machine's id; id: the file's id; dest: where the file was to go there.
CREATE TABLE transfer_discards (
    machine TEXT NOT NULL,
    id TEXT NOT NULL,
    dest TEXT NOT NULL,
    PRIMARY KEY (machine, id)
);
