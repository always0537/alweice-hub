use super::*;

#[test]
fn a_name_is_trimmed() {
    assert_eq!(machine_name("  gpu  ").unwrap(), "gpu");
    assert_eq!(machine_name("dev box").unwrap(), "dev box");
}

#[test]
fn an_empty_or_too_long_name_is_invalid() {
    for raw in ["", "   ", "\t\n"] {
        assert_eq!(
            machine_name(raw).unwrap_err().code,
            "INVALID_NAME",
            "{raw:?}"
        );
    }
    let long = "a".repeat(41);
    assert_eq!(machine_name(&long).unwrap_err().code, "INVALID_NAME");
    // Spaces around do not count.
    assert_eq!(
        machine_name(&format!("  {}  ", "a".repeat(40))).unwrap(),
        "a".repeat(40)
    );
}

#[test]
fn every_unicode_scalar_counts_as_one() {
    // 38 ASCII, a CJK character and an emoji: 40 scalars, far more bytes.
    let forty = format!("{}機🚀", "a".repeat(38));
    assert_eq!(machine_name(&forty).unwrap(), forty);
    let forty_one = format!("{forty}x");
    assert_eq!(machine_name(&forty_one).unwrap_err().code, "INVALID_NAME");
    assert_eq!(machine_name(&"機".repeat(40)).unwrap(), "機".repeat(40));
}

#[test]
fn a_rename_needs_a_string_name() {
    let body = |s: &'static str| Ok(Bytes::from_static(s.as_bytes()));
    assert_eq!(new_name(body(r#"{"name":"  gpu "}"#)).unwrap(), "gpu");
    for bad in [
        r#"{}"#,
        r#"{"name":5}"#,
        r#"{"name":null}"#,
        r#"{"name":""}"#,
    ] {
        assert_eq!(
            new_name(body(bad)).unwrap_err().code,
            "INVALID_NAME",
            "{bad}"
        );
    }
    assert_eq!(new_name(body("[]")).unwrap_err().code, "BAD_REQUEST");
}
