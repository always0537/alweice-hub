# Migrations of hub-schedules

The numbers run over the whole program; `hub_core::store::all_migrations` puts every crate's together.
Only this crate reads and writes these tables.

| Number | File | Table | Why here |
| :--- | :--- | :--- | :--- |
| 44 | `0044_schedules.sql` | creates `schedules` | the schedules: what each is to do and when, up to when its times were looked at, whether it is paused or waits to run, and what became of its last run |
