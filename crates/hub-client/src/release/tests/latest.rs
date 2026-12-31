use std::net::TcpListener;
use std::time::{Duration, Instant};

use crate::release::{LatestTimeouts, ReleaseError, latest_version_from};
use crate::testing::fake_release::FakeRelease;
use crate::version::Version;

const PATIENT: LatestTimeouts = LatestTimeouts {
    connect: Duration::from_secs(1),
    total: Duration::from_secs(30),
};

fn v(s: &str) -> Version {
    Version::parse(s).unwrap()
}

#[test]
fn latest_version_reads_latest_json() {
    let server = FakeRelease::start();
    server.put_latest("0.4.0");
    assert_eq!(
        server.latest_url(),
        format!("{}/latest.json", server.base())
    );
    let version = latest_version_from(&server.latest_url(), PATIENT).unwrap();
    assert_eq!(version, v("0.4.0"));
    assert_eq!(server.requests(), ["/latest.json"]);
}

#[test]
fn latest_version_ignores_other_keys() {
    let server = FakeRelease::start();
    server.put("t", "latest.json", br#"{"version":"0.4.0","x":1}"#);
    let url = format!("{}/vt/latest.json", server.base());
    assert_eq!(latest_version_from(&url, PATIENT).unwrap(), v("0.4.0"));
}

#[test]
fn latest_version_reports_a_404() {
    let server = FakeRelease::start();
    let err = latest_version_from(&server.latest_url(), PATIENT).unwrap_err();
    assert!(
        matches!(err, ReleaseError::Status { status: 404, .. }),
        "{err:?}"
    );
    assert!(err.to_string().contains("/latest.json"), "{err}");
}

#[test]
fn latest_version_rejects_bad_content() {
    let server = FakeRelease::start();
    let url = format!("{}/vt/latest.json", server.base());
    let cases: [(&[u8], &str); 8] = [
        (b"not json", "not JSON"),
        (b"[]", "no \"version\""),
        (b"{}", "no \"version\""),
        (br#"{"version":4}"#, "\"version\" is not a string"),
        (
            br#"{"version":"v0.4.0"}"#,
            "version v0.4.0 is not <major>.<minor>.<patch>",
        ),
        (
            br#"{"version":"01.2.3"}"#,
            "version 01.2.3 is not <major>.<minor>.<patch>",
        ),
        (
            br#"{"version":"0.4"}"#,
            "version 0.4 is not <major>.<minor>.<patch>",
        ),
        (&[0xff, 0xfe], "not JSON"),
    ];
    for (body, expected) in cases {
        server.put("t", "latest.json", body);
        let err = latest_version_from(&url, PATIENT).unwrap_err();
        match &err {
            ReleaseError::BadLatest { url: got, what } => {
                assert_eq!(got, &url, "{body:?}");
                assert_eq!(what, expected, "{body:?}");
            }
            other => panic!("{body:?}: {other:?}"),
        }
        assert_eq!(err.to_string(), format!("{url} is not valid: {expected}"));
    }
}

#[test]
fn latest_version_reports_a_server_that_is_gone() {
    let server = FakeRelease::start();
    let url = server.latest_url();
    drop(server);
    let err = latest_version_from(&url, PATIENT).unwrap_err();
    assert!(matches!(err, ReleaseError::Network { .. }), "{err:?}");
}

#[test]
fn latest_version_gives_up_after_the_total_timeout() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!(
        "http://127.0.0.1:{}/latest.json",
        listener.local_addr().unwrap().port()
    );
    let quick = LatestTimeouts {
        total: Duration::from_millis(100),
        ..PATIENT
    };
    let started = Instant::now();
    let err = latest_version_from(&url, quick).unwrap_err();
    let took = started.elapsed();
    assert!(matches!(err, ReleaseError::Network { .. }), "{err:?}");
    assert!(took < Duration::from_secs(10), "took {took:?}");
    drop(listener);
}
