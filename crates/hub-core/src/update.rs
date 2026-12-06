//! Checking npm for a newer version. The result lives in `<dataDir>/update.json`; `status`
//! only reads it.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::{Map, Value};

use crate::files::write_atomic;
use crate::{log, time};

pub const UPDATE_FILE: &str = "update.json";

pub const NPM_DIST_TAGS_URL: &str =
    "https://registry.npmjs.org/-/package/@alweice0537%2Falweice-hub/dist-tags";

/// A check is due again this long after the last attempt.
pub const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

/// The whole request, reading the body included.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

const SCOPE: &str = "update check";

pub fn update_file_path(data_dir: &Path) -> PathBuf {
    data_dir.join(UPDATE_FILE)
}

/// The fields of `update.json` this build uses. A field that is missing or not a string is
/// `None`. Writing keeps every other field (the desktop app adds its own).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdateFile {
    pub attempted_at: Option<String>,
    pub checked_at: Option<String>,
    pub latest: Option<String>,
}

fn read_map(data_dir: &Path) -> Map<String, Value> {
    fs::read(update_file_path(data_dir))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|v| match v {
            Value::Object(map) => Some(map),
            _ => None,
        })
        .unwrap_or_default()
}

fn string_field(map: &Map<String, Value>, key: &str) -> Option<String> {
    map.get(key).and_then(Value::as_str).map(str::to_string)
}

/// A file that is not a JSON object reads as empty.
pub fn read_update_file(data_dir: &Path) -> UpdateFile {
    let map = read_map(data_dir);
    UpdateFile {
        attempted_at: string_field(&map, "attemptedAt"),
        checked_at: string_field(&map, "checkedAt"),
        latest: string_field(&map, "latest"),
    }
}

/// Re-reads the file and sets the fields that are `Some`; every other field stays as it is.
pub fn write_update_file(data_dir: &Path, fields: &UpdateFile) -> io::Result<()> {
    let mut map = read_map(data_dir);
    for (key, value) in [
        ("attemptedAt", &fields.attempted_at),
        ("checkedAt", &fields.checked_at),
        ("latest", &fields.latest),
    ] {
        if let Some(v) = value {
            map.insert(key.to_string(), Value::String(v.clone()));
        }
    }
    let bytes = serde_json::to_vec_pretty(&Value::Object(map)).map_err(io::Error::other)?;
    write_atomic(&update_file_path(data_dir), &bytes)
}

/// Writes `attemptedAt`.
pub fn record_attempt(data_dir: &Path, now: SystemTime) -> io::Result<()> {
    let fields = UpdateFile {
        attempted_at: Some(time::format_time(now)),
        ..Default::default()
    };
    write_update_file(data_dir, &fields)
}

/// `x.y.z`, three non-negative integers; anything else (`v1.0.0`, `1.0.0-beta.1`) is `None`.
pub fn parse_version(s: &str) -> Option<(u64, u64, u64)> {
    let mut parts = s.split('.');
    let mut next = || -> Option<u64> {
        let p = parts.next()?;
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        p.parse().ok()
    };
    let v = (next()?, next()?, next()?);
    parts.next().is_none().then_some(v)
}

/// `a` is a higher `x.y.z` than `b`; false when either does not parse.
pub fn is_newer(a: &str, b: &str) -> bool {
    match (parse_version(a), parse_version(b)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

/// Never attempted, attempted `CHECK_INTERVAL` or longer ago, or attempted in the future (the
/// clock went back).
pub fn update_due(attempted_at: Option<SystemTime>, now: SystemTime) -> bool {
    match attempted_at {
        None => true,
        Some(t) if t > now => true,
        Some(t) => now.duration_since(t).is_ok_and(|d| d >= CHECK_INTERVAL),
    }
}

/// `update_due` for the attempt recorded in `update.json`.
pub fn update_due_in(data_dir: &Path, now: SystemTime) -> bool {
    let attempted = read_update_file(data_dir)
        .attempted_at
        .and_then(|s| time::parse_time(&s));
    update_due(attempted, now)
}

/// The client every check uses. `None` when TLS cannot be set up.
pub fn http_client() -> Option<reqwest::Client> {
    let builder =
        reqwest::Client::builder().user_agent(concat!("alweice-hub/", env!("CARGO_PKG_VERSION")));
    // Test builds only ask a fake registry on 127.0.0.1, which a configured proxy would not reach.
    #[cfg(any(test, feature = "test-hooks"))]
    let builder = builder.no_proxy();
    builder.build().ok()
}

/// reqwest's own message leaves out the cause ("error sending request for url ...").
fn describe(e: reqwest::Error) -> String {
    if e.is_timeout() {
        return "timed out".to_string();
    }
    let mut text = e.to_string();
    let mut source = std::error::Error::source(&e);
    while let Some(s) = source {
        text.push_str(": ");
        text.push_str(&s.to_string());
        source = s.source();
    }
    text
}

async fn fetch_latest(
    http: &reqwest::Client,
    url: &str,
    timeout: Duration,
) -> Result<String, String> {
    let response = http
        .get(url)
        .timeout(timeout)
        .send()
        .await
        .map_err(describe)?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("HTTP {status}"));
    }
    let body: Value = response.json().await.map_err(describe)?;
    let latest = body
        .get("latest")
        .and_then(Value::as_str)
        .ok_or("no latest version in the response")?;
    if parse_version(latest).is_none() {
        return Err(format!("latest is not x.y.z: {latest:?}"));
    }
    Ok(latest.to_string())
}

/// One check: records the attempt first, then asks `url`. Failures only go to the log.
pub async fn check_npm_at(
    data_dir: &Path,
    http: &reqwest::Client,
    url: Option<&str>,
    timeout: Duration,
) {
    if let Err(e) = record_attempt(data_dir, SystemTime::now()) {
        log::append_in(data_dir, SCOPE, &format!("cannot write update.json: {e}"));
    }
    log::append_in(data_dir, SCOPE, "started");
    let Some(url) = url else {
        log::append_in(data_dir, SCOPE, "npm: no test registry");
        return;
    };
    match fetch_latest(http, url, timeout).await {
        Ok(latest) => {
            let fields = UpdateFile {
                checked_at: Some(time::now()),
                latest: Some(latest.clone()),
                ..Default::default()
            };
            match write_update_file(data_dir, &fields) {
                Ok(()) => log::append_in(data_dir, SCOPE, &format!("latest {latest}")),
                Err(e) => {
                    log::append_in(data_dir, SCOPE, &format!("cannot write update.json: {e}"))
                }
            }
        }
        Err(reason) => log::append_in(data_dir, SCOPE, &format!("npm: {reason}")),
    }
}

/// The registry to ask. Test builds ask only HUB_TEST_NPM_URL, and nothing when it is unset.
fn npm_url() -> Option<String> {
    #[cfg(feature = "test-hooks")]
    {
        crate::hooks::npm_url()
    }
    #[cfg(not(feature = "test-hooks"))]
    {
        Some(NPM_DIST_TAGS_URL.to_string())
    }
}

/// Asks npm for the `latest` version once and records it in `update.json`.
pub async fn check_npm(data_dir: &Path, http: &reqwest::Client) {
    check_npm_at(data_dir, http, npm_url().as_deref(), REQUEST_TIMEOUT).await
}

/// The time on the wall, which keeps going while the machine sleeps (tokio's timers do not).
pub trait Clock: Send + Sync {
    fn now(&self) -> SystemTime;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> SystemTime {
        SystemTime::now()
    }
}

/// The first check runs this long after the core starts, whatever `update.json` says.
pub const FIRST_CHECK_DELAY: Duration = Duration::from_secs(30);

/// After the first check, `update.json` is looked at this often; the network is used only when
/// a check is due.
pub const DUE_POLL_INTERVAL: Duration = Duration::from_secs(60);

/// Runs `check` after `FIRST_CHECK_DELAY`, then whenever `update_due` says so. Never returns;
/// one check finishes before the next is considered. The last attempt is also kept in memory,
/// so an `update.json` that cannot be written does not turn into a check every minute.
pub async fn run_schedule<F, Fut>(clock: &dyn Clock, data_dir: &Path, mut check: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    tokio::time::sleep(FIRST_CHECK_DELAY).await;
    let mut last = clock.now();
    check().await;
    loop {
        tokio::time::sleep(DUE_POLL_INTERVAL).await;
        let now = clock.now();
        if update_due(Some(last), now) && update_due_in(data_dir, now) {
            last = now;
            check().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::Instant;

    const HOUR: Duration = Duration::from_secs(60 * 60);

    fn log_text(dir: &Path) -> String {
        fs::read_to_string(crate::paths::log_file_in(dir)).unwrap_or_default()
    }

    #[test]
    fn write_keeps_unknown_fields() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            update_file_path(dir.path()),
            r#"{"latest":"0.3.0","notified":"0.3.0","pending":{"version":"0.3.0"},"failed":{"version":"0.3.0","log":"x"}}"#,
        )
        .unwrap();
        write_update_file(
            dir.path(),
            &UpdateFile {
                attempted_at: Some("2026-12-20T08:00:00.000Z".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        let value: Value =
            serde_json::from_slice(&fs::read(update_file_path(dir.path())).unwrap()).unwrap();
        assert_eq!(value["attemptedAt"], "2026-12-20T08:00:00.000Z");
        assert_eq!(value["latest"], "0.3.0");
        assert_eq!(value["notified"], "0.3.0");
        assert_eq!(value["pending"]["version"], "0.3.0");
        assert_eq!(value["failed"]["log"], "x");
    }

    #[test]
    fn reads_fields_and_treats_bad_files_as_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_update_file(dir.path()), UpdateFile::default());
        fs::write(
            update_file_path(dir.path()),
            r#"{"attemptedAt":"a","checkedAt":null,"latest":5}"#,
        )
        .unwrap();
        assert_eq!(
            read_update_file(dir.path()),
            UpdateFile {
                attempted_at: Some("a".to_string()),
                ..Default::default()
            }
        );
        for text in ["{not json", "[1,2]", "\"0.3.0\"", ""] {
            fs::write(update_file_path(dir.path()), text).unwrap();
            assert_eq!(
                read_update_file(dir.path()),
                UpdateFile::default(),
                "{text}"
            );
        }
    }

    #[test]
    fn a_leftover_tmp_file_does_not_affect_reading() {
        let dir = tempfile::tempdir().unwrap();
        write_update_file(
            dir.path(),
            &UpdateFile {
                latest: Some("0.3.0".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        fs::write(dir.path().join("update.json.4242.tmp"), "{\"latest\":").unwrap();
        assert_eq!(
            read_update_file(dir.path()).latest.as_deref(),
            Some("0.3.0")
        );
    }

    #[test]
    fn newer_versions() {
        assert!(is_newer("0.3.0", "0.2.0"));
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(is_newer("1.0.0", "0.99.99"));
        assert!(!is_newer("0.2.0", "0.2.0"));
        assert!(!is_newer("0.2.0", "0.3.0"));
        assert!(!is_newer("0.3.0-beta.1", "0.2.0"));
        assert!(!is_newer("v0.3.0", "0.2.0"));
        assert!(!is_newer("0.3.0", "v0.2.0"));
        assert!(!is_newer("0.3", "0.2.0"));
        assert!(!is_newer("0.3.0.1", "0.2.0"));
        assert!(!is_newer("0..3", "0.2.0"));
    }

    #[test]
    fn due_rules() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        assert!(update_due(None, now));
        assert!(update_due(Some(now - 6 * HOUR), now));
        assert!(!update_due(
            Some(now - 6 * HOUR + Duration::from_secs(60)),
            now
        ));
        assert!(!update_due(Some(now), now));
        assert!(update_due(Some(now + Duration::from_secs(60)), now));
    }

    #[test]
    fn due_from_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        assert!(update_due_in(dir.path(), now));
        record_attempt(dir.path(), now).unwrap();
        assert!(!update_due_in(dir.path(), now));
        fs::write(update_file_path(dir.path()), r#"{"attemptedAt":"garbage"}"#).unwrap();
        assert!(update_due_in(dir.path(), now));
    }

    enum Reply {
        Respond(&'static str, &'static str),
        Hang,
    }

    /// Serves `reply` to every connection on 127.0.0.1:<port> and returns the URL and a counter
    /// of the requests seen.
    fn fake_registry(reply: Reply) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        // Above 7800, the user's real hub.
        let listener = loop {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            if l.local_addr().unwrap().port() > hub_platform::DEFAULT_PORT {
                break l;
            }
        };
        let port = listener.local_addr().unwrap().port();
        let seen = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = seen.clone();
        std::thread::spawn(move || {
            let mut held = Vec::new();
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf);
                match reply {
                    Reply::Respond(status, body) => {
                        let _ = write!(
                            stream,
                            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                    }
                    Reply::Hang => held.push(stream),
                }
            }
        });
        (
            format!("http://127.0.0.1:{port}/-/package/@alweice0537%2Falweice-hub/dist-tags"),
            seen,
        )
    }

    fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    fn check(dir: &Path, url: Option<&str>, timeout: Duration) {
        let http = http_client().unwrap();
        rt().block_on(check_npm_at(dir, &http, url, timeout));
    }

    #[test]
    fn a_valid_answer_is_recorded() {
        let dir = tempfile::tempdir().unwrap();
        let (url, _) = fake_registry(Reply::Respond("200 OK", r#"{"latest":"9.9.9"}"#));
        check(dir.path(), Some(&url), Duration::from_secs(5));
        let file = read_update_file(dir.path());
        assert_eq!(file.latest.as_deref(), Some("9.9.9"));
        assert!(
            file.attempted_at
                .and_then(|s| time::parse_time(&s))
                .is_some()
        );
        assert!(file.checked_at.and_then(|s| time::parse_time(&s)).is_some());
        let log = log_text(dir.path());
        assert!(log.contains("update check: started"), "{log}");
        assert!(log.contains("update check: latest 9.9.9"), "{log}");
    }

    #[test]
    fn bad_answers_leave_latest_alone() {
        for reply in [
            Reply::Respond("200 OK", r#"{"latest":"latest"}"#),
            Reply::Respond("500 Internal Server Error", r#"{"latest":"9.9.9"}"#),
            Reply::Respond("200 OK", "not json"),
            Reply::Respond("200 OK", r#"{"next":"9.9.9"}"#),
        ] {
            let dir = tempfile::tempdir().unwrap();
            fs::write(update_file_path(dir.path()), r#"{"latest":"0.1.0"}"#).unwrap();
            let (url, _) = fake_registry(reply);
            check(dir.path(), Some(&url), Duration::from_secs(5));
            let file = read_update_file(dir.path());
            assert_eq!(file.latest.as_deref(), Some("0.1.0"));
            assert!(file.attempted_at.is_some());
            assert_eq!(file.checked_at, None);
            let log = log_text(dir.path());
            assert!(log.contains("update check: npm: "), "{log}");
        }
    }

    #[test]
    fn a_silent_registry_times_out() {
        let dir = tempfile::tempdir().unwrap();
        let (url, seen) = fake_registry(Reply::Hang);
        let started = Instant::now();
        check(dir.path(), Some(&url), Duration::from_secs(1));
        let took = started.elapsed();
        println!("timed out after {took:?}");
        assert!(took >= Duration::from_millis(900), "{took:?}");
        assert!(took < Duration::from_secs(4), "{took:?}");
        assert_eq!(seen.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert!(read_update_file(dir.path()).attempted_at.is_some());
        assert!(log_text(dir.path()).contains("update check: npm: "));
    }

    struct FakeClock(std::sync::Mutex<SystemTime>);

    impl FakeClock {
        fn set(&self, t: SystemTime) {
            *self.0.lock().unwrap() = t;
        }
    }

    impl Clock for FakeClock {
        fn now(&self) -> SystemTime {
            *self.0.lock().unwrap()
        }
    }

    /// Advances paused tokio time by `d`, letting the schedule run.
    async fn pass(d: Duration) {
        tokio::time::sleep(d).await;
    }

    #[tokio::test(start_paused = true)]
    async fn schedule_first_check_then_when_due() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let dir = tempfile::tempdir().unwrap();
        let start = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        let clock = Arc::new(FakeClock(std::sync::Mutex::new(start)));
        // A check made just before start: the first scheduled check runs anyway.
        record_attempt(dir.path(), start).unwrap();
        let checks = Arc::new(AtomicUsize::new(0));

        let task = {
            let clock = clock.clone();
            let checks = checks.clone();
            let data_dir = dir.path().to_path_buf();
            tokio::spawn(async move {
                let c = clock.clone();
                run_schedule(&*clock, &data_dir.clone(), move || {
                    checks.fetch_add(1, Ordering::SeqCst);
                    record_attempt(&data_dir, c.now()).unwrap();
                    std::future::ready(())
                })
                .await
            })
        };
        let count = || checks.load(Ordering::SeqCst);

        pass(Duration::from_secs(29)).await;
        assert_eq!(count(), 0, "before 30 s");
        pass(Duration::from_secs(2)).await;
        assert_eq!(count(), 1, "at 30 s");

        // Wall time moves with tokio time, short of six hours since the attempt.
        for minute in 1..=10 {
            clock.set(start + Duration::from_secs(60 * minute));
            pass(Duration::from_secs(60)).await;
        }
        assert_eq!(count(), 1, "not due yet");

        // The machine slept: tokio time barely moved, the wall clock jumped six hours.
        clock.set(start + 6 * HOUR);
        pass(Duration::from_secs(61)).await;
        assert_eq!(count(), 2, "due after six hours, within a minute");
        pass(Duration::from_secs(60 * 5)).await;
        assert_eq!(count(), 2, "the new attempt is recent");

        // The clock went back before the recorded attempt.
        clock.set(start);
        pass(Duration::from_secs(61)).await;
        assert_eq!(count(), 3, "an attempt in the future is due");

        task.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn schedule_without_a_writable_file_still_waits_six_hours() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let dir = tempfile::tempdir().unwrap();
        let start = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        let clock = Arc::new(FakeClock(std::sync::Mutex::new(start)));
        let checks = Arc::new(AtomicUsize::new(0));
        let task = {
            let clock = clock.clone();
            let checks = checks.clone();
            let data_dir = dir.path().to_path_buf();
            tokio::spawn(async move {
                // The check never manages to record its attempt.
                run_schedule(&*clock, &data_dir, move || {
                    checks.fetch_add(1, Ordering::SeqCst);
                    std::future::ready(())
                })
                .await
            })
        };
        pass(Duration::from_secs(31)).await;
        assert_eq!(checks.load(Ordering::SeqCst), 1);
        for minute in 1..=30 {
            clock.set(start + Duration::from_secs(60 * minute));
            pass(Duration::from_secs(60)).await;
        }
        assert_eq!(checks.load(Ordering::SeqCst), 1, "no check every minute");
        clock.set(start + 6 * HOUR);
        pass(Duration::from_secs(61)).await;
        assert_eq!(checks.load(Ordering::SeqCst), 2);
        task.abort();
    }

    #[test]
    fn no_url_sends_nothing() {
        let dir = tempfile::tempdir().unwrap();
        check(dir.path(), None, Duration::from_secs(1));
        let file = read_update_file(dir.path());
        assert!(file.attempted_at.is_some());
        assert_eq!(file.latest, None);
        let log = log_text(dir.path());
        assert!(log.contains("update check: started"), "{log}");
        assert!(log.contains("update check: npm: no test registry"), "{log}");
    }
}
