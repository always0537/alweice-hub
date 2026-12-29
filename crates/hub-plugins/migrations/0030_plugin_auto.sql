-- Whether the marketplaces and the installed plugins update themselves, and what the user was told
-- of it (PRD-67).
--
-- plugin_marketplaces, three more columns:
--   auto_update:   1 when the marketplace is checked and its plugins are updated without being asked,
--                  0 when not.
--   failing_since: unix seconds of the first passing failure after the last check that worked; NULL
--                  when there is none.
--   told:          the problems the user was notified of already, a JSON array.
ALTER TABLE plugin_marketplaces ADD COLUMN auto_update INTEGER NOT NULL DEFAULT 1;
ALTER TABLE plugin_marketplaces ADD COLUMN failing_since INTEGER;
ALTER TABLE plugin_marketplaces ADD COLUMN told TEXT NOT NULL DEFAULT '[]';

-- plugin_auto: the same for each installed plugin. One without a row is on, and nothing is known of
-- it. The row goes when the plugin leaves the store.
--   plugin:        the plugin's name in the store, in any case.
--   is_on:         1 on, 0 off.
--   failing_since: as above, of the plugin.
--   told:          as above, of the plugin.
--   error:         why the last automatic update could not replace it in the store:
--                  `{"code":"IN_USE","message":"…"}`; NULL when it could.
--   owed:          an update the user was not told of yet:
--                  `{"content":"<the id of its content>","off":["<agent id>"]}`; NULL when there is
--                  none.
CREATE TABLE plugin_auto (
    plugin        TEXT PRIMARY KEY NOT NULL COLLATE NOCASE,
    is_on         INTEGER NOT NULL DEFAULT 1,
    failing_since INTEGER,
    told          TEXT NOT NULL DEFAULT '[]',
    error         TEXT,
    owed          TEXT
);
