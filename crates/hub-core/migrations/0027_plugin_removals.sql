-- plugin_removals: the installed plugins the user removed that are not gone yet (PRD-64). The mark is
-- written when the user asks, before any agent is changed: nothing installs the plugin or turns it on
-- from then on. It goes once the plugin has left the store.
--   plugin: the plugin's name in the store, in any case.
--   error:  why it could not be removed the last time; NULL when it was not tried yet, or the try
--           was cut off.
CREATE TABLE plugin_removals (
    plugin TEXT PRIMARY KEY NOT NULL COLLATE NOCASE,
    error  TEXT
);
