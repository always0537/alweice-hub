use super::save::Check;

/// The web app's tests use the same table: both sides must count alike.
#[test]
fn the_check_of_a_text() {
    for (text, length, sum) in [
        ("", 0, 2_166_136_261),
        ("a", 1, 3_826_002_220),
        ("a\nb", 3, 686_081_808),
        ("中", 1, 677_484_088),
        ("😀", 2, 3_409_036_472),
        ("{\n  \"port\": 9000\n}\n", 19, 2_397_521_727),
    ] {
        assert_eq!(Check::of(text), Check { length, sum }, "{text:?}");
    }
}
