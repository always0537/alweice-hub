# Migrations of hub-schedules

The numbers run over the whole program; `hub_core::store::all_migrations` puts every crate's together.
Only this crate reads and writes these tables.

| Number | File | Table | Why here |
| :--- | :--- | :--- | :--- |
| 44 | `0044_schedules.sql` | creates `schedules` | the schedules: what each is to do and when, up to when its times were looked at, whether it is paused or waits to run, and what became of its last run |
| 45 | `0045_schedule_runs.sql` | creates `schedule_runs` | the runs that have not started their session yet: what each does with the settings it began with, and how far it is, so they go on after a restart; `schedule` is no foreign key, as a run outlives its schedule |
