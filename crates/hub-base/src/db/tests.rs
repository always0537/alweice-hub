use rusqlite::TransactionBehavior;

use super::*;
use crate::store::{MIGRATIONS, open_partial};
use crate::testing::while_writing;

fn add(c: &Connection) -> rusqlite::Result<usize> {
    let sql = "INSERT INTO login_sessions (id_hash, expires_at, extended_at)
               SELECT count(*), 0, 0 FROM login_sessions";
    c.execute(sql, [])
}

#[tokio::test]
async fn a_write_waits_for_another_connection() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::new(open_partial(dir.path(), MIGRATIONS).unwrap());
    let written = while_writing(dir.path(), db.call(|c| add(c))).await;
    assert_eq!(written, Ok(1));

    let written = while_writing(
        dir.path(),
        db.call(|c| {
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            add(&tx)?;
            tx.commit()
        }),
    );
    assert_eq!(written.await, Ok(()));
    let count = db.call(|c| c.query_row("SELECT count(*) FROM login_sessions", [], |r| r.get(0)));
    assert_eq!(count.await, Ok(2));
}
