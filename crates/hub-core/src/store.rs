use std::path::Path;

use hub_base::store::{Migration, open_all};
use rusqlite::Connection;

pub use hub_base::store::{DB_FILE, NEWER_MESSAGE, StoreError, hub_id, version};

pub fn all_migrations() -> Vec<Migration> {
    let mut all = [
        hub_base::store::MIGRATIONS,
        hub_agents::MIGRATIONS,
        hub_files::MIGRATIONS,
        hub_folders::MIGRATIONS,
        hub_machines::MIGRATIONS,
        hub_plugins::MIGRATIONS,
        hub_pulls::MIGRATIONS,
        hub_schedules::MIGRATIONS,
        hub_services::MIGRATIONS,
        hub_sessions::MIGRATIONS,
        hub_teams::MIGRATIONS,
        hub_terminals::MIGRATIONS,
        hub_transfers::MIGRATIONS,
    ]
    .concat();
    all.sort_by_key(|m| m.number);
    all
}

pub fn open(data_dir: &Path) -> Result<Connection, StoreError> {
    open_all(data_dir, &all_migrations())
}

#[cfg(feature = "test-hooks")]
pub fn bump_version_for_test(data_dir: &Path) -> Result<(), StoreError> {
    let conn = open(data_dir)?;
    conn.execute("UPDATE schema_version SET version = version + 1", [])?;
    Ok(())
}

#[cfg(test)]
static MIGRATIONS: std::sync::LazyLock<Vec<&'static str>> =
    std::sync::LazyLock::new(|| all_migrations().iter().map(|m| m.sql).collect());

#[cfg(test)]
fn open_with(data_dir: &Path, sql: &[&'static str]) -> Result<Connection, StoreError> {
    let migrations: Vec<_> = (1..)
        .zip(sql)
        .map(|(number, &sql)| Migration { number, sql })
        .collect();
    open_all(data_dir, &migrations)
}

#[cfg(test)]
mod upgrade_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn tables(conn: &Connection) -> Vec<String> {
        let mut stmt = conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
            .unwrap();
        stmt.query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    #[test]
    fn store_new_folder_gets_the_latest_version() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        assert_eq!(
            tables(&conn),
            vec![
                "agent_variables",
                "agents",
                "auth",
                "auto_compact_default",
                "default_agent",
                "file_roots",
                "folders",
                "hub_meta",
                "login_sessions",
                "machine_updates",
                "machines",
                "pictures",
                "plugin_auto",
                "plugin_checks",
                "plugin_marketplaces",
                "plugin_pending",
                "plugin_removals",
                "plugin_settings",
                "project_files",
                "project_switches",
                "push_subscriptions",
                "push_vapid",
                "recent_folders",
                "schedule_runs",
                "schedules",
                "schema_version",
                "service_accounts",
                "service_agents",
                "service_allowed",
                "service_apps",
                "service_clients",
                "service_lists",
                "service_projects",
                "service_sign_ins",
                "service_tools",
                "session_returns",
                "session_runs",
                "sessions",
                "started",
                "team_elsewhere",
                "team_mail",
                "teams",
                "terminal_folders",
                "terminal_settings",
                "terminals",
                "transfer_discards",
                "transfer_items",
                "transfer_placed",
                "transfers",
                "trash_items",
                "trash_roots",
                "workers"
            ]
        );
        let mode: String = conn
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mode, "wal");
        assert!(dir.path().join(DB_FILE).is_file());
    }

    #[test]
    fn store_at_the_latest_version_is_not_upgraded_again() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path()).unwrap();
        conn.execute("INSERT INTO auth (id, password_hash) VALUES (1, 'h')", [])
            .unwrap();
        drop(conn);
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM auth", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn store_newer_database_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path()).unwrap();
        conn.execute("UPDATE schema_version SET version = 99", [])
            .unwrap();
        drop(conn);
        let err = open(dir.path()).unwrap_err();
        assert!(matches!(err, StoreError::Newer));
        assert_eq!(
            err.to_string(),
            "This data folder was created by a newer version."
        );
    }

    #[test]
    fn store_failed_upgrade_rolls_back() {
        let dir = tempfile::tempdir().unwrap();
        drop(open_with(dir.path(), &MIGRATIONS[..1]).unwrap());
        let broken = [
            MIGRATIONS[0],
            "CREATE TABLE half_done (a INTEGER); THIS IS NOT SQL;",
        ];
        assert!(matches!(
            open_with(dir.path(), &broken),
            Err(StoreError::Sqlite(_))
        ));
        let conn = Connection::open(dir.path().join(DB_FILE)).unwrap();
        assert_eq!(version(&conn).unwrap(), 1);
        assert!(!tables(&conn).contains(&"half_done".to_string()));
    }

    #[test]
    fn store_version_1_is_upgraded_keeping_its_rows() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open_with(dir.path(), &MIGRATIONS[..1]).unwrap();
        conn.execute("INSERT INTO auth (id, password_hash) VALUES (1, 'h')", [])
            .unwrap();
        drop(conn);
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        assert!(tables(&conn).contains(&"agents".to_string()));
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM auth", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn store_agents_refuse_duplicate_folders_and_names() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path()).unwrap();
        let add = |id: &str, kind: &str, dir_key: &str, name_key: &str| {
            conn.execute(
                "INSERT INTO agents (id, kind, dir, dir_key, name, name_key)
                 VALUES (?1, ?2, NULL, ?3, ?4, ?4)",
                [id, kind, dir_key, name_key],
            )
        };
        add("1", "a", "", "one").unwrap();
        // '' is a value to a unique index, unlike NULL.
        assert!(add("2", "a", "", "two").is_err());
        add("3", "b", "", "three").unwrap();
        assert!(add("4", "c", "/x", "one").is_err());
    }

    #[test]
    fn sessions_table_is_created_and_upgraded() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path()).unwrap();
        let mut stmt = conn
            .prepare("SELECT name, type, \"notnull\", pk FROM pragma_table_info('sessions') ORDER BY cid")
            .unwrap();
        let columns: Vec<(String, String, bool, bool)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let expected = [
            ("id", "TEXT", false, true),
            ("agent_id", "TEXT", true, false),
            ("agent_session_id", "TEXT", true, false),
            ("cwd", "TEXT", true, false),
            ("title", "TEXT", true, false),
            ("updated_at", "INTEGER", true, false),
            ("attention", "TEXT", false, false),
            ("pinned_at", "INTEGER", false, false),
            ("last_sent_at", "INTEGER", false, false),
            ("title_by_user", "INTEGER", true, false),
            ("last_report_no", "INTEGER", true, false),
            ("schedule", "TEXT", false, false),
            ("auto_compact", "INTEGER", false, false),
        ];
        assert_eq!(
            columns,
            expected
                .iter()
                .map(|(n, t, nn, pk)| (n.to_string(), t.to_string(), *nn, *pk))
                .collect::<Vec<_>>()
        );
        let add = |id: &str, agent: &str, session: &str| {
            conn.execute(
                "INSERT INTO sessions (id, agent_id, agent_session_id, cwd, title, updated_at)
                 VALUES (?1, ?2, ?3, '/w', 't', 1)",
                [id, agent, session],
            )
        };
        add("1", "a", "s").unwrap();
        assert!(add("2", "a", "s").is_err());
        add("3", "b", "s").unwrap();
        add("4", "a", "t").unwrap();
        drop(stmt);
        drop(conn);

        let dir = tempfile::tempdir().unwrap();
        let conn = open_with(dir.path(), &MIGRATIONS[..2]).unwrap();
        conn.execute(
            "INSERT INTO agents (id, kind, dir, dir_key, name, name_key)
             VALUES ('a1', 'k', NULL, '', 'One', 'one')",
            [],
        )
        .unwrap();
        assert!(!tables(&conn).contains(&"sessions".to_string()));
        drop(conn);
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        assert!(tables(&conn).contains(&"sessions".to_string()));
        assert!(tables(&conn).contains(&"default_agent".to_string()));
        let name: String = conn
            .query_row("SELECT name FROM agents WHERE id = 'a1'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(name, "One");
    }

    #[test]
    fn migrates_to_no_session_resumes() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open_with(dir.path(), &MIGRATIONS[..7]).unwrap();
        conn.execute(
            "INSERT INTO sessions (id, agent_id, agent_session_id, cwd, title, updated_at)
             VALUES ('01A', 'a1', 's1', '/w', 'One', 7)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session_resumes (session_id, position) VALUES ('01A', 2), ('01A', 5)",
            [],
        )
        .unwrap();
        assert!(tables(&conn).contains(&"session_resumes".to_string()));
        drop(conn);
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        assert!(!tables(&conn).contains(&"session_resumes".to_string()));
        let index: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name = 'session_resumes_session_id'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(index, 0);
        let row: (String, String, String, String, String, i64) = conn
            .query_row(
                "SELECT id, agent_id, agent_session_id, cwd, title, updated_at FROM sessions",
                [],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(
            row,
            (
                "01A".into(),
                "a1".into(),
                "s1".into(),
                "/w".into(),
                "One".into(),
                7
            )
        );
    }

    #[test]
    fn migrates_to_session_marks() {
        let marks = |conn: &Connection| -> Vec<(String, String, bool)> {
            let mut stmt = conn
                .prepare(
                    "SELECT name, type, \"notnull\" FROM pragma_table_info('sessions')
                     WHERE name IN ('attention', 'pinned_at', 'last_sent_at') ORDER BY cid",
                )
                .unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        let expected = [
            ("attention".to_string(), "TEXT".to_string(), false),
            ("pinned_at".to_string(), "INTEGER".to_string(), false),
            ("last_sent_at".to_string(), "INTEGER".to_string(), false),
        ];

        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        assert_eq!(marks(&conn), expected);
        drop(conn);

        let dir = tempfile::tempdir().unwrap();
        let conn = open_with(dir.path(), &MIGRATIONS[..5]).unwrap();
        conn.execute(
            "INSERT INTO sessions (id, agent_id, agent_session_id, cwd, title, updated_at)
             VALUES ('01A', 'a1', 's1', '/w', 'One', 7)",
            [],
        )
        .unwrap();
        assert!(marks(&conn).is_empty());
        drop(conn);
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        assert_eq!(marks(&conn), expected);
        type Upgraded = (
            String,
            String,
            String,
            String,
            String,
            i64,
            Option<String>,
            Option<i64>,
            Option<i64>,
        );
        let row: Upgraded = conn
            .query_row(
                "SELECT id, agent_id, agent_session_id, cwd, title, updated_at, attention,
                        pinned_at, last_sent_at FROM sessions",
                [],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                        r.get(8)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(
            row,
            (
                "01A".into(),
                "a1".into(),
                "s1".into(),
                "/w".into(),
                "One".into(),
                7,
                None,
                None,
                None
            )
        );

        assert!(
            conn.execute("UPDATE sessions SET attention = 'other'", [])
                .is_err()
        );
        conn.execute("UPDATE sessions SET attention = 'failed'", [])
            .unwrap();
        conn.execute("UPDATE sessions SET attention = 'done'", [])
            .unwrap();
    }

    #[test]
    fn migrates_to_folders() {
        let columns = |conn: &Connection| -> Vec<(String, String, bool, bool)> {
            let mut stmt = conn
                .prepare(
                    "SELECT name, type, \"notnull\", pk FROM pragma_table_info('folders')
                     ORDER BY cid",
                )
                .unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        let expected: Vec<(String, String, bool, bool)> = [
            ("cwd_key", true),
            ("kind", false),
            ("repo_key", false),
            ("repo_name", false),
            ("repo_root", false),
            ("subpath", false),
            ("branch", false),
            ("head", false),
        ]
        .iter()
        .map(|(n, pk)| (n.to_string(), "TEXT".to_string(), false, *pk))
        .collect();

        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        assert_eq!(columns(&conn), expected);
        drop(conn);

        let dir = tempfile::tempdir().unwrap();
        let conn = open_with(dir.path(), &MIGRATIONS[..6]).unwrap();
        conn.execute(
            "INSERT INTO sessions (id, agent_id, agent_session_id, cwd, title, updated_at,
                                   pinned_at)
             VALUES ('01A', 'a1', 's1', '/w', 'One', 7, 9)",
            [],
        )
        .unwrap();
        let mut before = tables(&conn);
        assert!(!before.contains(&"folders".to_string()));
        assert!(!before.contains(&"pictures".to_string()));
        before.retain(|t| t != "session_resumes");
        drop(conn);
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        let mut after = tables(&conn);
        after.retain(|t| {
            ![
                "agent_variables",
                "auto_compact_default",
                "file_roots",
                "machine_updates",
                "plugin_auto",
                "plugin_checks",
                "plugin_marketplaces",
                "plugin_pending",
                "plugin_removals",
                "plugin_settings",
                "project_files",
                "project_switches",
                "schedule_runs",
                "schedules",
                "service_accounts",
                "service_agents",
                "service_allowed",
                "service_apps",
                "service_clients",
                "service_lists",
                "service_projects",
                "service_sign_ins",
                "service_tools",
                "team_elsewhere",
                "team_mail",
                "teams",
                "workers",
                "started",
                "session_returns",
                "session_runs",
                "folders",
                "hub_meta",
                "machines",
                "pictures",
                "push_subscriptions",
                "push_vapid",
                "recent_folders",
                "trash_items",
                "trash_roots",
                "transfer_discards",
                "transfer_items",
                "transfer_placed",
                "transfers",
                "terminal_folders",
                "terminal_settings",
                "terminals",
            ]
            .contains(&t.as_str())
        });
        assert_eq!(after, before);
        assert_eq!(columns(&conn), expected);
        let row: (String, String, i64, Option<i64>) = conn
            .query_row(
                "SELECT id, cwd, updated_at, pinned_at FROM sessions",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(row, ("01A".into(), "/w".into(), 7, Some(9)));
    }

    #[test]
    fn migrates_to_pictures() {
        let columns = |conn: &Connection| -> Vec<(String, String, bool, bool)> {
            let mut stmt = conn
                .prepare(
                    "SELECT name, type, \"notnull\", pk FROM pragma_table_info('pictures')
                     ORDER BY cid",
                )
                .unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        let indexes = |conn: &Connection| -> Vec<(String, String)> {
            let mut stmt = conn
                .prepare(
                    "SELECT il.name, ii.name
                     FROM pragma_index_list('pictures') AS il,
                          pragma_index_info(il.name) AS ii
                     WHERE il.origin = 'c'",
                )
                .unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        let expected: Vec<(String, String, bool, bool)> = [
            ("id", "TEXT", false, true),
            ("session", "TEXT", true, false),
            ("title", "TEXT", false, false),
            ("path", "TEXT", true, false),
            ("html", "BLOB", true, false),
            ("created_at", "INTEGER", true, false),
        ]
        .iter()
        .map(|(n, t, nn, pk)| (n.to_string(), t.to_string(), *nn, *pk))
        .collect();
        let index = vec![("pictures_created_at".to_string(), "created_at".to_string())];

        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path()).unwrap();
        assert_eq!(columns(&conn), expected);
        assert_eq!(indexes(&conn), index);
        drop(conn);

        let dir = tempfile::tempdir().unwrap();
        let conn = open_with(dir.path(), &MIGRATIONS[..8]).unwrap();
        conn.execute(
            "INSERT INTO sessions (id, agent_id, agent_session_id, cwd, title, updated_at)
             VALUES ('01A', 'a1', 's1', '/w', 'One', 7)",
            [],
        )
        .unwrap();
        let before = tables(&conn);
        assert!(!before.contains(&"pictures".to_string()));
        drop(conn);
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        let mut after = tables(&conn);
        after.retain(|t| {
            ![
                "agent_variables",
                "auto_compact_default",
                "file_roots",
                "machine_updates",
                "plugin_auto",
                "plugin_checks",
                "plugin_marketplaces",
                "plugin_pending",
                "plugin_removals",
                "plugin_settings",
                "project_files",
                "project_switches",
                "schedule_runs",
                "schedules",
                "service_accounts",
                "service_agents",
                "service_allowed",
                "service_apps",
                "service_clients",
                "service_lists",
                "service_projects",
                "service_sign_ins",
                "service_tools",
                "team_elsewhere",
                "team_mail",
                "teams",
                "workers",
                "started",
                "session_returns",
                "session_runs",
                "hub_meta",
                "machines",
                "pictures",
                "push_subscriptions",
                "push_vapid",
                "recent_folders",
                "trash_items",
                "trash_roots",
                "transfer_discards",
                "transfer_items",
                "transfer_placed",
                "transfers",
                "terminal_folders",
                "terminal_settings",
                "terminals",
            ]
            .contains(&t.as_str())
        });
        assert_eq!(after, before);
        assert_eq!(columns(&conn), expected);
        assert_eq!(indexes(&conn), index);
        let row: (String, String, i64) = conn
            .query_row("SELECT id, cwd, updated_at FROM sessions", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .unwrap();
        assert_eq!(row, ("01A".into(), "/w".into(), 7));
    }

    #[test]
    fn store_login_sessions_have_device_columns() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        let mut stmt = conn
            .prepare(
                "SELECT name, type, \"notnull\", dflt_value FROM pragma_table_info('login_sessions')
                 ORDER BY cid",
            )
            .unwrap();
        let columns: Vec<(String, String, bool, Option<String>)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let expected: Vec<(String, String, bool, Option<String>)> = [
            ("id_hash", "TEXT", false, None),
            ("expires_at", "INTEGER", true, None),
            ("extended_at", "INTEGER", true, None),
            ("device_id", "TEXT", false, None),
            ("name", "TEXT", false, None),
            ("created_at", "INTEGER", true, Some("0")),
            ("last_used_at", "INTEGER", false, None),
            ("unlock_failures", "INTEGER", true, Some("0")),
            ("passkey_id", "BLOB", false, None),
            ("passkey_key", "BLOB", false, None),
            ("passkey_alg", "INTEGER", false, None),
            ("passkey_count", "INTEGER", false, None),
        ]
        .iter()
        .map(|(n, t, nn, d)| (n.to_string(), t.to_string(), *nn, d.map(str::to_string)))
        .collect();
        assert_eq!(columns, expected);
        drop(stmt);
        let unique: Vec<String> = conn
            .prepare(
                "SELECT ii.name FROM pragma_index_list('login_sessions') AS il,
                                    pragma_index_info(il.name) AS ii
                 WHERE il.name = 'login_sessions_device_id' AND il.\"unique\" = 1",
            )
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(unique, vec!["device_id".to_string()]);
        let add = |id: &str, device: &str| {
            conn.execute(
                "INSERT INTO login_sessions (id_hash, expires_at, extended_at, device_id)
                 VALUES (?1, 1, 1, ?2)",
                [id, device],
            )
        };
        add("a", "d1").unwrap();
        assert!(add("b", "d1").is_err());
    }

    #[test]
    fn store_upgrade_fills_device_ids() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open_with(dir.path(), &MIGRATIONS[..9]).unwrap();
        conn.execute(
            "INSERT INTO login_sessions (id_hash, expires_at, extended_at)
             VALUES ('one', 100, 50), ('two', 200, 60)",
            [],
        )
        .unwrap();
        drop(conn);
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        type Row = (
            String,
            i64,
            String,
            Option<String>,
            i64,
            Option<i64>,
            i64,
            Option<Vec<u8>>,
            Option<Vec<u8>>,
            Option<i64>,
            Option<i64>,
        );
        let mut stmt = conn
            .prepare(
                "SELECT id_hash, expires_at, device_id, name, created_at, last_used_at,
                        unlock_failures, passkey_id, passkey_key, passkey_alg, passkey_count
                 FROM login_sessions ORDER BY id_hash",
            )
            .unwrap();
        let rows: Vec<Row> = stmt
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                    r.get(9)?,
                    r.get(10)?,
                ))
            })
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].0.as_str(), rows[0].1), ("one", 100));
        assert_eq!((rows[1].0.as_str(), rows[1].1), ("two", 200));
        for row in &rows {
            let id = &row.2;
            assert_eq!(id.len(), 32, "{id}");
            assert!(
                id.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
                "{id}"
            );
            assert_eq!(
                (&row.3, row.4, row.5, row.6, &row.7, &row.8, row.9, row.10),
                (&None, 0, None, 0, &None, &None, None, None)
            );
        }
        assert_ne!(rows[0].2, rows[1].2);
    }

    #[test]
    fn migrates_to_push() {
        let columns =
            |conn: &Connection, table: &str| -> Vec<(String, String, bool, bool, Option<String>)> {
                let mut stmt = conn
                    .prepare(
                        "SELECT name, type, \"notnull\", pk, dflt_value FROM pragma_table_info(?1)
                     ORDER BY cid",
                    )
                    .unwrap();
                stmt.query_map([table], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })
                .unwrap()
                .map(Result::unwrap)
                .collect()
            };
        let indexes = |conn: &Connection| -> Vec<(String, String)> {
            let mut stmt = conn
                .prepare(
                    "SELECT il.name, ii.name
                     FROM pragma_index_list('push_subscriptions') AS il,
                          pragma_index_info(il.name) AS ii
                     WHERE il.origin = 'c'",
                )
                .unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        let expect = |rows: &[(&str, &str, bool, bool, Option<&str>)]| {
            rows.iter()
                .map(|(n, t, nn, pk, d)| {
                    (
                        n.to_string(),
                        t.to_string(),
                        *nn,
                        *pk,
                        d.map(str::to_string),
                    )
                })
                .collect::<Vec<_>>()
        };
        let subscriptions = expect(&[
            ("endpoint", "TEXT", false, true, None),
            ("p256dh", "BLOB", true, false, None),
            ("auth", "BLOB", true, false, None),
            ("id_hash", "TEXT", true, false, None),
            ("gone", "INTEGER", true, false, Some("0")),
        ]);
        let vapid = expect(&[
            ("id", "INTEGER", false, true, None),
            ("pkcs8", "BLOB", true, false, None),
        ]);
        let index = vec![(
            "push_subscriptions_id_hash".to_string(),
            "id_hash".to_string(),
        )];
        let count = |conn: &Connection, table: &str| -> i64 {
            conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                .unwrap()
        };

        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        assert_eq!(columns(&conn, "push_subscriptions"), subscriptions);
        assert_eq!(columns(&conn, "push_vapid"), vapid);
        assert_eq!(indexes(&conn), index);
        assert!(
            conn.execute("INSERT INTO push_vapid (id, pkcs8) VALUES (2, x'00')", [])
                .is_err()
        );
        conn.execute("INSERT INTO push_vapid (id, pkcs8) VALUES (1, x'00')", [])
            .unwrap();
        assert!(
            conn.execute("INSERT INTO push_vapid (id, pkcs8) VALUES (1, x'01')", [])
                .is_err()
        );
        assert_eq!(count(&conn, "push_vapid"), 1);
        drop(conn);

        let dir = tempfile::tempdir().unwrap();
        let conn = open_with(dir.path(), &MIGRATIONS[..10]).unwrap();
        conn.execute(
            "INSERT INTO login_sessions (id_hash, expires_at, extended_at, device_id, name)
             VALUES ('h1', 100, 50, 'd1', 'Chrome on Windows')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions (id, agent_id, agent_session_id, cwd, title, updated_at)
             VALUES ('01A', 'a1', 's1', '/w', 'One', 7)",
            [],
        )
        .unwrap();
        let before = tables(&conn);
        assert!(!before.contains(&"push_subscriptions".to_string()));
        drop(conn);
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        let mut after = tables(&conn);
        after.retain(|t| {
            ![
                "agent_variables",
                "auto_compact_default",
                "file_roots",
                "machine_updates",
                "plugin_auto",
                "plugin_checks",
                "plugin_marketplaces",
                "plugin_pending",
                "plugin_removals",
                "plugin_settings",
                "project_files",
                "project_switches",
                "schedule_runs",
                "schedules",
                "service_accounts",
                "service_agents",
                "service_allowed",
                "service_apps",
                "service_clients",
                "service_lists",
                "service_projects",
                "service_sign_ins",
                "service_tools",
                "team_elsewhere",
                "team_mail",
                "teams",
                "workers",
                "started",
                "session_returns",
                "session_runs",
                "hub_meta",
                "machines",
                "push_subscriptions",
                "push_vapid",
                "recent_folders",
                "trash_items",
                "trash_roots",
                "transfer_discards",
                "transfer_items",
                "transfer_placed",
                "transfers",
                "terminal_folders",
                "terminal_settings",
                "terminals",
            ]
            .contains(&t.as_str())
        });
        assert_eq!(after, before);
        assert_eq!(columns(&conn, "push_subscriptions"), subscriptions);
        assert_eq!(columns(&conn, "push_vapid"), vapid);
        assert_eq!(count(&conn, "push_subscriptions"), 0);
        assert_eq!(count(&conn, "push_vapid"), 0);
        let login: (String, i64, String, String) = conn
            .query_row(
                "SELECT id_hash, expires_at, device_id, name FROM login_sessions",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(
            login,
            ("h1".into(), 100, "d1".into(), "Chrome on Windows".into())
        );
        let session: (String, String, i64) = conn
            .query_row("SELECT id, cwd, updated_at FROM sessions", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .unwrap();
        assert_eq!(session, ("01A".into(), "/w".into(), 7));
        assert_eq!(count(&conn, "login_sessions"), 1);
        assert_eq!(count(&conn, "sessions"), 1);
    }

    #[test]
    fn migrates_to_title_by_user() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open_with(dir.path(), &MIGRATIONS[..11]).unwrap();
        conn.execute(
            "INSERT INTO sessions (id, agent_id, agent_session_id, cwd, title, updated_at)
             VALUES ('01A', 'a1', 's1', '/w', 'One', 7)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO login_sessions (id_hash, expires_at, extended_at, device_id, name)
             VALUES ('h1', 100, 50, 'd1', 'Chrome on Windows')",
            [],
        )
        .unwrap();
        let before = tables(&conn);
        drop(conn);
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        let mut after = tables(&conn);
        after.retain(|t| {
            ![
                "agent_variables",
                "auto_compact_default",
                "file_roots",
                "machine_updates",
                "plugin_auto",
                "plugin_checks",
                "plugin_marketplaces",
                "plugin_pending",
                "plugin_removals",
                "plugin_settings",
                "project_files",
                "project_switches",
                "schedule_runs",
                "schedules",
                "service_accounts",
                "service_agents",
                "service_allowed",
                "service_apps",
                "service_clients",
                "service_lists",
                "service_projects",
                "service_sign_ins",
                "service_tools",
                "team_elsewhere",
                "team_mail",
                "teams",
                "workers",
                "started",
                "session_returns",
                "session_runs",
                "hub_meta",
                "machines",
                "recent_folders",
                "trash_items",
                "trash_roots",
                "transfer_discards",
                "transfer_items",
                "transfer_placed",
                "transfers",
                "terminal_folders",
                "terminal_settings",
                "terminals",
            ]
            .contains(&t.as_str())
        });
        assert_eq!(after, before);
        let row: (String, String, i64, i64) = conn
            .query_row(
                "SELECT id, title, updated_at, title_by_user FROM sessions",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(row, ("01A".into(), "One".into(), 7, 0));
        let login: String = conn
            .query_row("SELECT name FROM login_sessions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(login, "Chrome on Windows");
    }

    fn hub_meta_rows(conn: &Connection) -> i64 {
        conn.query_row("SELECT COUNT(*) FROM hub_meta", [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn migrates_to_hub_meta() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        assert_eq!(hub_meta_rows(&conn), 1);
        let id = hub_id(&conn).unwrap().unwrap();
        ulid::Ulid::from_string(&id).unwrap();
        assert!(
            conn.execute("INSERT INTO hub_meta (id, hub_id) VALUES (2, 'x')", [])
                .is_err()
        );
        drop(conn);

        let dir = tempfile::tempdir().unwrap();
        let conn = open_with(dir.path(), &MIGRATIONS[..12]).unwrap();
        conn.execute(
            "INSERT INTO sessions (id, agent_id, agent_session_id, cwd, title, updated_at)
             VALUES ('01A', 'a1', 's1', '/w', 'One', 7)",
            [],
        )
        .unwrap();
        let before = tables(&conn);
        drop(conn);
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        let mut after = tables(&conn);
        after.retain(|t| {
            ![
                "agent_variables",
                "auto_compact_default",
                "file_roots",
                "machine_updates",
                "plugin_auto",
                "plugin_checks",
                "plugin_marketplaces",
                "plugin_pending",
                "plugin_removals",
                "plugin_settings",
                "project_files",
                "project_switches",
                "schedule_runs",
                "schedules",
                "service_accounts",
                "service_agents",
                "service_allowed",
                "service_apps",
                "service_clients",
                "service_lists",
                "service_projects",
                "service_sign_ins",
                "service_tools",
                "team_elsewhere",
                "team_mail",
                "teams",
                "workers",
                "started",
                "session_returns",
                "session_runs",
                "hub_meta",
                "machines",
                "recent_folders",
                "trash_items",
                "trash_roots",
                "transfer_discards",
                "transfer_items",
                "transfer_placed",
                "transfers",
                "terminal_folders",
                "terminal_settings",
                "terminals",
            ]
            .contains(&t.as_str())
        });
        assert_eq!(after, before);
        assert_eq!(hub_meta_rows(&conn), 1);
        ulid::Ulid::from_string(&hub_id(&conn).unwrap().unwrap()).unwrap();
        let row: (String, String, i64) = conn
            .query_row("SELECT id, title, updated_at FROM sessions", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .unwrap();
        assert_eq!(row, ("01A".into(), "One".into(), 7));
    }

    fn insert_machine(conn: &Connection, id: &str, dedupe_key: &str) -> rusqlite::Result<usize> {
        conn.execute(
            "INSERT INTO machines (id, name, target, host_key_alias, remote_hub_id, dedupe_key, os,
                                   created_at)
             VALUES (?1, 'box', 'wc@box', 'alweice-x', NULL, ?2, 'linux', 5)",
            [id, dedupe_key],
        )
    }

    #[test]
    fn migrates_to_machines() {
        let columns = |conn: &Connection| -> Vec<(String, String, bool, bool)> {
            let mut stmt = conn
                .prepare(
                    "SELECT name, type, \"notnull\", pk FROM pragma_table_info('machines')
                     ORDER BY cid",
                )
                .unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        let expected: Vec<(String, String, bool, bool)> = [
            ("id", "TEXT", false, true),
            ("name", "TEXT", true, false),
            ("target", "TEXT", true, false),
            ("host_key_alias", "TEXT", true, false),
            ("remote_hub_id", "TEXT", false, false),
            ("dedupe_key", "TEXT", true, false),
            ("os", "TEXT", true, false),
            ("sessions_cache", "TEXT", false, false),
            ("created_at", "INTEGER", true, false),
            ("trusted_build", "TEXT", false, false),
            ("terminals_cache", "TEXT", false, false),
            ("connect_script", "TEXT", false, false),
        ]
        .iter()
        .map(|(n, t, nn, pk)| (n.to_string(), t.to_string(), *nn, *pk))
        .collect();

        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        assert_eq!(columns(&conn), expected);
        insert_machine(&conn, "m1", "hub-a").unwrap();
        assert!(insert_machine(&conn, "m2", "hub-a").is_err());
        insert_machine(&conn, "m2", "hub-b").unwrap();
        drop(conn);

        let dir = tempfile::tempdir().unwrap();
        let conn = open_with(dir.path(), &MIGRATIONS[..13]).unwrap();
        conn.execute(
            "INSERT INTO sessions (id, agent_id, agent_session_id, cwd, title, updated_at)
             VALUES ('01A', 'a1', 's1', '/w', 'One', 7)",
            [],
        )
        .unwrap();
        let id_before = hub_id(&conn).unwrap();
        let before = tables(&conn);
        assert!(!before.contains(&"machines".to_string()));
        drop(conn);
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        let mut after = tables(&conn);
        after.retain(|t| {
            ![
                "agent_variables",
                "auto_compact_default",
                "file_roots",
                "machine_updates",
                "plugin_auto",
                "plugin_checks",
                "plugin_marketplaces",
                "plugin_pending",
                "plugin_removals",
                "plugin_settings",
                "project_files",
                "project_switches",
                "schedule_runs",
                "schedules",
                "service_accounts",
                "service_agents",
                "service_allowed",
                "service_apps",
                "service_clients",
                "service_lists",
                "service_projects",
                "service_sign_ins",
                "service_tools",
                "team_elsewhere",
                "team_mail",
                "teams",
                "workers",
                "started",
                "session_returns",
                "session_runs",
                "machines",
                "recent_folders",
                "trash_items",
                "trash_roots",
                "transfer_discards",
                "transfer_items",
                "transfer_placed",
                "transfers",
                "terminal_folders",
                "terminal_settings",
                "terminals",
            ]
            .contains(&t.as_str())
        });
        assert_eq!(after, before);
        assert_eq!(columns(&conn), expected);
        assert_eq!(count_rows(&conn, "machines"), 0);
        assert_eq!(hub_id(&conn).unwrap(), id_before);
        let row: (String, String, i64) = conn
            .query_row("SELECT id, title, updated_at FROM sessions", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .unwrap();
        assert_eq!(row, ("01A".into(), "One".into(), 7));
    }

    fn insert_recent_folder(
        conn: &Connection,
        agent_id: &str,
        key: &str,
    ) -> rusqlite::Result<usize> {
        conn.execute(
            "INSERT INTO recent_folders (agent_id, folder_key, path, used) VALUES (?1, ?2, '/w', 1)",
            [agent_id, key],
        )
    }

    #[test]
    fn migrates_to_recent_folders() {
        let columns = |conn: &Connection| -> Vec<(String, String, bool, bool)> {
            let mut stmt = conn
                .prepare(
                    "SELECT name, type, \"notnull\", pk FROM pragma_table_info('recent_folders')
                     ORDER BY cid",
                )
                .unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        // `pk` is the column's place in the key (1, 2); read as a bool it says "in the key".
        let expected: Vec<(String, String, bool, bool)> = [
            ("agent_id", "TEXT", true, true),
            ("folder_key", "TEXT", true, true),
            ("path", "TEXT", true, false),
            ("used", "INTEGER", true, false),
        ]
        .iter()
        .map(|(n, t, nn, pk)| (n.to_string(), t.to_string(), *nn, *pk))
        .collect();

        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        assert_eq!(columns(&conn), expected);
        insert_recent_folder(&conn, "a1", "/w").unwrap();
        assert!(insert_recent_folder(&conn, "a1", "/w").is_err());
        insert_recent_folder(&conn, "a1", "/v").unwrap();
        insert_recent_folder(&conn, "a2", "/w").unwrap();
        drop(conn);

        let dir = tempfile::tempdir().unwrap();
        let conn = open_with(dir.path(), &MIGRATIONS[..14]).unwrap();
        conn.execute(
            "INSERT INTO sessions (id, agent_id, agent_session_id, cwd, title, updated_at)
             VALUES ('01A', 'a1', 's1', '/w', 'One', 7)",
            [],
        )
        .unwrap();
        let id_before = hub_id(&conn).unwrap();
        let before = tables(&conn);
        assert!(!before.contains(&"recent_folders".to_string()));
        drop(conn);
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        let mut after = tables(&conn);
        after.retain(|t| {
            ![
                "agent_variables",
                "auto_compact_default",
                "file_roots",
                "machine_updates",
                "plugin_auto",
                "plugin_checks",
                "plugin_marketplaces",
                "plugin_pending",
                "plugin_removals",
                "plugin_settings",
                "project_files",
                "project_switches",
                "schedule_runs",
                "schedules",
                "service_accounts",
                "service_agents",
                "service_allowed",
                "service_apps",
                "service_clients",
                "service_lists",
                "service_projects",
                "service_sign_ins",
                "service_tools",
                "team_elsewhere",
                "team_mail",
                "teams",
                "workers",
                "started",
                "session_returns",
                "session_runs",
                "recent_folders",
                "trash_items",
                "trash_roots",
                "transfer_discards",
                "transfer_items",
                "transfer_placed",
                "transfers",
                "terminal_folders",
                "terminal_settings",
                "terminals",
            ]
            .contains(&t.as_str())
        });
        assert_eq!(after, before);
        assert_eq!(columns(&conn), expected);
        assert_eq!(count_rows(&conn, "recent_folders"), 0);
        assert_eq!(hub_id(&conn).unwrap(), id_before);
        let row: (String, String, i64) = conn
            .query_row("SELECT id, title, updated_at FROM sessions", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .unwrap();
        assert_eq!(row, ("01A".into(), "One".into(), 7));
    }

    #[test]
    fn migrates_to_trash_roots() {
        let columns = |conn: &Connection| -> Vec<(String, String, bool, bool)> {
            let mut stmt = conn
                .prepare(
                    "SELECT name, type, \"notnull\", pk FROM pragma_table_info('trash_roots')
                     ORDER BY cid",
                )
                .unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        let expected = vec![("root".to_string(), "TEXT".to_string(), false, true)];
        let insert = |conn: &Connection, root: &str| {
            conn.execute("INSERT INTO trash_roots (root) VALUES (?1)", [root])
        };

        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        assert_eq!(columns(&conn), expected);
        insert(&conn, "/home/wc/.alweice-trash-x").unwrap();
        assert!(insert(&conn, "/home/wc/.alweice-trash-x").is_err());
        drop(conn);

        let dir = tempfile::tempdir().unwrap();
        let conn = open_with(dir.path(), &MIGRATIONS[..15]).unwrap();
        conn.execute(
            "INSERT INTO sessions (id, agent_id, agent_session_id, cwd, title, updated_at)
             VALUES ('01A', 'a1', 's1', '/w', 'One', 7)",
            [],
        )
        .unwrap();
        insert_recent_folder(&conn, "a1", "/w").unwrap();
        let id_before = hub_id(&conn).unwrap();
        let before = tables(&conn);
        assert!(!before.contains(&"trash_roots".to_string()));
        drop(conn);
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        let mut after = tables(&conn);
        after.retain(|t| {
            ![
                "agent_variables",
                "auto_compact_default",
                "file_roots",
                "machine_updates",
                "plugin_auto",
                "plugin_checks",
                "plugin_marketplaces",
                "plugin_pending",
                "plugin_removals",
                "plugin_settings",
                "project_files",
                "project_switches",
                "schedule_runs",
                "schedules",
                "service_accounts",
                "service_agents",
                "service_allowed",
                "service_apps",
                "service_clients",
                "service_lists",
                "service_projects",
                "service_sign_ins",
                "service_tools",
                "team_elsewhere",
                "team_mail",
                "teams",
                "workers",
                "started",
                "session_returns",
                "session_runs",
                "trash_roots",
                "trash_items",
                "transfer_placed",
                "transfers",
                "transfer_items",
                "transfer_discards",
                "terminal_folders",
                "terminal_settings",
                "terminals",
            ]
            .contains(&t.as_str())
        });
        assert_eq!(after, before);
        assert_eq!(columns(&conn), expected);
        assert_eq!(count_rows(&conn, "trash_roots"), 0);
        assert_eq!(count_rows(&conn, "recent_folders"), 1);
        assert_eq!(hub_id(&conn).unwrap(), id_before);
        let row: (String, String, i64) = conn
            .query_row("SELECT id, title, updated_at FROM sessions", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .unwrap();
        assert_eq!(row, ("01A".into(), "One".into(), 7));
    }

    #[test]
    fn migrates_to_trash_items() {
        let columns = |conn: &Connection| -> Vec<(String, String, bool, bool)> {
            let mut stmt = conn
                .prepare(
                    "SELECT name, type, \"notnull\", pk FROM pragma_table_info('trash_items')
                     ORDER BY cid",
                )
                .unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        let col = |name: &str, ty: &str, not_null: bool, pk: bool| {
            (name.to_string(), ty.to_string(), not_null, pk)
        };
        let expected = vec![
            col("id", "TEXT", false, true),
            col("root", "TEXT", true, false),
            col("original", "TEXT", true, false),
            col("name", "TEXT", true, false),
            col("kind", "TEXT", true, false),
            col("size", "INTEGER", false, false),
            col("at", "INTEGER", true, false),
            col("reason", "TEXT", true, false),
        ];
        let at_index = |conn: &Connection| -> Vec<String> {
            let mut stmt = conn
                .prepare("SELECT name FROM pragma_index_info('trash_items_at')")
                .unwrap();
            stmt.query_map([], |r| r.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };

        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        assert_eq!(columns(&conn), expected);
        assert_eq!(at_index(&conn), vec!["at".to_string()]);
        drop(conn);

        let dir = tempfile::tempdir().unwrap();
        let conn = open_with(dir.path(), &MIGRATIONS[..16]).unwrap();
        conn.execute(
            "INSERT INTO sessions (id, agent_id, agent_session_id, cwd, title, updated_at)
             VALUES ('01A', 'a1', 's1', '/w', 'One', 7)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO trash_roots (root) VALUES ('/home/wc/.alweice-trash-x')",
            [],
        )
        .unwrap();
        let id_before = hub_id(&conn).unwrap();
        let before = tables(&conn);
        assert!(!before.contains(&"trash_items".to_string()));
        drop(conn);
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        let mut after = tables(&conn);
        after.retain(|t| {
            ![
                "agent_variables",
                "auto_compact_default",
                "file_roots",
                "machine_updates",
                "plugin_auto",
                "plugin_checks",
                "plugin_marketplaces",
                "plugin_pending",
                "plugin_removals",
                "plugin_settings",
                "project_files",
                "project_switches",
                "schedule_runs",
                "schedules",
                "service_accounts",
                "service_agents",
                "service_allowed",
                "service_apps",
                "service_clients",
                "service_lists",
                "service_projects",
                "service_sign_ins",
                "service_tools",
                "team_elsewhere",
                "team_mail",
                "teams",
                "workers",
                "started",
                "session_returns",
                "session_runs",
                "trash_items",
                "transfer_placed",
                "transfers",
                "transfer_items",
                "transfer_discards",
                "terminal_folders",
                "terminal_settings",
                "terminals",
            ]
            .contains(&t.as_str())
        });
        assert_eq!(after, before);
        assert_eq!(columns(&conn), expected);
        assert_eq!(count_rows(&conn, "trash_items"), 0);
        assert_eq!(count_rows(&conn, "trash_roots"), 1);
        assert_eq!(hub_id(&conn).unwrap(), id_before);
        let row: (String, String, i64) = conn
            .query_row("SELECT id, title, updated_at FROM sessions", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .unwrap();
        assert_eq!(row, ("01A".into(), "One".into(), 7));
    }

    #[test]
    fn migrates_to_transfer_placed() {
        let columns = |conn: &Connection| -> Vec<(String, String, bool, bool)> {
            let mut stmt = conn
                .prepare(
                    "SELECT name, type, \"notnull\", pk FROM pragma_table_info('transfer_placed')
                     ORDER BY cid",
                )
                .unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        let col = |name: &str, ty: &str, not_null: bool, pk: bool| {
            (name.to_string(), ty.to_string(), not_null, pk)
        };
        let expected = vec![
            col("id", "TEXT", false, true),
            col("path", "TEXT", true, false),
            col("sha256", "TEXT", true, false),
            col("at", "INTEGER", true, false),
        ];

        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        assert_eq!(columns(&conn), expected);
        drop(conn);

        let dir = tempfile::tempdir().unwrap();
        let conn = open_with(dir.path(), &MIGRATIONS[..17]).unwrap();
        conn.execute(
            "INSERT INTO sessions (id, agent_id, agent_session_id, cwd, title, updated_at)
             VALUES ('01A', 'a1', 's1', '/w', 'One', 7)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO trash_items (id, root, original, name, kind, size, at, reason)
             VALUES ('01B', '/t', '/w/x', 'x', 'file', 3, 9, 'deleted')",
            [],
        )
        .unwrap();
        let id_before = hub_id(&conn).unwrap();
        let before = tables(&conn);
        assert!(!before.contains(&"transfer_placed".to_string()));
        drop(conn);
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        let mut after = tables(&conn);
        after.retain(|t| {
            ![
                "agent_variables",
                "auto_compact_default",
                "file_roots",
                "machine_updates",
                "plugin_auto",
                "plugin_checks",
                "plugin_marketplaces",
                "plugin_pending",
                "plugin_removals",
                "plugin_settings",
                "project_files",
                "project_switches",
                "schedule_runs",
                "schedules",
                "service_accounts",
                "service_agents",
                "service_allowed",
                "service_apps",
                "service_clients",
                "service_lists",
                "service_projects",
                "service_sign_ins",
                "service_tools",
                "team_elsewhere",
                "team_mail",
                "teams",
                "workers",
                "started",
                "session_returns",
                "session_runs",
                "transfer_placed",
                "transfers",
                "transfer_items",
                "transfer_discards",
                "terminal_folders",
                "terminal_settings",
                "terminals",
            ]
            .contains(&t.as_str())
        });
        assert_eq!(after, before);
        assert_eq!(columns(&conn), expected);
        assert_eq!(count_rows(&conn, "transfer_placed"), 0);
        assert_eq!(count_rows(&conn, "trash_items"), 1);
        assert_eq!(hub_id(&conn).unwrap(), id_before);
        let row: (String, String, i64) = conn
            .query_row("SELECT id, title, updated_at FROM sessions", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .unwrap();
        assert_eq!(row, ("01A".into(), "One".into(), 7));
    }

    #[test]
    fn migrates_to_transfers() {
        let columns = |conn: &Connection, table: &str| -> Vec<(String, String, bool, i64)> {
            let mut stmt = conn
                .prepare(&format!(
                    "SELECT name, type, \"notnull\", pk FROM pragma_table_info('{table}')
                     ORDER BY cid"
                ))
                .unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        let col = |name: &str, ty: &str, not_null: bool, pk: i64| {
            (name.to_string(), ty.to_string(), not_null, pk)
        };
        let transfers = vec![
            col("id", "TEXT", false, 1),
            col("op", "TEXT", true, 0),
            col("from_machine", "TEXT", true, 0),
            col("to_machine", "TEXT", true, 0),
            col("dest", "TEXT", true, 0),
            col("name", "TEXT", true, 0),
            col("count", "INTEGER", true, 0),
            col("state", "TEXT", true, 0),
            col("wait", "TEXT", false, 0),
            col("files", "INTEGER", true, 0),
            col("done_files", "INTEGER", true, 0),
            col("bytes", "INTEGER", true, 0),
            col("done_bytes", "INTEGER", true, 0),
            col("failed", "INTEGER", true, 0),
            col("no_trash", "TEXT", false, 0),
            col("seq", "INTEGER", true, 0),
            col("at", "INTEGER", true, 0),
            col("ended", "INTEGER", false, 0),
        ];
        let items = vec![
            col("transfer", "TEXT", true, 1),
            col("seq", "INTEGER", true, 2),
            col("top", "TEXT", true, 0),
            col("rel", "TEXT", true, 0),
            col("kind", "TEXT", false, 0),
            col("size", "INTEGER", false, 0),
            col("mtime", "INTEGER", false, 0),
            col("mode", "INTEGER", false, 0),
            col("target", "TEXT", false, 0),
            col("dest_rel", "TEXT", true, 0),
            col("answer", "TEXT", true, 0),
            col("state", "TEXT", true, 0),
            col("error", "TEXT", false, 0),
            col("saved_as", "TEXT", false, 0),
            col("entry", "TEXT", false, 0),
            col("trash", "INTEGER", false, 0),
        ];
        let discards = vec![
            col("machine", "TEXT", true, 1),
            col("id", "TEXT", true, 2),
            col("dest", "TEXT", true, 0),
        ];
        let index = |conn: &Connection, name: &str| -> Vec<String> {
            let mut stmt = conn
                .prepare(&format!("SELECT name FROM pragma_index_info('{name}')"))
                .unwrap();
            stmt.query_map([], |r| r.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        let check = |conn: &Connection| {
            assert_eq!(columns(conn, "transfers"), transfers);
            assert_eq!(columns(conn, "transfer_items"), items);
            assert_eq!(columns(conn, "transfer_discards"), discards);
            assert_eq!(index(conn, "transfers_state"), vec!["state".to_string()]);
            assert_eq!(index(conn, "transfers_ended"), vec!["ended".to_string()]);
        };

        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        check(&conn);
        drop(conn);

        let dir = tempfile::tempdir().unwrap();
        let conn = open_with(dir.path(), &MIGRATIONS[..18]).unwrap();
        conn.execute(
            "INSERT INTO sessions (id, agent_id, agent_session_id, cwd, title, updated_at)
             VALUES ('01A', 'a1', 's1', '/w', 'One', 7)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO transfer_placed (id, path, sha256, at) VALUES ('01B-0', '/w/x', '', 9)",
            [],
        )
        .unwrap();
        let id_before = hub_id(&conn).unwrap();
        let before = tables(&conn);
        assert!(!before.contains(&"transfers".to_string()));
        drop(conn);
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        let mut after = tables(&conn);
        after.retain(|t| {
            ![
                "agent_variables",
                "auto_compact_default",
                "file_roots",
                "machine_updates",
                "plugin_auto",
                "plugin_checks",
                "plugin_marketplaces",
                "plugin_pending",
                "plugin_removals",
                "plugin_settings",
                "project_files",
                "project_switches",
                "schedule_runs",
                "schedules",
                "service_accounts",
                "service_agents",
                "service_allowed",
                "service_apps",
                "service_clients",
                "service_lists",
                "service_projects",
                "service_sign_ins",
                "service_tools",
                "team_elsewhere",
                "team_mail",
                "teams",
                "workers",
                "started",
                "session_returns",
                "session_runs",
                "transfers",
                "transfer_items",
                "transfer_discards",
                "terminal_folders",
                "terminal_settings",
                "terminals",
            ]
            .contains(&t.as_str())
        });
        assert_eq!(after, before);
        check(&conn);
        for table in ["transfers", "transfer_items", "transfer_discards"] {
            assert_eq!(count_rows(&conn, table), 0);
        }
        assert_eq!(count_rows(&conn, "transfer_placed"), 1);
        assert_eq!(hub_id(&conn).unwrap(), id_before);
        let row: (String, String, i64) = conn
            .query_row("SELECT id, title, updated_at FROM sessions", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .unwrap();
        assert_eq!(row, ("01A".into(), "One".into(), 7));
    }

    #[test]
    fn migrates_to_file_roots() {
        let columns = |conn: &Connection| -> Vec<(String, String, bool, bool)> {
            let mut stmt = conn
                .prepare(
                    "SELECT name, type, \"notnull\", pk FROM pragma_table_info('file_roots')
                     ORDER BY cid",
                )
                .unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        let col = |name: &str, ty: &str, not_null: bool, pk: bool| {
            (name.to_string(), ty.to_string(), not_null, pk)
        };
        let expected = vec![
            col("folder_key", "TEXT", false, true),
            col("path", "TEXT", true, false),
            col("used", "INTEGER", true, false),
        ];

        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path()).unwrap();
        assert_eq!(columns(&conn), expected);
        drop(conn);

        let dir = tempfile::tempdir().unwrap();
        let conn = open_with(dir.path(), &MIGRATIONS[..19]).unwrap();
        conn.execute(
            "INSERT INTO recent_folders (agent_id, folder_key, path, used)
             VALUES ('a1', '/w', '/w', 3)",
            [],
        )
        .unwrap();
        let id_before = hub_id(&conn).unwrap();
        let before = tables(&conn);
        assert!(!before.contains(&"file_roots".to_string()));
        drop(conn);
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        let mut after = tables(&conn);
        after.retain(|t| {
            ![
                "agent_variables",
                "auto_compact_default",
                "file_roots",
                "machine_updates",
                "plugin_auto",
                "plugin_checks",
                "plugin_marketplaces",
                "plugin_pending",
                "plugin_removals",
                "plugin_settings",
                "project_files",
                "project_switches",
                "schedule_runs",
                "schedules",
                "service_accounts",
                "service_agents",
                "service_allowed",
                "service_apps",
                "service_clients",
                "service_lists",
                "service_projects",
                "service_sign_ins",
                "service_tools",
                "team_elsewhere",
                "team_mail",
                "teams",
                "workers",
                "started",
                "session_returns",
                "session_runs",
                "terminal_folders",
                "terminal_settings",
                "terminals",
            ]
            .contains(&t.as_str())
        });
        assert_eq!(after, before);
        assert_eq!(columns(&conn), expected);
        assert_eq!(count_rows(&conn, "file_roots"), 0);
        assert_eq!(count_rows(&conn, "recent_folders"), 1);
        assert_eq!(hub_id(&conn).unwrap(), id_before);
    }

    #[test]
    fn plugins_tables() {
        let columns = |conn: &Connection, table: &str| -> Vec<(String, String, bool, i64)> {
            let mut stmt = conn
                .prepare(
                    "SELECT name, type, \"notnull\", pk FROM pragma_table_info(?1) ORDER BY cid",
                )
                .unwrap();
            stmt.query_map([table], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .unwrap()
            .map(Result::unwrap)
            .collect()
        };
        let col = |name: &str, ty: &str, not_null: bool, pk: i64| {
            (name.to_string(), ty.to_string(), not_null, pk)
        };
        let marketplaces = vec![
            col("id", "TEXT", false, 1),
            col("name", "TEXT", true, 0),
            col("url", "TEXT", true, 0),
            col("url_key", "TEXT", true, 0),
            col("commit_id", "TEXT", true, 0),
            col("refreshed_at", "INTEGER", true, 0),
            col("added_at", "INTEGER", true, 0),
            col("auto_update", "INTEGER", true, 0),
            col("failing_since", "INTEGER", false, 0),
            col("told", "TEXT", true, 0),
        ];
        let checks = vec![
            col("marketplace_id", "TEXT", true, 1),
            col("plugin", "TEXT", true, 2),
            col("commit_id", "TEXT", true, 0),
            col("result", "TEXT", true, 0),
        ];

        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path()).unwrap();
        assert_eq!(columns(&conn, "plugin_marketplaces"), marketplaces);
        assert_eq!(columns(&conn, "plugin_checks"), checks);

        let add = |id: &str, name: &str, key: &str| {
            conn.execute(
                "INSERT INTO plugin_marketplaces
                     (id, name, url, url_key, commit_id, refreshed_at, added_at)
                 VALUES (?1, ?2, 'https://x.example/r.git', ?3, 'c1', 1, 1)",
                [id, name, key],
            )
        };
        let check = |marketplace: &str, plugin: &str| {
            conn.execute(
                "INSERT INTO plugin_checks (marketplace_id, plugin, commit_id, result)
                 VALUES (?1, ?2, 'c1', '{}')",
                [marketplace, plugin],
            )
        };
        add("1", "one", "x.example/one").unwrap();
        assert!(add("2", "one", "x.example/two").is_err());
        assert!(add("2", "two", "x.example/one").is_err());
        add("2", "two", "x.example/two").unwrap();
        check("1", "jira").unwrap();
        assert!(check("1", "jira").is_err());
        check("1", "jenkins").unwrap();
        check("2", "jira").unwrap();
        assert!(check("3", "jira").is_err());
        conn.execute("DELETE FROM plugin_marketplaces WHERE id = '1'", [])
            .unwrap();
        let left: String = conn
            .query_row(
                "SELECT group_concat(marketplace_id || plugin) FROM plugin_checks",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(left, "2jira");
        drop(conn);

        let dir = tempfile::tempdir().unwrap();
        let conn = open_with(dir.path(), &MIGRATIONS[..20]).unwrap();
        conn.execute(
            "INSERT INTO file_roots (folder_key, path, used) VALUES ('/w', '/w', 3)",
            [],
        )
        .unwrap();
        let id_before = hub_id(&conn).unwrap();
        let before = tables(&conn);
        drop(conn);
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        let mut after = tables(&conn);
        after.retain(|t| {
            ![
                "agent_variables",
                "auto_compact_default",
                "machine_updates",
                "plugin_auto",
                "plugin_checks",
                "plugin_marketplaces",
                "plugin_pending",
                "plugin_removals",
                "plugin_settings",
                "project_files",
                "project_switches",
                "schedule_runs",
                "schedules",
                "service_accounts",
                "service_agents",
                "service_allowed",
                "service_apps",
                "service_clients",
                "service_lists",
                "service_projects",
                "service_sign_ins",
                "service_tools",
                "team_elsewhere",
                "team_mail",
                "teams",
                "workers",
                "started",
                "session_returns",
                "session_runs",
                "terminal_folders",
                "terminal_settings",
                "terminals",
            ]
            .contains(&t.as_str())
        });
        assert_eq!(after, before);
        assert_eq!(columns(&conn, "plugin_marketplaces"), marketplaces);
        assert_eq!(columns(&conn, "plugin_checks"), checks);
        assert_eq!(count_rows(&conn, "plugin_marketplaces"), 0);
        assert_eq!(count_rows(&conn, "plugin_checks"), 0);
        assert_eq!(count_rows(&conn, "file_roots"), 1);
        assert_eq!(hub_id(&conn).unwrap(), id_before);
    }

    #[test]
    fn project_plugins_table() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path()).unwrap();
        assert_eq!(count_rows(&conn, "project_switches"), 0);
        drop(conn);

        let dir = tempfile::tempdir().unwrap();
        let conn = open_with(dir.path(), &MIGRATIONS[..21]).unwrap();
        conn.execute(
            "INSERT INTO plugin_marketplaces
                 (id, name, url, url_key, commit_id, refreshed_at, added_at)
             VALUES ('1', 'one', 'https://x.example/r.git', 'x.example/r', 'c1', 1, 1)",
            [],
        )
        .unwrap();
        let id_before = hub_id(&conn).unwrap();
        let before = tables(&conn);
        assert!(!before.contains(&"project_switches".to_string()));
        drop(conn);
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        let mut after = tables(&conn);
        after.retain(|t| {
            ![
                "agent_variables",
                "auto_compact_default",
                "machine_updates",
                "plugin_auto",
                "plugin_pending",
                "plugin_removals",
                "plugin_settings",
                "project_files",
                "project_switches",
                "schedule_runs",
                "schedules",
                "service_accounts",
                "service_agents",
                "service_allowed",
                "service_apps",
                "service_clients",
                "service_lists",
                "service_projects",
                "service_sign_ins",
                "service_tools",
                "team_elsewhere",
                "team_mail",
                "teams",
                "workers",
                "started",
                "session_returns",
                "session_runs",
                "terminal_folders",
                "terminal_settings",
                "terminals",
            ]
            .contains(&t.as_str())
        });
        assert_eq!(after, before);
        assert_eq!(count_rows(&conn, "project_switches"), 0);
        assert_eq!(count_rows(&conn, "plugin_marketplaces"), 1);
        assert_eq!(hub_id(&conn).unwrap(), id_before);
    }

    #[test]
    fn plugin_pending_table() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path()).unwrap();
        assert_eq!(count_rows(&conn, "plugin_pending"), 0);
        drop(conn);

        let dir = tempfile::tempdir().unwrap();
        let conn = open_with(dir.path(), &MIGRATIONS[..22]).unwrap();
        conn.execute_batch(
            "INSERT INTO agents (id, kind, dir, dir_key, name, name_key)
             VALUES ('a', 'x', '/a', '/a', 'A', 'a');
             INSERT INTO project_plugins (agent_id, project_key, plugin, is_on)
             VALUES ('a', 'p', 'jira', 0);",
        )
        .unwrap();
        let id_before = hub_id(&conn).unwrap();
        let mut before = tables(&conn);
        assert!(!before.contains(&"plugin_pending".to_string()));
        drop(conn);
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        let mut after = tables(&conn);
        after.retain(|t| {
            ![
                "agent_variables",
                "auto_compact_default",
                "machine_updates",
                "plugin_auto",
                "plugin_pending",
                "plugin_removals",
                "plugin_settings",
                "project_files",
                "project_switches",
                "schedule_runs",
                "schedules",
                "service_accounts",
                "service_agents",
                "service_allowed",
                "service_apps",
                "service_clients",
                "service_lists",
                "service_projects",
                "service_sign_ins",
                "service_tools",
                "team_elsewhere",
                "team_mail",
                "teams",
                "workers",
                "started",
                "session_returns",
                "session_runs",
                "terminal_folders",
                "terminal_settings",
                "terminals",
            ]
            .contains(&t.as_str())
        });
        before.retain(|t| t != "project_plugins");
        assert_eq!(after, before);
        assert_eq!(count_rows(&conn, "plugin_pending"), 0);
        assert_eq!(count_rows(&conn, "project_switches"), 1);
        assert_eq!(count_rows(&conn, "agents"), 1);
        assert_eq!(hub_id(&conn).unwrap(), id_before);
    }

    #[test]
    fn started_table() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open_with(dir.path(), &MIGRATIONS[..24]).unwrap();
        conn.execute_batch(
            "INSERT INTO machines (id, name, target, host_key_alias, dedupe_key, os, created_at)
             VALUES ('m1', 'one', 'one', 'a1', 'd1', 'linux', 1),
                    ('m2', 'two', 'two', 'a2', 'd2', 'linux', 2);",
        )
        .unwrap();
        drop(conn);
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        assert_eq!(count_rows(&conn, "started"), 0);
        assert_eq!(count_rows(&conn, "machines"), 2);

        conn.execute_batch(
            "INSERT INTO started (machine_id, session_id, launch)
             VALUES ('m1', 's', 'x'), ('m2', 's', 'y');
             DELETE FROM machines WHERE id = 'm1';",
        )
        .unwrap();
        let left: String = conn
            .query_row("SELECT machine_id FROM started", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, "m2");
    }

    #[test]
    fn launches_from_before_terminals_are_of_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open_with(dir.path(), &MIGRATIONS[..37]).unwrap();
        insert_machine(&conn, "m1", "hub-a").unwrap();
        conn.execute_batch(
            "INSERT INTO started (machine_id, session_id, launch) VALUES ('m1', 's', 'x');",
        )
        .unwrap();
        drop(conn);
        let conn = open(dir.path()).unwrap();
        let read = |r: &rusqlite::Row| Ok((r.get(0)?, r.get(1)?, r.get(2)?));
        let sql = "SELECT session_id, launch, kind FROM started";
        let kept: (String, String, String) = conn.query_row(sql, [], read).unwrap();
        assert_eq!(kept, ("s".into(), "x".into(), "session".into()));
    }

    #[test]
    fn plugin_settings_table() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path()).unwrap();
        assert_eq!(count_rows(&conn, "plugin_settings"), 0);
        drop(conn);

        let dir = tempfile::tempdir().unwrap();
        let conn = open_with(dir.path(), &MIGRATIONS[..25]).unwrap();
        conn.execute_batch(
            "INSERT INTO agents (id, kind, dir, dir_key, name, name_key)
             VALUES ('a', 'x', '/a', '/a', 'A', 'a');
             INSERT INTO plugin_pending (agent_id, plugin, is_on, had_ours)
             VALUES ('a', 'jira', 1, 1);",
        )
        .unwrap();
        let id_before = hub_id(&conn).unwrap();
        let mut before = tables(&conn);
        assert!(!before.contains(&"plugin_settings".to_string()));
        drop(conn);
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        let mut after = tables(&conn);
        after.retain(|t| {
            ![
                "agent_variables",
                "auto_compact_default",
                "machine_updates",
                "plugin_auto",
                "plugin_removals",
                "plugin_settings",
                "project_files",
                "project_switches",
                "schedule_runs",
                "schedules",
                "service_accounts",
                "service_agents",
                "service_allowed",
                "service_apps",
                "service_clients",
                "service_lists",
                "service_projects",
                "service_sign_ins",
                "service_tools",
                "team_elsewhere",
                "team_mail",
                "teams",
                "workers",
                "session_returns",
                "session_runs",
                "terminal_folders",
                "terminal_settings",
                "terminals",
            ]
            .contains(&t.as_str())
        });
        before.retain(|t| t != "project_plugins");
        assert_eq!(after, before);
        assert_eq!(count_rows(&conn, "plugin_settings"), 0);
        assert_eq!(count_rows(&conn, "plugin_pending"), 1);
        assert_eq!(count_rows(&conn, "agents"), 1);
        assert_eq!(hub_id(&conn).unwrap(), id_before);
    }

    #[test]
    fn plugin_removals_table() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path()).unwrap();
        assert_eq!(count_rows(&conn, "plugin_removals"), 0);
        conn.execute_batch("INSERT INTO plugin_removals (plugin) VALUES ('jira')")
            .unwrap();
        let again = "INSERT INTO plugin_removals (plugin) VALUES ('JIRA')";
        assert!(conn.execute(again, []).is_err());
        drop(conn);

        let dir = tempfile::tempdir().unwrap();
        let conn = open_with(dir.path(), &MIGRATIONS[..26]).unwrap();
        conn.execute_batch(
            "INSERT INTO agents (id, kind, dir, dir_key, name, name_key)
             VALUES ('a', 'x', '/a', '/a', 'A', 'a');
             INSERT INTO plugin_pending (agent_id, plugin, is_on, had_ours)
             VALUES ('a', 'jira', 1, 1);
             INSERT INTO plugin_settings (agent_id, plugin, is_on) VALUES ('a', 'jira', 1);",
        )
        .unwrap();
        let id_before = hub_id(&conn).unwrap();
        let mut before = tables(&conn);
        assert!(!before.contains(&"plugin_removals".to_string()));
        drop(conn);
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        let mut after = tables(&conn);
        after.retain(|t| {
            ![
                "agent_variables",
                "auto_compact_default",
                "machine_updates",
                "plugin_auto",
                "plugin_removals",
                "project_files",
                "project_switches",
                "schedule_runs",
                "schedules",
                "service_accounts",
                "service_agents",
                "service_allowed",
                "service_apps",
                "service_clients",
                "service_lists",
                "service_projects",
                "service_sign_ins",
                "service_tools",
                "team_elsewhere",
                "team_mail",
                "teams",
                "workers",
                "session_returns",
                "session_runs",
                "terminal_folders",
                "terminal_settings",
                "terminals",
            ]
            .contains(&t.as_str())
        });
        before.retain(|t| t != "project_plugins");
        assert_eq!(after, before);
        assert_eq!(count_rows(&conn, "plugin_removals"), 0);
        for table in ["agents", "plugin_pending", "plugin_settings"] {
            assert_eq!(count_rows(&conn, table), 1, "{table}");
        }
        assert_eq!(hub_id(&conn).unwrap(), id_before);
    }

    #[test]
    fn project_switches_table() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open_with(dir.path(), &MIGRATIONS[..27]).unwrap();
        conn.execute_batch(
            "INSERT INTO agents (id, kind, dir, dir_key, name, name_key)
             VALUES ('a', 'x', '/a', '/a', 'A', 'a'), ('b', 'x', '/b', '/b', 'B', 'b'),
                    ('c', 'y', '/c', '/c', 'C', 'c');
             INSERT INTO project_plugins (agent_id, project_key, plugin, is_on)
             VALUES ('a', 'p', 'same', 1), ('b', 'p', 'same', 1),
                    ('a', 'p', 'differs', 1), ('b', 'p', 'differs', 0),
                    ('b', 'p', 'one', 1),
                    ('a', 'p', 'Cased', 0), ('b', 'p', 'cased', 1),
                    ('a', 'q', 'differs', 1), ('c', 'p', 'differs', 1);",
        )
        .unwrap();
        drop(conn);
        let conn = open(dir.path()).unwrap();
        let mut rows = conn
            .prepare(
                "SELECT kind || ' ' || project_key || ' ' || plugin || ' ' || is_on
                 FROM project_switches ORDER BY 1",
            )
            .unwrap();
        let rows = rows.query_map([], |r| r.get(0)).unwrap();
        let rows: Vec<String> = rows.map(Result::unwrap).collect();
        assert_eq!(
            rows,
            [
                "x p Cased 0",
                "x p differs 0",
                "x p one 1",
                "x p same 1",
                "x q differs 1",
                "y p differs 1",
            ]
        );
        assert!(!tables(&conn).contains(&"project_plugins".to_string()));
        assert_eq!(count_rows(&conn, "project_files"), 0);
        assert_eq!(count_rows(&conn, "agents"), 3);

        let again = "INSERT INTO project_switches (kind, project_key, plugin, is_on)
                     VALUES ('x', 'p', 'ONE', 0)";
        assert!(conn.execute(again, []).is_err());
    }

    #[test]
    fn upgrade_32_keeps_one_value_of_a_name_for_each_agent() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path()).unwrap();
        conn.execute(
            "INSERT INTO agents (id, kind, dir, dir_key, name, name_key)
             VALUES ('a1', 'x', NULL, '', 'work', 'work')",
            [],
        )
        .unwrap();
        let add = |name: &str, agent: Option<&str>| {
            conn.execute(
                "INSERT INTO agent_variables (name, agent_id, value) VALUES (?1, ?2, 'v')",
                (name, agent),
            )
        };
        add("X", None).unwrap();
        add("x", None).unwrap();
        add("X", Some("a1")).unwrap();
        assert!(add("X", None).is_err());
        assert!(add("X", Some("a1")).is_err());
        assert!(add("X", Some("nobody")).is_err());

        conn.execute("DELETE FROM agents", []).unwrap();
        assert_eq!(count_rows(&conn, "agent_variables"), 2);
    }

    #[test]
    fn session_returns_table() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open_with(dir.path(), &MIGRATIONS[..37]).unwrap();
        for id in ["01A", "01B"] {
            conn.execute(
                "INSERT INTO sessions (id, agent_id, agent_session_id, cwd, title, updated_at)
                 VALUES (?1, 'a1', ?1, '/w', 'One', 7)",
                [id],
            )
            .unwrap();
        }
        let mut before = tables(&conn);
        drop(conn);

        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        let added = [
            "machine_updates",
            "schedule_runs",
            "schedules",
            "service_accounts",
            "service_lists",
            "session_returns",
            "session_runs",
            "auto_compact_default",
        ];
        before.extend(added.map(str::to_string));
        before.sort();
        assert_eq!(tables(&conn), before);
        assert_eq!(count_rows(&conn, "sessions"), 2);
        assert_eq!(count_rows(&conn, "session_returns"), 0);

        let add = |session: &str| {
            conn.execute(
                "INSERT INTO session_returns
                    (session_id, event, from_version, written_at, go_on, schedules, unanswered, unread)
                 VALUES (?1, 'update', '1.0.0', 9, 1, 0, 0, '[]')",
                [session],
            )
        };
        assert!(add("01C").is_err());
        add("01A").unwrap();
        add("01B").unwrap();
        conn.execute("DELETE FROM sessions WHERE id = '01A'", [])
            .unwrap();
        assert_eq!(count_rows(&conn, "session_returns"), 1);
    }

    #[test]
    fn session_runs_table() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open_with(dir.path(), &MIGRATIONS[..42]).unwrap();
        conn.execute(
            "INSERT INTO sessions (id, agent_id, agent_session_id, cwd, title, updated_at)
             VALUES ('01A', 'a1', 's1', '/w', 'One', 7)",
            [],
        )
        .unwrap();
        let mut before = tables(&conn);
        drop(conn);

        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        before.extend(
            [
                "auto_compact_default",
                "schedule_runs",
                "schedules",
                "service_accounts",
                "session_runs",
            ]
            .map(str::to_string),
        );
        before.sort();
        assert_eq!(tables(&conn), before);
        let of_session = "SELECT title, schedule FROM sessions WHERE id = '01A'";
        let row: (String, Option<String>) = conn
            .query_row(of_session, [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!(row, ("One".to_string(), None));

        let add = |session: &str| {
            conn.execute(
                "INSERT INTO session_runs (id, session, given, started_at) VALUES ('01R', ?1, 0, 9)",
                [session],
            )
        };
        add("01A").unwrap();
        assert!(add("01B").is_err());
        conn.execute("DELETE FROM sessions", []).unwrap();
        assert_eq!(count_rows(&conn, "session_runs"), 1);
    }

    #[test]
    fn schedules_table() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path()).unwrap();
        assert_eq!(count_rows(&conn, "schedules"), 0);
        drop(conn);

        let dir = tempfile::tempdir().unwrap();
        let conn = open_with(dir.path(), &MIGRATIONS[..43]).unwrap();
        let id_before = hub_id(&conn).unwrap();
        let before = tables(&conn);
        assert!(!before.contains(&"schedules".to_string()));
        drop(conn);
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        let mut after = tables(&conn);
        after.retain(|t| {
            ![
                "auto_compact_default",
                "schedule_runs",
                "schedules",
                "service_accounts",
            ]
            .contains(&t.as_str())
        });
        assert_eq!(after, before);
        assert_eq!(hub_id(&conn).unwrap(), id_before);
        let add = |id: &str, cron: Option<&str>, at: Option<&str>, session: Option<&str>| {
            conn.execute(
                "INSERT INTO schedules (id, name, task, cron, at, machine, machine_name, session,
                                        script_minutes, checked_until)
                 VALUES (?1, 'n', 't', ?2, ?3, 'local', 'PC', ?4, 5, 1)",
                rusqlite::params![id, cron, at, session],
            )
        };
        add("1", Some("0 7 * * *"), None, Some("s")).unwrap();
        add("2", None, Some("2027-01-02T18:00"), Some("s")).unwrap();
        assert!(add("3", Some("0 7 * * *"), Some("2027-01-02T18:00"), Some("s")).is_err());
        assert!(add("3", None, None, Some("s")).is_err());
        assert!(add("3", Some("0 7 * * *"), None, None).is_err());
    }

    #[test]
    fn schedule_runs_table() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        assert_eq!(count_rows(&conn, "schedule_runs"), 0);
        drop(conn);

        let dir = tempfile::tempdir().unwrap();
        let conn = open_with(dir.path(), &MIGRATIONS[..44]).unwrap();
        let id_before = hub_id(&conn).unwrap();
        let mut before = tables(&conn);
        assert!(!before.contains(&"schedule_runs".to_string()));
        drop(conn);
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        before.extend(
            ["auto_compact_default", "schedule_runs", "service_accounts"].map(str::to_string),
        );
        before.sort();
        assert_eq!(tables(&conn), before);
        assert_eq!(hub_id(&conn).unwrap(), id_before);
        let add = |id: &str, stage: &str| {
            conn.execute(
                "INSERT INTO schedule_runs
                     (id, schedule, config, stage, due_at, by_hand, started_at)
                 VALUES (?1, 'of no schedule', '{}', ?2, 1, 0, 2)",
                [id, stage],
            )
        };
        for stage in ["script", "starting"] {
            add(stage, stage).unwrap();
        }
        assert!(add("other", "working").is_err());
    }

    const SERVICES_OF_47: &str = r#"
        INSERT INTO service_sign_ins
            (service, client_id, access_token, refresh_token, account, sites, tools, listed_at)
        VALUES ('jira', 'hub-1', 'a-jira', 'r-jira', 'Wei', '["x.example"]', '[]', 2),
               ('bitbucket', 'hub-2', NULL, NULL, 'Wei Cheng', NULL, NULL, NULL);
        INSERT INTO service_clients VALUES ('jira', 'http://a', 'hub-1'),
            ('jira', 'http://b', 'hub-3'), ('wiki', 'http://a', 'hub-4');
        INSERT INTO service_tools VALUES ('jira', 'read', 'ask'), ('slack', 'send', 'off');
        INSERT INTO service_allowed VALUES ('local', 's1', 'jira', 'read'),
            ('m1', 's1', 'bitbucket', 'merge');
        INSERT INTO service_agents VALUES ('jira', 'local', 'a1'), ('trello', 'm1', 'a1');
        INSERT INTO service_projects VALUES ('jira', 'local', 'p1', 'claude', 1),
            ('asana', 'local', 'p1', 'codex', 0);
        INSERT INTO service_apps VALUES ('github', '12.34', 'secret');
    "#;

    fn texts(conn: &Connection, sql: &str) -> Vec<String> {
        let mut stmt = conn.prepare(sql).unwrap();
        let rows = stmt.query_map([], |r| r.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    }

    const SERVICE_TABLES: [(&str, &str); 7] = [
        (
            "service_sign_ins",
            "client_id, access_token, refresh_token, SIGNED_IN_AS, sites, tools, listed_at",
        ),
        ("service_clients", "redirect_uri, client_id"),
        ("service_tools", "tool, setting"),
        ("service_allowed", "machine, session, tool"),
        ("service_agents", "machine, agent"),
        ("service_projects", "machine, project, kind, is_on"),
        ("service_apps", "client_id, client_secret"),
    ];

    #[test]
    fn service_accounts_take_over_what_the_services_had() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open_with(dir.path(), &MIGRATIONS[..47]).unwrap();
        conn.execute_batch(SERVICES_OF_47).unwrap();
        let before = SERVICE_TABLES.map(|(table, columns)| {
            let columns = columns.replace("SIGNED_IN_AS", "account");
            let sql = format!("SELECT json_array(service, {columns}) FROM {table} ORDER BY 1");
            texts(&conn, &sql)
        });
        assert!(before.iter().all(|rows| !rows.is_empty()));
        drop(conn);

        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 48);
        let after = SERVICE_TABLES.map(|(table, columns)| {
            let columns = columns.replace("SIGNED_IN_AS", "signed_in_as");
            let sql = format!(
                "SELECT json_array(a.service, {columns}) FROM {table}
                 JOIN service_accounts a ON a.id = account_id ORDER BY 1"
            );
            texts(&conn, &sql)
        });
        assert_eq!(after, before);

        let accounts = "SELECT service || ' ' || name || ' ' || about || ' ' || starts_on || ' ' ||
                               signed_in_once FROM service_accounts ORDER BY 1";
        assert_eq!(
            texts(&conn, accounts),
            [
                "asana main  1 0",
                "bitbucket main  1 1",
                "github main  1 0",
                "jira main  1 1",
                "slack main  1 1",
                "trello main  1 0",
                "wiki main  1 0",
            ]
        );
        let ids = texts(&conn, "SELECT DISTINCT id FROM service_accounts");
        assert_eq!(ids.len(), 7);
        let is_hex = |id: &String| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit());
        assert!(ids.iter().all(is_hex), "{ids:?}");
        assert_eq!(count_rows(&conn, "service_agents WHERE is_on = 0"), 2);
        assert_eq!(
            count_rows(&conn, "service_sign_ins WHERE identity IS NULL"),
            2
        );
    }

    fn count_rows(conn: &Connection, table: &str) -> i64 {
        conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn hub_id_stays_the_same() {
        let dir = tempfile::tempdir().unwrap();
        let first = hub_id(&open(dir.path()).unwrap()).unwrap().unwrap();
        let conn = open(dir.path()).unwrap();
        assert_eq!(hub_id(&conn).unwrap().unwrap(), first);
        assert_eq!(hub_meta_rows(&conn), 1);
    }

    #[test]
    fn hub_id_is_none_without_hub_meta() {
        let dir = tempfile::tempdir().unwrap();
        let conn = Connection::open(dir.path().join(DB_FILE)).unwrap();
        assert_eq!(hub_id(&conn).unwrap(), None);
        drop(conn);

        let dir = tempfile::tempdir().unwrap();
        let conn = open_with(dir.path(), &MIGRATIONS[..12]).unwrap();
        assert!(!tables(&conn).contains(&"hub_meta".to_string()));
        assert_eq!(hub_id(&conn).unwrap(), None);
    }

    #[test]
    fn store_failed_first_upgrade_leaves_an_empty_database() {
        let dir = tempfile::tempdir().unwrap();
        let broken = ["CREATE TABLE schema_version (version INTEGER); NOT SQL;"];
        assert!(open_with(dir.path(), &broken).is_err());
        let conn = Connection::open(dir.path().join(DB_FILE)).unwrap();
        assert_eq!(version(&conn).unwrap(), 0);
        assert!(tables(&conn).is_empty());
    }

    #[test]
    fn store_auth_holds_at_most_one_row() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path()).unwrap();
        conn.execute("INSERT INTO auth (id, password_hash) VALUES (1, 'h')", [])
            .unwrap();
        assert!(
            conn.execute("INSERT INTO auth (id, password_hash) VALUES (2, 'h')", [])
                .is_err()
        );
    }
}
