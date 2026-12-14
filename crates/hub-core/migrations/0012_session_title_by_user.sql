-- Whose name a session has, so a name the user gave is not replaced by a title the agent made up.
-- Written by the session rename and by the rule that takes the agent's titles (`sessions/`).
--   title_by_user: 1 when the title is a name the user gave (renamed in the Hub, or the agent's
--                  record says the user named it); 0 when the agent or the first message gave it.
ALTER TABLE sessions ADD COLUMN title_by_user INTEGER NOT NULL DEFAULT 0;
