# Migrations of hub-agents

The numbers run over the whole program; `hub_core::store::all_migrations` puts every crate's together.

| Number | File | Table | Why here |
| :--- | :--- | :--- | :--- |
| 5 | `0005_default_agent.sql` | creates `default_agent` | the agent New conversation picks first; only this crate reads and writes it |
