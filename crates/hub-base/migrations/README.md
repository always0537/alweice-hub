# Migrations of hub-base

The numbers run over the whole program; `hub_core::store::all_migrations` puts every crate's together.
A number missing here belongs to a part, whose `migrations/` says why. Those of parts that are not
crates of their own yet are here until they are.

| Number | File | Table | Whose |
| :--- | :--- | :--- | :--- |
| 1 | `0001_init.sql` | creates `auth`, `login_sessions`, `schema_version` | this crate: signing in, the versions |
| 2 | `0002_agents.sql` | creates `agents` | the agents |
| 3 | `0003_sessions.sql` | creates `sessions` | the sessions |
| 4 | `0004_session_resumes.sql` | creates `session_resumes` | the sessions |
| 5 | `0005_default_agent.sql` | creates `default_agent` | the agents |
| 6 | `0006_session_marks.sql` | changes `sessions` | the sessions |
| 8 | `0008_drop_session_resumes.sql` | drops `session_resumes` | the sessions |
| 9 | `0009_pictures.sql` | creates `pictures` | the pictures |
| 10 | `0010_devices.sql` | changes `login_sessions` | this crate: signing in |
| 11 | `0011_push.sql` | creates `push_subscriptions`, `push_vapid` | the pushes |
| 12 | `0012_session_title_by_user.sql` | changes `sessions` | the sessions |
| 13 | `0013_hub_meta.sql` | creates `hub_meta` | this crate: the id of the install |
| 14 | `0014_machines.sql` | creates `machines` | the machines |
| 15 | `0015_recent_folders.sql` | creates `recent_folders` | the sessions |
| 19 | `0019_transfers.sql` | creates `transfers`, `transfer_items`, `transfer_discards` | the transfers |
| 21 | `0021_plugins.sql` | creates `plugin_marketplaces`, `plugin_checks` | the plugins |
| 22 | `0022_project_plugins.sql` | creates `project_plugins` | the plugins |
| 23 | `0023_plugin_pending.sql` | creates `plugin_pending` | the plugins |
| 24 | `0024_machine_trusted_build.sql` | changes `machines` | the machines |
| 25 | `0025_started.sql` | creates `started` | the launches on other machines |
| 26 | `0026_plugin_settings.sql` | creates `plugin_settings` | the plugins |
| 27 | `0027_plugin_removals.sql` | creates `plugin_removals` | the plugins |
| 28 | `0028_project_switches.sql` | creates `project_switches`, drops `project_plugins` | the plugins |
| 29 | `0029_project_files.sql` | creates `project_files` | the plugins |
