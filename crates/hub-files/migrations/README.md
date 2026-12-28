# Migrations of hub-files

The numbers run over the whole program; `hub_core::store::all_migrations` puts every crate's together.

| Number | File | Table | Why here |
| :--- | :--- | :--- | :--- |
| 16 | `0016_trash_roots.sql` | creates `trash_roots` | the folders of the trash; only this crate reads and writes it |
| 17 | `0017_trash_items.sql` | creates `trash_items` | what is in the trash; only this crate reads and writes it |
| 18 | `0018_transfer_placed.sql` | creates `transfer_placed` | what the target side of a transfer has put in place; only this crate reads and writes it |
| 20 | `0020_file_roots.sql` | creates `file_roots` | the folders the user added to the file panel; only this crate reads and writes it |
