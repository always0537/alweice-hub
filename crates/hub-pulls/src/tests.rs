use hub_base::paths::PathRules;

use super::*;

#[test]
fn no_path_goes_to_another_machine() {
    let rules = PathRules::new(rules());
    for path in [
        "/api/pulls",
        "/api/pulls/refresh",
        "/api/pulls/details",
        "/api/pulls/merge",
        "/api/pulls/approve",
    ] {
        assert_eq!(rules.forward_of(path), Forward::Refused, "{path}");
    }
}
