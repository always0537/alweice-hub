# Migrations of hub-plugins

The numbers run over the whole program; `hub_core::store::all_migrations` puts every crate's together.
Only this crate reads and writes these tables.

| Number | File | Table | Why here |
| :--- | :--- | :--- | :--- |
| 21 | `0021_plugins.sql` | creates `plugin_marketplaces`, `plugin_checks` | the marketplaces, and what was found in the plugins kept outside their repositories |
| 22 | `0022_project_plugins.sql` | creates `project_plugins` | the plugins of one project, until 28 |
| 23 | `0023_plugin_pending.sql` | creates `plugin_pending` | the changes to go on with after a start |
| 26 | `0026_plugin_settings.sql` | creates `plugin_settings` | whether each plugin is on in each agent |
| 27 | `0027_plugin_removals.sql` | creates `plugin_removals` | the plugins that are being removed |
| 28 | `0028_project_switches.sql` | creates `project_switches`, drops `project_plugins` | the plugins of one project, by kind of agent |
| 29 | `0029_project_files.sql` | creates `project_files` | the project files the Hub wrote to |
| 30 | `0030_plugin_auto.sql` | creates `plugin_auto`, adds columns to `plugin_marketplaces` | whether the marketplaces and plugins update themselves |
