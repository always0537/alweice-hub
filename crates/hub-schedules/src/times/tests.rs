use super::*;

fn zone(name: &str) -> TimeZone {
    TimeZone::get(name).unwrap()
}

fn taipei() -> TimeZone {
    zone("Asia/Taipei")
}

fn new_york() -> TimeZone {
    zone("America/New_York")
}

fn second(at: &str) -> i64 {
    at.parse::<Timestamp>().unwrap().as_second()
}

fn told(second: i64, zone: &TimeZone) -> String {
    let at = Timestamp::from_second(second).unwrap();
    let at = at.to_zoned_datetime(zone.clone());
    at.strftime("%Y-%m-%dT%H:%M:%S%:z").to_string()
}

fn following(cron: &str, after: &str, zone: &TimeZone, count: usize) -> Vec<String> {
    let mut after = second(after);
    let when = When::cron(cron, after, zone).unwrap();
    let mut next = || {
        after = when.next(after, zone).unwrap();
        told(after, zone)
    };
    (0..count).map(|_| next()).collect()
}

#[test]
fn the_next_time_is_told_by_the_local_clock() {
    for (cron, after, expected) in [
        (
            "0 7 * * *",
            "2027-01-01T06:59:59+08:00",
            ["2027-01-01T07:00:00+08:00", "2027-01-02T07:00:00+08:00"],
        ),
        (
            "0 7 * * *",
            "2027-01-01T07:00:00+08:00",
            ["2027-01-02T07:00:00+08:00", "2027-01-03T07:00:00+08:00"],
        ),
        (
            "*/30 * * * *",
            "2027-01-01T23:10:00+08:00",
            ["2027-01-01T23:30:00+08:00", "2027-01-02T00:00:00+08:00"],
        ),
        (
            "30 8 * * 1-5",
            "2027-01-01T09:00:00+08:00",
            ["2027-01-04T08:30:00+08:00", "2027-01-05T08:30:00+08:00"],
        ),
        (
            "0 0 1 * *",
            "2027-01-01T09:00:00+08:00",
            ["2027-02-01T00:00:00+08:00", "2027-03-01T00:00:00+08:00"],
        ),
    ] {
        assert_eq!(following(cron, after, &taipei(), 2), expected, "{cron}");
    }
}

#[test]
fn a_day_and_a_weekday_together_mean_either() {
    let times = following("0 7 13 * 5", "2027-01-01T12:00:00+08:00", &taipei(), 4);
    let expected = [
        "2027-01-08T07:00:00+08:00",
        "2027-01-13T07:00:00+08:00",
        "2027-01-15T07:00:00+08:00",
        "2027-01-22T07:00:00+08:00",
    ];
    assert_eq!(times, expected);
}

#[test]
fn a_time_the_clock_skips_comes_when_it_goes_on() {
    for (cron, next) in [
        ("30 2 * * *", "2027-03-15T02:30:00-04:00"),
        ("30 2,14 * * *", "2027-03-14T14:30:00-04:00"),
    ] {
        let times = following(cron, "2027-03-14T00:00:00-05:00", &new_york(), 2);
        assert_eq!(times, ["2027-03-14T03:00:00-04:00", next], "{cron}");
    }
}

#[test]
fn a_time_the_clock_repeats_comes_once() {
    for (cron, next) in [
        ("30 1 * * *", "2027-11-08T01:30:00-05:00"),
        ("30 1,13 * * *", "2027-11-07T13:30:00-05:00"),
        ("30 * * * *", "2027-11-07T02:30:00-05:00"),
    ] {
        let times = following(cron, "2027-11-07T00:45:00-04:00", &new_york(), 2);
        assert_eq!(times, ["2027-11-07T01:30:00-04:00", next], "{cron}");
    }
}

#[test]
fn names_lists_and_steps_are_read() {
    for cron in [
        "0 0 1 jan *",
        "0 0 * JAN-MAR,Dec MON-FRI",
        "0,15,30-40/5 */6 * * sun",
        "0 0 * * 7",
        "  0  7 * * * ",
        "0 0 29 2 *",
    ] {
        let when = When::cron(cron, 0, &taipei());
        assert_eq!(when, Ok(When::Cron(cron.to_string())));
    }
}

#[test]
fn a_cron_without_five_fields_is_refused() {
    for cron in ["", "* * * *", "0 0 7 * * *", "0 0 7 * * * 2027", "@daily"] {
        let refused = When::cron(cron, 0, &taipei()).unwrap_err();
        let expected = "\"cron\" has 5 fields: minute hour day month weekday. The shortest time between two runs is 1 minute.";
        assert_eq!(refused, expected, "{cron}");
    }
}

#[test]
fn a_cron_says_which_part_cannot_be_read() {
    for (cron, part) in [
        ("61 * * * *", "61"),
        ("0,61 * * * *", "61"),
        ("0 24 * * *", "24"),
        ("0 0 0 * *", "0"),
        ("0 0 * 13 *", "13"),
        ("0 0 * * 8", "8"),
        ("0 0 L * *", "L"),
        ("0 0 LW * *", "LW"),
        ("0 0 15W * *", "15W"),
        ("0 0 * * 5#2", "5#2"),
        ("0 0 * * FRIL", "FRIL"),
        ("0 0 * * +5", "+5"),
        ("0 0 ? * *", "?"),
        ("0 0 * FRI *", "FRI"),
        ("JAN 0 * * *", "JAN"),
        ("*/0 * * * *", "*/0"),
        ("10-5 * * * *", "10-5"),
        ("1,,2 * * * *", ""),
        ("x * * * *", "x"),
        ("0 0 1 * \u{5b57}", "\u{5b57}"),
    ] {
        let refused = When::cron(cron, 0, &taipei());
        let expected = format!("\"cron\" has a part this Hub can't read: \"{part}\".");
        assert_eq!(refused, Err(expected), "{cron}");
    }
}

#[test]
fn a_cron_that_never_comes_is_refused() {
    let never = Err("\"cron\" never comes.".to_string());
    assert_eq!(When::cron("0 0 30 2 *", 0, &taipei()), never);
}

#[test]
fn a_single_time_is_the_local_one_and_has_to_come() {
    let now = second("2027-01-02T18:00:00+08:00");
    let at = |text: &str| When::at(text, now, &taipei());
    let when = at("2027-01-02T18:01").unwrap();
    assert_eq!(when.next(now, &taipei()), Some(now + 60));
    assert_eq!(when.next(now + 60, &taipei()), None);
    for over in ["2027-01-02T18:00", "2026-12-31T23:59"] {
        let refused = at(over).unwrap_err();
        assert_eq!(refused, "\"at\" is already over.", "{over}");
    }
    for bad in [
        "",
        "tomorrow",
        "2027-01-03",
        "2027-01-03 18:00",
        "2027-01-03T18:00:00",
        "2027-01-03T18:00Z",
        "2027-1-03T18:00",
        "2027-02-30T18:00",
        "2027-01-03T24:00",
    ] {
        let refused = at(bad).unwrap_err();
        assert_eq!(refused, "\"at\" must look like 2027-01-02T18:00.", "{bad}");
    }
}

#[test]
fn a_single_time_the_clock_skips_or_repeats_comes_once() {
    for (text, before, expected) in [
        (
            "2027-03-14T02:30",
            "2027-03-14T00:00:00-05:00",
            "2027-03-14T03:30:00-04:00",
        ),
        (
            "2027-11-07T01:30",
            "2027-11-07T00:00:00-04:00",
            "2027-11-07T01:30:00-04:00",
        ),
    ] {
        let before = second(before);
        let when = When::at(text, before, &new_york()).unwrap();
        let at = when.next(before, &new_york()).unwrap();
        assert_eq!(told(at, &new_york()), expected);
        assert_eq!(when.next(at, &new_york()), None);
    }
}
