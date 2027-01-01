# Migrations of hub-machines

The numbers run over the whole program; `hub_core::store::all_migrations` puts every crate's together.
Only this crate reads and writes these tables.

| Number | File | Table | Why here |
| :--- | :--- | :--- | :--- |
| 11 | `0011_push.sql` | creates `push_subscriptions`, `push_vapid` | the browsers that turned notifications on, and the key the pushes are signed with |
| 14 | `0014_machines.sql` | creates `machines` | the machines |
| 24 | `0024_machine_trusted_build.sql` | changes `machines` | the program the user chose to connect to |
| 25 | `0025_started.sql` | creates `started` | the launches of this Hub's sessions on the machines |
| 40 | `0040_service_lists.sql` | creates `service_lists` | the lists of the services' tools other Hubs gave this one, over a stop for an update or a restart; the next start reads them and deletes the rows |
| 41 | `0041_machine_updates.sql` | creates `machine_updates` | the updates of other machines this Hub follows; after a restart it asks each of them once how it ended and deletes the row |
| 42 | `0042_terminals.sql` | changes `started`, `machines` | whether a launch is of a session or a terminal, and the last list of a machine's terminals |
| 47 | `0047_machine_connect_script.sql` | changes `machines` | the command that helps to reach a machine |
