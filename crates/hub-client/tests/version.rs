//! `Version`: what it accepts, how it prints, and how versions compare.

use hub_client::version::Version;

#[test]
fn parses_and_prints_versions() {
    for (text, major, minor, patch) in [
        ("0.4.0", 0, 4, 0),
        ("10.20.30", 10, 20, 30),
        ("0.0.0", 0, 0, 0),
    ] {
        let version = Version::parse(text).unwrap_or_else(|| panic!("{text}"));
        assert_eq!(
            version,
            Version {
                major,
                minor,
                patch
            }
        );
        assert_eq!(version.to_string(), text);
    }
}

#[test]
fn rejects_other_forms() {
    for bad in [
        "v0.3.1",
        "0.3",
        "0.3.1-rc1",
        "0.3.1.2",
        "01.2.3",
        "0.01.1",
        "a.b.c",
        "",
        "0..1",
        " 0.4.0",
        "0.4.0\n",
        "+1.2.3",
        "1.2.-3",
        "18446744073709551616.0.0",
    ] {
        assert_eq!(Version::parse(bad), None, "{bad:?}");
    }
}

#[test]
fn compares_part_by_part_as_numbers() {
    let v = |s: &str| Version::parse(s).unwrap();
    assert!(v("0.10.0") > v("0.9.9"));
    assert!(v("1.0.0") > v("0.99.99"));
    assert!(v("0.4.1") > v("0.4.0"));
    assert_eq!(v("0.4.0"), v("0.4.0"));
    assert_eq!(v("0.4.0").cmp(&v("0.4.0")), std::cmp::Ordering::Equal);
}
