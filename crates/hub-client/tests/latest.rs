//! `latest_version`: reading `latest.json` from the fake Release server, what it refuses, the
//! timeouts, and the address a test build takes from `<executable>.test-latest-url`.

use std::net::TcpListener;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use hub_client::release::{
    LATEST_TIMEOUTS, LatestTimeouts, ReleaseError, latest_url, latest_version, latest_version_from,
};
use hub_client::testing::fake_release::FakeRelease;
use hub_client::version::Version;

/// Short timeouts, so a test that waits for one does not take long.
const SHORT: LatestTimeouts = LatestTimeouts {
    connect: Duration::from_secs(1),
    total: Duration::from_secs(1),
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
    let version = latest_version_from(&server.latest_url(), SHORT).unwrap();
    assert_eq!(version, v("0.4.0"));
    assert_eq!(server.requests(), ["/latest.json"]);
}

#[test]
fn latest_version_ignores_other_keys() {
    let server = FakeRelease::start();
    server.put("t", "latest.json", br#"{"version":"0.4.0","x":1}"#);
    let url = format!("{}/vt/latest.json", server.base());
    assert_eq!(latest_version_from(&url, SHORT).unwrap(), v("0.4.0"));
}

#[test]
fn latest_version_reports_a_404() {
    let server = FakeRelease::start();
    let err = latest_version_from(&server.latest_url(), SHORT).unwrap_err();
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
        let err = latest_version_from(&url, SHORT).unwrap_err();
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
    let err = latest_version_from(&url, SHORT).unwrap_err();
    assert!(matches!(err, ReleaseError::Network { .. }), "{err:?}");
}

#[test]
fn latest_version_gives_up_after_the_total_timeout() {
    // Accepts connections (the system does, into the backlog) but never answers.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!(
        "http://127.0.0.1:{}/latest.json",
        listener.local_addr().unwrap().port()
    );
    let started = Instant::now();
    let err = latest_version_from(&url, SHORT).unwrap_err();
    let took = started.elapsed();
    assert!(matches!(err, ReleaseError::Network { .. }), "{err:?}");
    assert!(took < Duration::from_secs(10), "took {took:?}");
    drop(listener);
}

#[test]
fn latest_timeouts_are_10_and_20_seconds() {
    assert_eq!(LATEST_TIMEOUTS.connect, Duration::from_secs(10));
    assert_eq!(LATEST_TIMEOUTS.total, Duration::from_secs(20));
}

/// `<this test executable>.test-latest-url`, removed when dropped (also on a panic).
struct SidecarGuard(PathBuf);

impl SidecarGuard {
    fn new() -> SidecarGuard {
        let mut name = std::env::current_exe().unwrap().into_os_string();
        name.push(".test-latest-url");
        SidecarGuard(PathBuf::from(name))
    }

    fn write(&self, text: &str) {
        std::fs::write(&self.0, text).unwrap();
    }
}

impl Drop for SidecarGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Everything whose result depends on the sidecar file, in one test so that tests running in
/// parallel never see each other's file.
#[test]
fn test_build_latest_switch() {
    let server = FakeRelease::start();
    server.put_latest("0.4.0");
    let sidecar = SidecarGuard::new();

    // No sidecar: no address, and no request is sent.
    assert!(!sidecar.0.exists(), "{} is left over", sidecar.0.display());
    assert_eq!(latest_url(), None);
    let err = latest_version().unwrap_err();
    assert!(matches!(err, ReleaseError::NoLatestUrl), "{err:?}");
    assert_eq!(
        err.to_string(),
        "This test build has no .test-latest-url next to the executable"
    );
    assert!(server.requests().is_empty(), "{:?}", server.requests());

    // The fake server's address, with whitespace around it.
    sidecar.write(&format!("  {}\n", server.latest_url()));
    assert_eq!(latest_url(), Some(server.latest_url()));
    assert_eq!(latest_version().unwrap(), v("0.4.0"));
    assert_eq!(server.requests(), ["/latest.json"]);

    // Only whitespace: no address.
    sidecar.write(" \n\t ");
    assert_eq!(latest_url(), None);
}
