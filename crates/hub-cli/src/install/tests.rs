use super::*;

#[test]
fn port_values() {
    assert_eq!(parse_port("auto"), Ok(PortArg::Auto));
    assert_eq!(parse_port("7811"), Ok(PortArg::Number(7811)));
    assert_eq!(parse_port("65535"), Ok(PortArg::Number(65535)));
    for bad in ["0", "65536", "abc", "", "Auto", "-1"] {
        assert!(parse_port(bad).is_err(), "{bad}");
    }
}

#[test]
fn auto_takes_the_first_free_port() {
    assert_eq!(pick_port(7800, 100, |_| true), 7800);
    assert_eq!(pick_port(7800, 100, |p| p > 7802), 7803);
    assert_eq!(pick_port(7800, 100, |p| p == 7899), 7899);
    // None free: the last one, which the start step then reports in use.
    assert_eq!(pick_port(7800, 100, |_| false), 7899);
    // Nothing above 65535 is tried.
    assert_eq!(pick_port(65534, 100, |_| false), 65535);
    assert_eq!(pick_port(65534, 100, |p| p == 65535), 65535);
    // Only the ports in the range are asked about.
    let asked = std::cell::RefCell::new(Vec::new());
    pick_port(10, 3, |p| {
        asked.borrow_mut().push(p);
        false
    });
    assert_eq!(asked.into_inner(), vec![10, 11, 12]);
}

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

#[test]
fn a_version_that_does_not_match_fails_verify() {
    let exe = Path::new("bin").join("alweice-hub");
    assert!(check_reported(&exe, Some("0.0.2"), "0.0.2").is_ok());

    let wrong = check_reported(&exe, Some("0.0.9"), "0.0.2").unwrap_err();
    assert_eq!(wrong.step, "verify");
    assert_eq!(
        wrong.reason,
        format!("{} --version reports 0.0.9, not 0.0.2", exe.display())
    );

    let silent = check_reported(&exe, None, "0.0.2").unwrap_err();
    assert_eq!(silent.step, "verify");
    assert_eq!(
        silent.reason,
        format!("{} --version did not answer", exe.display())
    );
}
