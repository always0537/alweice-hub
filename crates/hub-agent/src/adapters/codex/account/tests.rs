//! The Codex account e-mail.

use serde_json::json;

use super::email_of;

#[test]
fn email_of_the_result() {
    assert_eq!(
        email_of(&json!({
            "account": {"type": "chatgpt", "email": " someone@example.com ", "planType": "plus"},
            "requiresOpenaiAuth": true,
        })),
        Some("someone@example.com".to_string())
    );

    for email in [json!(null), json!(42), json!("not-an-email"), json!("")] {
        let result = json!({"account": {"type": "chatgpt", "email": email, "planType": "plus"}});
        assert_eq!(email_of(&result), None, "{result}");
    }

    for result in [
        json!({"account": {"type": "apiKey"}, "requiresOpenaiAuth": true}),
        json!({
            "account": {"type": "amazonBedrock", "usesCodexManagedCredentials": false},
            "requiresOpenaiAuth": false,
        }),
        json!({"account": null, "requiresOpenaiAuth": true}),
        json!({"requiresOpenaiAuth": false}),
        json!({"account": {"email": "someone@example.com"}}),
        json!({}),
    ] {
        assert_eq!(email_of(&result), None, "{result}");
    }
}
