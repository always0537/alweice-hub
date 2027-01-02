use hub_base::paths::PathRules;

use super::*;

#[test]
fn no_path_goes_to_another_machine() {
    let rules = PathRules::new(rules());
    for path in [
        "/api/services",
        "/api/services/refresh",
        "/api/services/callback",
        "/api/services/accounts",
        "/api/services/accounts/4f0c",
        "/api/services/accounts/4f0c/tools",
        "/api/services/accounts/4f0c/switches",
        "/api/services/accounts/4f0c/app",
        "/api/services/accounts/4f0c/connect",
        "/api/services/accounts/4f0c/sign-in",
    ] {
        assert_eq!(rules.forward_of(path), Forward::Refused, "{path}");
    }
}
