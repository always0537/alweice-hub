# Migrations of hub-sessions

The numbers run over the whole program; `hub_core::store::all_migrations` puts every crate's together.
Only this crate reads and writes these tables.

| Number | File | Table | Why here |
| :--- | :--- | :--- | :--- |
| 3 | `0003_sessions.sql` | creates `sessions` | the session list |
| 4 | `0004_session_resumes.sql` | creates `session_resumes` | where a session was resumed, until 8 |
| 6 | `0006_session_marks.sql` | changes `sessions` | the marks the sidebar shows on a session |
| 8 | `0008_drop_session_resumes.sql` | drops `session_resumes` | no longer noted |
| 9 | `0009_pictures.sql` | creates `pictures` | the pictures agents show |
| 12 | `0012_session_title_by_user.sql` | changes `sessions` | whether the user gave the title |
| 15 | `0015_recent_folders.sql` | creates `recent_folders` | the folders each agent last opened a session in |
| 32 | `0032_agent_variables.sql` | creates `agent_variables` | the environment variables the user gives the agents |
| 34 | `0034_teams.sql` | creates `workers`, `teams`, `team_elsewhere`, `team_mail` | `workers`: a session here that is a worker, its lead, and its last report (`no`), the last one the lead read (`read`), and whether it was running when the Hub stopped (`running`); no row means it is a lead. `teams`: the Hub that runs the team of a lead here. `team_elsewhere`: its workers on other machines. `team_mail`: messages an agent here has not read, in the order of `seq` |
| 37 | `0037_last_report_no.sql` | changes `sessions` | the last report number a session that left its team used: it goes on from there as a worker again |
| 39 | `0039_session_returns.sql` | creates `session_returns` | the sessions that were open when the Hub was asked to stop for an update or a restart, and what they need to go on; the next start brings them back and deletes the rows |
| 43 | `0043_session_runs.sql` | creates `session_runs`, changes `sessions` | `session_runs`: what a schedule gave a session here to do (`id`, which the Hub of the schedule chose), and whether the agent took it (`given`), so that the same run is never done twice; it goes after 30 days. `sessions.schedule`: the schedule and the run that opened the session |
| 46 | `0046_auto_compact.sql` | creates `auto_compact_default`, changes `sessions` | at how many percent of its context the Hub compacts a conversation; 0 is off. `auto_compact_default`: at most one row; none means the built-in default. `sessions.auto_compact`: the setting of one session; NULL follows the default |
