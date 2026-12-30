# Migrations of hub-terminals

The numbers run over the whole program; `hub_core::store::all_migrations` puts every crate's together.
Only this crate reads and writes these tables.

| Number | File | Table | Why here |
| :--- | :--- | :--- | :--- |
| 36 | `0036_terminals.sql` | creates `terminals`, `terminal_folders`, `terminal_settings` | the list of terminals (one without an `end_reason` runs), the folders they were last started in (the higher `used`, the more recent), and the shell used last |
