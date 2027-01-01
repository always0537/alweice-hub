use super::ShortLived;

const NOW: i64 = 1_800_000_000;
const LIFE: i64 = 120;
const MOST: usize = 50;

#[test]
fn keeps_the_newest_until_they_expire() {
    let mut table = ShortLived::new(LIFE, MOST);
    let issued: Vec<String> = (0..MOST).map(|n| table.issue(n, NOW)).collect();
    for (n, token) in issued.iter().enumerate() {
        assert_eq!(token.len(), 32, "{token}");
        assert!(
            token
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            "{token}"
        );
        assert_eq!(table.get(token, NOW), Some(&n));
    }

    let one_more = table.issue(MOST, NOW + 1);
    assert_eq!(table.get(&issued[0], NOW + 1), None);
    for token in issued[1..].iter().chain([&one_more]) {
        assert!(table.get(token, NOW + 1).is_some(), "{token}");
    }

    assert_eq!(table.get(&issued[2], NOW + LIFE - 1), Some(&2));
    assert_eq!(table.get(&issued[2], NOW + LIFE), None);
    assert!(table.get_mut(&issued[2], NOW + LIFE).is_none());

    table.start_again(&issued[1], NOW + 100);
    table.issue(MOST + 1, NOW + LIFE);
    assert_eq!(table.get(&issued[1], NOW + LIFE), Some(&1));
    assert_eq!(table.get(&one_more, NOW + LIFE), Some(&MOST));
    assert_eq!(table.iter().count(), 3);
}
