use super::*;

#[test]
fn what_comes_from_outside_is_made_fit_to_show() {
    assert_eq!(fit_to_show(" Not\n Found\u{7}\t"), "Not Found");
    assert_eq!(fit_to_show(&"é".repeat(301)), "é".repeat(300));
    assert_eq!(fit_to_show("\u{1b}[31m"), "[31m");
}

#[test]
fn only_addresses_of_the_host_are_kept() {
    let good = "https://example.com/acme/web-app/1";
    assert_eq!(url_within(good, "example.com").as_deref(), Some(good));
    for url in [
        "http://example.com/1",
        "https://example.com.evil.net/1",
        "https://evil.net/example.com",
        "https://evil.net?example.com/",
        "https://example.com@evil.net/1",
        "https://example.com:8443/1",
        "https://example.com/a b",
        "https://example.com\\@evil.net/",
        "javascript:alert(1)",
        "",
    ] {
        assert_eq!(url_within(url, "example.com"), None, "{url}");
    }
}
