use super::*;
use crate::clock::ManualClock;

const NOW: i64 = 1_800_000_000;

fn db() -> (tempfile::TempDir, Db) {
    let dir = tempfile::tempdir().unwrap();
    let conn = crate::store::open(dir.path()).unwrap();
    (dir, Db::new(conn))
}

async fn placed_ids(db: &Db) -> Vec<String> {
    db.call(|c| {
        let mut stmt = c.prepare("SELECT id FROM transfer_placed ORDER BY id")?;
        stmt.query_map([], |r| r.get(0))?.collect()
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn the_cleanup_drops_rows_over_8_days_old() {
    let (_dir, db) = db();
    let eight_days = 8 * 24 * 3600;
    let rows = [
        ("01JF0000000000000000000000-1", NOW - eight_days - 1),
        ("01JF0000000000000000000000-2", NOW - eight_days),
        ("01JF0000000000000000000000-3", NOW),
    ];
    db.call(move |c| {
        for (id, at) in rows {
            c.execute(
                "INSERT INTO transfer_placed (id, path, sha256, at) VALUES (?1, '/x', '', ?2)",
                rusqlite::params![id, at * 1000],
            )?;
        }
        Ok(())
    })
    .await
    .unwrap();
    let clock = ManualClock::new(NOW);
    assert_eq!(cleanup_placed(&db, &clock).await.unwrap(), 1);
    assert_eq!(
        placed_ids(&db).await,
        vec![
            "01JF0000000000000000000000-2".to_string(),
            "01JF0000000000000000000000-3".to_string()
        ]
    );
}
