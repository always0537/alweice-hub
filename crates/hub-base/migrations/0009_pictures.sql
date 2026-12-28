-- The copies of the pictures agents show with render_html (PRD-24): the file as it was when the
-- agent called the tool, so a later change to the file does not change a picture already shown.
-- Only `pictures/` writes and reads it. The core deletes a row 30 days after it was made, and the
-- picture routes treat an older row as gone even before that.
--   id:         32 lowercase hexadecimal characters (16 random bytes); in the tool's result.
--   session:    the Hub session the agent was started for. No foreign key on purpose: removing
--               a session from the list must not delete its pictures early (PRD-24 decision 7).
--   title:      the short title the agent gave; NULL when it gave none.
--   path:       the path the agent passed, as it passed it.
--   html:       the file's bytes (UTF-8, at most 1 MB).
--   created_at: unix milliseconds when the copy was made.
CREATE TABLE pictures (
    id TEXT PRIMARY KEY,
    session TEXT NOT NULL,
    title TEXT,
    path TEXT NOT NULL,
    html BLOB NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE INDEX pictures_created_at ON pictures (created_at);
