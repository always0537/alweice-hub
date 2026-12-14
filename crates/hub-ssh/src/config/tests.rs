use super::*;

#[test]
fn hosts_in_order_without_patterns_or_includes() {
    let config = "\
# a comment
Host a b
    HostName 10.0.0.1
Host *
    User me
Host c?
Host !d e
host=F
Include other
Host a
  Host = g
Match host x
";
    assert_eq!(parse_hosts(config), ["a", "b", "F", "g"]);
}

#[test]
fn the_case_from_the_spec() {
    let config = "Host a b\nHost *\nHost c?\nHost !d e\nhost=F\nInclude other\nHost a\n";
    assert_eq!(parse_hosts(config), ["a", "b", "F"]);
}

#[test]
fn a_missing_file_has_no_hosts() {
    let dir = tempfile::tempdir().unwrap();
    assert!(read_hosts(&dir.path().join("config")).is_empty());
    std::fs::write(dir.path().join("config"), "Host box\r\n").unwrap();
    assert_eq!(read_hosts(&dir.path().join("config")), ["box"]);
}
