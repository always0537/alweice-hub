use super::*;

fn target(host: &str, port: Option<u16>, user: Option<&str>) -> Target {
    Target {
        host: host.to_string(),
        port,
        user: user.map(str::to_string),
    }
}

#[test]
fn the_accepted_forms_and_what_ssh_is_given() {
    let cases = [
        ("dev-box", target("dev-box", None, None), "dev-box"),
        (
            "user@10.0.0.5",
            target("10.0.0.5", None, Some("user")),
            "ssh://user@10.0.0.5",
        ),
        (
            "user@10.0.0.5:2222",
            target("10.0.0.5", Some(2222), Some("user")),
            "ssh://user@10.0.0.5:2222",
        ),
        (
            "user@[fe80::1]:22",
            target("fe80::1", Some(22), Some("user")),
            "ssh://user@[fe80::1]:22",
        ),
        ("[fe80::1]", target("fe80::1", None, None), "fe80::1"),
        (
            "10.0.0.5:2222",
            target("10.0.0.5", Some(2222), None),
            "ssh://10.0.0.5:2222",
        ),
        (
            "  my_box.lan  ",
            target("my_box.lan", None, None),
            "my_box.lan",
        ),
        (
            "u@h:65535",
            target("h", Some(65535), Some("u")),
            "ssh://u@h:65535",
        ),
    ];
    for (raw, want, destination) in cases {
        let got = parse_target(raw).unwrap_or_else(|e| panic!("{raw:?}: {e}"));
        assert_eq!(got, want, "{raw:?}");
        assert_eq!(got.destination(), destination, "{raw:?}");
    }
}

#[test]
fn everything_else_is_an_invalid_target() {
    let cases = [
        "",
        "   ",
        "-oProxyCommand=x",
        "user@-host",
        "dev box",
        "user@host\tx",
        "user@ho\u{7}st",
        "ho\nst",
        "\u{1b}host",
        "user@host:0",
        "user@host:65536",
        "user@host:22a",
        "user@host:",
        "user@host:+22",
        "user@",
        "@host",
        "[fe80::1",
        "user@[fe80::1",
        "user@[]:22",
        "user@[fe80::1]22",
        "user@[fe80::zz]",
        "a@b@c",
        "us/er@host",
        "user@ho;st",
        "user@host$(x)",
        "-",
    ];
    for raw in cases {
        assert_eq!(parse_target(raw), Err(SshError::InvalidTarget), "{raw:?}");
    }
}
