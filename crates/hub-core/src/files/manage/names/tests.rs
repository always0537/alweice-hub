use super::*;

#[test]
fn check_on_windows() {
    let os = Os::Windows;
    for ok in ["notes", "a.b", ".env"] {
        assert_eq!(check(os, ok), Ok(()), "{ok}");
    }
    assert_eq!(check(os, ""), Err(NameError::Empty));
    for dots in [".", ".."] {
        assert_eq!(check(os, dots), Err(NameError::Invalid(vec![])), "{dots}");
    }
    for (name, chars) in [
        ("a:b", vec![':']),
        ("a?b", vec!['?']),
        ("a|b", vec!['|']),
        ("a\\b", vec!['\\']),
        ("a/b", vec!['/']),
        ("a\u{1}b", vec!['\u{1}']),
        ("a:b:c?", vec![':', '?']),
    ] {
        assert_eq!(check(os, name), Err(NameError::Invalid(chars)), "{name:?}");
    }
    for name in ["CON", "con", "CON.txt", "LPT9.log", "NUL", "con.tar.gz"] {
        assert_eq!(check(os, name), Err(NameError::Reserved), "{name}");
    }
    for name in ["a.", "a "] {
        assert_eq!(check(os, name), Err(NameError::Trailing), "{name:?}");
    }
}

#[test]
fn check_on_linux() {
    let os = Os::Linux;
    for ok in ["notes", "a.b", ".env", "CON", "a:b", "a.", "a "] {
        assert_eq!(check(os, ok), Ok(()), "{ok:?}");
    }
    assert_eq!(check(os, ""), Err(NameError::Empty));
    for dots in [".", ".."] {
        assert_eq!(check(os, dots), Err(NameError::Invalid(vec![])), "{dots}");
    }
    assert_eq!(check(os, "a/b"), Err(NameError::Invalid(vec!['/'])));
    assert_eq!(check(os, "a\0b"), Err(NameError::Invalid(vec!['\0'])));
}

#[test]
fn name_errors_become_api_errors() {
    let api = NameError::Empty.into_api("");
    assert_eq!(
        (api.status, api.code, api.message.as_str()),
        (StatusCode::BAD_REQUEST, "NAME_EMPTY", "Enter a name.")
    );
    let api = NameError::Invalid(vec![]).into_api("..");
    assert_eq!(
        (api.code, api.message.as_str()),
        ("NAME_INVALID", "Names can't be . or ..")
    );
    let api = NameError::Invalid(vec![':', '\u{1}']).into_api("a:\u{1}");
    assert_eq!(
        (api.code, api.message.as_str()),
        ("NAME_INVALID", "Names can't contain : U+0001.")
    );
    let api = NameError::Reserved.into_api("CON.txt");
    assert_eq!(
        (api.code, api.message.as_str()),
        ("NAME_RESERVED", "CON.txt is reserved by Windows.")
    );
    let api = NameError::Trailing.into_api("a.");
    assert_eq!(
        (api.code, api.message.as_str()),
        (
            "NAME_TRAILING",
            "Windows names can't end with a dot or a space."
        )
    );
    let api = name_taken("notes");
    assert_eq!(
        (api.status, api.code, api.message.as_str()),
        (
            StatusCode::CONFLICT,
            "NAME_TAKEN",
            "An item named notes already exists here."
        )
    );
}

#[test]
fn sanitize_on_windows() {
    let os = Os::Windows;
    for (from, to) in [
        ("a:b.png", "a_b.png"),
        ("a?*.txt", "a__.txt"),
        ("CON", "CON_"),
        ("CON.txt", "CON_.txt"),
        ("report. ", "report__"),
        ("ok.md", "ok.md"),
    ] {
        assert_eq!(sanitize(os, from), to, "{from:?}");
    }
}

#[test]
fn sanitize_on_linux() {
    let os = Os::Linux;
    assert_eq!(sanitize(os, "a\0b"), "a_b");
    assert_eq!(sanitize(os, "a:b.png"), "a:b.png");
    assert_eq!(sanitize(os, "CON"), "CON");
    assert_eq!(sanitize(os, "a. "), "a. ");
}

#[test]
fn keep_both_names() {
    let free = |_: &str| false;
    for (name, is_dir, want) in [
        ("report.md", false, "report (1).md"),
        ("Makefile", false, "Makefile (1)"),
        ("images", true, "images (1)"),
        ("v1.2", true, "v1.2 (1)"),
        (".env", false, ".env (1)"),
        ("app.tar.gz", false, "app.tar (1).gz"),
        ("app.log.1", false, "app.log (1).1"),
    ] {
        assert_eq!(keep_both(name, is_dir, &free), want, "{name}");
    }
    let taken = |n: &str| n == "report (1).md" || n == "report (2).md";
    assert_eq!(keep_both("report.md", false, &taken), "report (3).md");
}
