use hub_base::paths::PathRules;

use super::*;

#[test]
fn no_path_goes_to_another_machine() {
    let rules = PathRules::new(rules());
    for path in [
        "/api/services",
        "/api/services/refresh",
        "/api/services/callback",
        "/api/services/jira/tools",
        "/api/services/jira/switches",
        "/api/services/jira/app",
        "/api/services/jira/connect",
        "/api/services/jira/sign-in",
    ] {
        assert_eq!(rules.forward_of(path), Forward::Refused, "{path}");
    }
}
