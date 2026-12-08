use super::*;

#[test]
fn rollback_outcome_messages() {
    const BACK: &str = "Could not go back to 0.0.1; run the install command again to repair.";
    const BACK_UNKNOWN: &str =
        "Could not go back to the previous version; run the install command again to repair.";
    // (bin_restored, db_restored, restarted, kept)
    let cases = [
        (false, true, None, false),
        (true, false, None, false),
        (false, false, None, false),
        (true, true, Some(false), false),
        (true, true, Some(true), true),
        (true, true, None, true),
    ];
    for (bin, db, restarted, kept) in cases {
        let case = format!("bin {bin}, db {db}, restarted {restarted:?}");
        let with_old = rollback_outcome(bin, db, restarted, Some("0.0.1"));
        let without_old = rollback_outcome(bin, db, restarted, None);
        if kept {
            assert_eq!(with_old, (true, None), "{case}");
            assert_eq!(without_old, (true, None), "{case}");
        } else {
            assert_eq!(with_old, (false, Some(BACK.to_string())), "{case}");
            assert_eq!(
                without_old,
                (false, Some(BACK_UNKNOWN.to_string())),
                "{case}"
            );
        }
    }
}
