use super::*;

fn address(url: &str, key: &str) -> Result<Address, AddressError> {
    Ok(Address {
        url: url.into(),
        key: key.into(),
    })
}

#[test]
fn spellings_of_one_repo() {
    for (raw, url) in [
        ("owner/repo", "https://github.com/owner/repo.git"),
        ("owner/repo.git", "https://github.com/owner/repo.git"),
        ("owner/repo/", "https://github.com/owner/repo.git"),
        (
            "https://github.com/owner/repo",
            "https://github.com/owner/repo",
        ),
        (
            "https://github.com/owner/repo.git",
            "https://github.com/owner/repo.git",
        ),
        (
            "https://github.com/owner/repo/",
            "https://github.com/owner/repo",
        ),
        (
            "https://github.com/owner/repo.git/",
            "https://github.com/owner/repo.git",
        ),
        (
            "HTTPS://GitHub.COM/owner/repo",
            "https://github.com/owner/repo",
        ),
        (
            "https://github.com:443/owner/repo",
            "https://github.com:443/owner/repo",
        ),
        (
            "git@github.com:owner/repo.git",
            "git@github.com:owner/repo.git",
        ),
        ("git@GitHub.com:owner/repo", "git@github.com:owner/repo"),
        (
            "ssh://git@github.com/owner/repo",
            "ssh://git@github.com/owner/repo",
        ),
        (
            "ssh://git@github.com:22/owner/repo.git",
            "ssh://git@github.com:22/owner/repo.git",
        ),
    ] {
        assert_eq!(parse(raw), address(url, "github.com/owner/repo"), "{raw}");
    }
}

#[test]
fn a_port_and_the_case_of_the_path_are_kept() {
    for (raw, key) in [
        (
            "https://git.example:8443/Team/Repo.git",
            "git.example:8443/Team/Repo",
        ),
        (
            "ssh://git@git.example:2222/Team/Repo",
            "git.example:2222/Team/Repo",
        ),
        ("git@git.example:/srv/Repo.git", "git.example/srv/Repo"),
        ("https://git.example/a/b/c", "git.example/a/b/c"),
    ] {
        assert_eq!(parse(raw), address(raw, key), "{raw}");
    }
}

#[test]
fn a_user_name_is_dropped() {
    assert_eq!(
        parse("https://user@bitbucket.org/x/qa.git"),
        address("https://bitbucket.org/x/qa.git", "bitbucket.org/x/qa")
    );
}

#[test]
fn a_password_is_refused() {
    for raw in [
        "https://user:pass@github.com/owner/repo",
        "https://user:p@ss@github.com/owner/repo",
        "https://:pass@github.com/owner/repo",
        "ssh://user:pass@github.com/owner/repo",
        "user:pass@github.com:owner/repo",
    ] {
        assert_eq!(parse(raw), Err(AddressError::HasSecret), "{raw}");
    }
}

#[test]
fn what_is_not_an_address() {
    for raw in [
        "",
        "http://github.com/owner/repo",
        "git://github.com/owner/repo",
        "file:///srv/repo",
        "ext::sh -c x",
        "/srv/repo",
        "./repo",
        "../repo",
        "~/repo",
        ".config/plugins",
        r"C:\x",
        r"C:\x\y",
        "C:/x",
        r"\\server\share",
        "-owner/repo",
        "--upload-pack=x",
        " owner/repo",
        "owner/repo\n",
        "owner/re\u{7}po",
        "https://github.com/owner/my repo",
        "https://github.com/owner/repo?x=1",
        "https://github.com/owner/repo#main",
        "https://github.com",
        "https://github.com/",
        "https:///owner/repo",
        "https://github.com:port/owner/repo",
        "https://github.com:/owner/repo",
        "https://github.com:0/owner/repo",
        "https://github.com/owner/../repo",
        "https://github.com//repo",
        "https://github.com/owner/.git",
        "https://-host/owner/repo",
        "ssh://-oProxyCommand=x/owner/repo",
        "ssh://-l@github.com/owner/repo",
        "-l@github.com:owner/repo",
        "git@-oProxyCommand=x:owner/repo",
        "git@github.com:-repo",
        "git@github.com",
        "git@github.com:",
        "github.com:owner/repo",
        "owner",
        "a/b/c",
    ] {
        assert_eq!(parse_with(raw, false), Err(AddressError::Bad), "{raw:?}");
    }
}

#[test]
fn a_file_address_is_for_tests_only() {
    assert_eq!(
        parse_with("file:///C:/work/repo.git/", true),
        address("file:///C:/work/repo.git", "file:///C:/work/repo")
    );
    assert_eq!(parse_with("file:///", true), Err(AddressError::Bad));
    assert_eq!(
        parse("file:///srv/repo").is_ok(),
        cfg!(feature = "test-hooks")
    );
}
