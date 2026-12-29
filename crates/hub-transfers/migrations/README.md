# Migrations of hub-transfers

The numbers run over the whole program; `hub_core::store::all_migrations` puts every crate's together.
Only this crate reads and writes these tables.

| Number | File | Table | Why here |
| :--- | :--- | :--- | :--- |
| 19 | `0019_transfers.sql` | creates `transfers`, `transfer_items`, `transfer_discards` | the queue of transfers, the items of each, and the parts a cancelled one still has to drop on a machine |
