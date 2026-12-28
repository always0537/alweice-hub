-- plugin_marketplaces: the plugin marketplaces the user added (PRD-53). Each is a Git repository
-- downloaded to `<data folder>/plugins/marketplaces/<id>/`. Which plugins are installed is not
-- here: that is what the store (`plugins/store/`) holds.
--   id:           a ULID.
--   name:         the marketplace's own name when it was added; it stays when the repository
--                 changes it.
--   url:          what git downloads, without a user name of an `https` address or a password.
--   url_key:      the same for every spelling of one repository (`github.com/owner/repo`).
--   commit_id:    the commit downloaded.
--   refreshed_at: unix seconds of the last download that worked.
--   added_at:     unix seconds the row was added; the list is in this order.
CREATE TABLE plugin_marketplaces (
    id           TEXT PRIMARY KEY,
    name         TEXT NOT NULL UNIQUE,
    url          TEXT NOT NULL,
    url_key      TEXT NOT NULL UNIQUE,
    commit_id    TEXT NOT NULL,
    refreshed_at INTEGER NOT NULL,
    added_at     INTEGER NOT NULL
);

-- plugin_checks: what was found in a plugin that is kept outside its marketplace's repository,
-- so that it is known after one download.
--   plugin:    the plugin's name in the marketplace.
--   commit_id: the marketplace's commit at that time; the row only counts while the marketplace
--              is still at it.
--   result:    JSON: `{"extras":["agents"],"version":"1.0.0","skills":3,"mcp":{},
--              "claudeOnlyText":false}`; `mcp` holds each MCP server's settings by its name.
CREATE TABLE plugin_checks (
    marketplace_id TEXT NOT NULL REFERENCES plugin_marketplaces (id) ON DELETE CASCADE,
    plugin         TEXT NOT NULL,
    commit_id      TEXT NOT NULL,
    result         TEXT NOT NULL,
    PRIMARY KEY (marketplace_id, plugin)
);
