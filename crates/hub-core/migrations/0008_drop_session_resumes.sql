-- The Hub no longer notes where a session was resumed (PRD-13). The table made by 0004 goes,
-- with its index; the rows it held are dropped, not kept anywhere.
DROP TABLE IF EXISTS session_resumes;
