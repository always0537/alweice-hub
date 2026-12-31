use super::*;

#[test]
fn only_https_is_allowed() {
    assert!(allowed("https://a.example/b?c=d", false));
    for url in [
        "http://a.example/b",
        "javascript:alert(1)",
        "/b",
        "https://",
        "",
    ] {
        assert!(!allowed(url, false), "{url}");
    }
    assert!(allowed("http://127.0.0.1:1/b", true));
    assert!(!allowed("ftp://a.example/b", true));
}

#[test]
fn the_pointer_is_found_in_a_challenge() {
    let url = "https://a.example/x?y=1,2";
    for challenge in [
        format!("Bearer realm=\"OAuth\", resource_metadata=\"{url}\", error=\"x\""),
        format!("Bearer Resource_Metadata = \"{url}\""),
    ] {
        assert_eq!(pointer(&challenge).as_deref(), Some(url), "{challenge}");
    }
    assert_eq!(
        pointer("Bearer resource_metadata=https://a.example/x, a=b").as_deref(),
        Some("https://a.example/x")
    );
    for challenge in [
        "Bearer",
        "Bearer x_resource_metadata=\"y\"",
        "Bearer resource_metadata",
    ] {
        assert_eq!(pointer(challenge), None, "{challenge}");
    }
}

#[test]
fn the_path_of_the_server_comes_after_the_well_known_one() {
    let at = |issuer: &str| well_known(issuer).unwrap().0;
    let base = "https://a.example/.well-known/oauth-authorization-server";
    assert_eq!(at("https://a.example"), base);
    assert_eq!(at("https://a.example/"), base);
    assert_eq!(at("https://a.example/b/c/"), format!("{base}/b/c"));
}

#[test]
fn an_error_explains_itself_as_well_as_it_can() {
    let said = |body: &str| {
        explanation(&Answer {
            status: 403,
            challenges: Vec::new(),
            session: None,
            body: body.as_bytes().to_vec(),
            too_large: false,
        })
    };
    assert_eq!(
        said(r#"{"error":"a","message":"b","error_description":"c"}"#),
        "c"
    );
    assert_eq!(
        said(r#"{"error":"a","message":"b","error_description":""}"#),
        "b"
    );
    assert_eq!(said(r#"{"error":"a"}"#), "a");
    assert_eq!(said(r#"{"error":{"code":1,"message":"b"}}"#), "b");
    assert_eq!(said("<html>"), "error 403");
}

#[test]
fn a_query_of_the_page_is_kept() {
    let metadata = Metadata {
        resource: "https://a.example/mcp".to_string(),
        authorization_endpoint: "https://a.example/authorize?x=1".to_string(),
        token_endpoint: "https://a.example/token".to_string(),
        registration_endpoint: None,
        revocation_endpoint: None,
        issuer: None,
        names_issuer: false,
    };
    let page = sign_in_page(&metadata, &[], "me", "http://b/c", "s", "v");
    let start = "https://a.example/authorize?x=1&response_type=code&client_id=me\
                 &redirect_uri=http%3A%2F%2Fb%2Fc&";
    assert!(page.starts_with(start), "{page}");
    assert!(!page.contains("scope="), "{page}");
}
