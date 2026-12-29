use super::*;

#[test]
fn when_it_is_due() {
    let now = 1_800_000_000;
    let hour = 60 * 60;
    for (refreshed, failed, expected) in [
        (now - hour + 1, None, false),
        (now - hour, None, true),
        // How long ago it last worked does not matter then.
        (now - 5 * hour, Some(now - hour + 1), false),
        (now - 5 * hour, Some(now - hour), true),
        (now + 1, None, true),
        (now - 5 * hour, Some(now + 1), true),
        (now, None, false),
    ] {
        let due = is_due(refreshed, failed, now);
        assert_eq!(due, expected, "{refreshed} {failed:?}");
    }
}
