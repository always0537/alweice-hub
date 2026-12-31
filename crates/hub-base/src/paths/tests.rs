use super::*;

#[test]
fn only_marked_paths_are_sockets() {
    let rules = PathRules::new(vec![
        PathRule::new(PathMatch::Prefix("/api/things/")),
        PathRule {
            socket: true,
            ..PathRule::new(PathMatch::Segments(&["api", "things", "*", "socket"]))
        },
    ]);
    assert!(rules.is_socket("/api/things/t1/socket"));
    for path in [
        "/api/things/t1",
        "/api/things/t1/start",
        "/api/things/t1/socket/x",
        "/api/things/a/b/socket",
        "/api/things/t1%2Fsocket",
        "/api/others/t1/socket",
    ] {
        assert!(!rules.is_socket(path), "{path}");
    }
}
