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
    assert_eq!(pick_port(7800, 100, |_| false), 7899);
    assert_eq!(pick_port(65534, 100, |_| false), 65535);
    assert_eq!(pick_port(65534, 100, |p| p == 65535), 65535);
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

#[test]
fn an_opened_executable_is_copied_after_its_folder_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("download");
    fs::create_dir(&folder).unwrap();
    let from = folder.join("alweice-hub");
    fs::write(&from, "the new version").unwrap();
    hub_platform::make_executable(&from).unwrap();
    let permissions = fs::metadata(&from).unwrap().permissions();
    let mut opened = fs::File::open(&from).unwrap();
    fs::remove_dir_all(&folder).unwrap();

    let to = dir.path().join("installed");
    copy_opened(&mut opened, &to).unwrap();
    assert_eq!(fs::read_to_string(&to).unwrap(), "the new version");
    assert_eq!(fs::metadata(&to).unwrap().permissions(), permissions);
}
