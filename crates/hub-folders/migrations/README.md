# Migrations of hub-folders

The numbers run over the whole program; `hub_core::store::all_migrations` puts every crate's together.

| Number | File | Table | Why here |
| :--- | :--- | :--- | :--- |
| 7 | `0007_folders.sql` | creates `folders` | only `src/db.rs` reads and writes it |
