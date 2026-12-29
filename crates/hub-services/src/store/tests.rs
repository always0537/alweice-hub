use super::*;

#[test]
fn a_sign_in_prints_no_token() {
    let sign_in = SignIn {
        number: 1,
        client_id: "me".to_string(),
        access_token: Some(Secret("abc".to_string())),
        expires_at: None,
        refresh_token: Some(Secret("def".to_string())),
        renewed_at: None,
        problem: None,
        account: None,
        sites: None,
        tools: None,
        listed_at: None,
        list_problem: None,
    };
    let printed = format!("{sign_in:?}");
    assert_eq!(printed.matches("Some(<hidden>)").count(), 2, "{printed}");
    assert!(!printed.contains("abc") && !printed.contains("def"));
}
