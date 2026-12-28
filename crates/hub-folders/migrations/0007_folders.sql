-- The last known kind and branch of each working folder, so a restarted core groups the
-- sessions at once (before git is asked again). Only `folders/db.rs` writes it; a row goes when
-- the last session in that folder leaves the list. Why git could not be read (`gitError`) and
-- whether the folder is missing are not kept: they are looked at again after each start.
--   cwd_key:   dir_key of the working folder.
--   kind:      'main', 'worktree' or 'plain'.
--   repo_key, repo_name, repo_root: the repo, for 'main' and 'worktree'; NULL otherwise.
--   subpath:   the folder under its work tree's root ('/'-separated); NULL at the root.
--   branch:    the branch's short name; NULL when detached.
--   head:      the commit when detached; NULL otherwise.
CREATE TABLE folders (
    cwd_key TEXT PRIMARY KEY,
    kind TEXT,
    repo_key TEXT,
    repo_name TEXT,
    repo_root TEXT,
    subpath TEXT,
    branch TEXT,
    head TEXT
);
