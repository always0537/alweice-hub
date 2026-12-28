# Migrations of hub-base

The numbers run over the whole program; `hub_core::store::all_migrations` puts every crate's together.
A number missing here belongs to a part, whose `migrations/` says why. Those of parts that are not
crates of their own yet are here until they are.

| Number | File | Table | Whose |
| :--- | :--- | :--- | :--- |
| 1 | `0001_init.sql` | creates `auth`, `login_sessions`, `schema_version` | this crate: signing in, the versions |
| 2 | `0002_agents.sql` | creates `agents` | the agents |
| 10 | `0010_devices.sql` | changes `login_sessions` | this crate: signing in |
| 13 | `0013_hub_meta.sql` | creates `hub_meta` | this crate: the id of the install |
| 19 | `0019_transfers.sql` | creates `transfers`, `transfer_items`, `transfer_discards` | the transfers |
