//! `alweice-hub serve` as a process.

mod common;

use std::fs;
use std::net::TcpListener;

use common::{Core, http, hub};
use hub_platform::testing::{interrupt, private_dir_problem, private_file_problem};

fn core_json(data: &std::path::Path) -> serde_json::Value {
    serde_json::from_str(&fs::read_to_string(data.join("core.json")).unwrap()).unwrap()
}

#[test]
fn serve_prints_the_address_and_writes_core_json() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let web = dir.path().join("web");
    fs::create_dir(&web).unwrap();
    let core = Core::serve(&data, &web);
    assert_eq!(
        core.first_lines,
        vec![
            format!("Alweice Hub is running at http://127.0.0.1:{}/", core.port),
            format!(
                "Web app not found at {}; only the API is available.",
                web.display()
            ),
        ]
    );
    let record = core_json(&data);
    assert_eq!(record["pid"], core.pid());
    assert_eq!(record["port"], core.port);
    assert!(record["startedAt"].as_u64().is_some(), "{record}");
    assert!(record["hubId"].as_str().is_some(), "{record}");
    assert!(record["boundToSession"].is_boolean(), "{record}");
    assert_eq!(record.as_object().unwrap().len(), 5, "{record}");
    assert_eq!(private_dir_problem(&data).unwrap(), None);
    let r = http(core.port, "GET", "/api/auth/state", &[], None);
    assert_eq!(r.status, 200);
    assert_eq!(
        r.json(),
        serde_json::json!({
            "api": hub_client::API_VERSION,
            "passwordSet": false,
            "signedIn": false,
            "locked": null,
            "lockAfterSecs": 300,
            "device": null
        })
    );
    assert_eq!(http(core.port, "GET", "/agents", &[], None).status, 404);
    let log = fs::read_to_string(data.join("logs").join("core.log")).unwrap();
    assert!(log.contains(" INFO Started: pid "), "{log}");
}

#[test]
fn serve_with_web_app_prints_one_line() {
    let dir = tempfile::tempdir().unwrap();
    let web = dir.path().join("web");
    fs::create_dir(&web).unwrap();
    fs::write(web.join("index.html"), "<div id=\"app\"></div>").unwrap();
    let core = Core::serve(&dir.path().join("data"), &web);
    assert_eq!(core.first_lines.len(), 1, "{:?}", core.first_lines);
    let r = http(core.port, "GET", "/agents", &[], None);
    assert_eq!(r.status, 200);
    assert_eq!(r.body, "<div id=\"app\"></div>");
}

#[test]
fn a_second_core_on_the_same_folder_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let first = Core::serve(&data, dir.path());
    let out = hub(&data, &["serve", "--port", "0"]).output().unwrap();
    assert!(!out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out.stderr).trim(),
        format!(
            "Another core is already running for this data folder (pid {}).",
            first.pid()
        )
    );
    // The first one still owns core.json.
    assert_eq!(core_json(&data)["pid"], first.pid());
}

#[test]
fn a_used_port_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port().to_string();
    let data = dir.path().join("data");
    let out = hub(&data, &["serve", "--port", &port]).output().unwrap();
    // 3: starting again would fail the same way.
    assert_eq!(out.status.code(), Some(3));
    assert_eq!(
        String::from_utf8_lossy(&out.stderr).trim(),
        format!("Port {port} is in use.")
    );
    let log = fs::read_to_string(data.join("logs").join("core.log")).unwrap();
    assert!(
        log.trim_end()
            .ends_with(&format!("Z ERROR Start failed: Port {port} is in use.")),
        "{log}"
    );
}

#[test]
fn a_broken_config_json_stops_serve_with_3_and_a_log_line() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    fs::create_dir_all(&data).unwrap();
    fs::write(data.join("config.json"), "{not json").unwrap();
    // Even with a port given.
    let out = hub(&data, &["serve", "--port", "0"]).output().unwrap();
    assert_eq!(out.status.code(), Some(3));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.trim().starts_with("config.json is not valid: "),
        "{stderr}"
    );
    let log = fs::read_to_string(data.join("logs").join("core.log")).unwrap();
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines.len(), 1, "{log}");
    assert!(
        lines[0].contains("Z ERROR Start failed: config.json is not valid: "),
        "{log}"
    );
    assert!(!data.join("core.json").exists());
    assert_eq!(
        fs::read_to_string(data.join("config.json")).unwrap(),
        "{not json"
    );
}

#[test]
fn serve_takes_the_port_from_config_json() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port();
    fs::create_dir_all(&data).unwrap();
    fs::write(data.join("config.json"), format!(r#"{{"port": {port}}}"#)).unwrap();
    // No --port and no HUB_PORT: the setting's port, which is taken here.
    let out = hub(&data, &["serve"]).output().unwrap();
    assert_eq!(out.status.code(), Some(3));
    assert_eq!(
        String::from_utf8_lossy(&out.stderr).trim(),
        format!("Port {port} is in use.")
    );
}

#[test]
fn data_dir_option_wins_over_hub_data_dir() {
    let dir = tempfile::tempdir().unwrap();
    let env_dir = dir.path().join("env");
    let opt_dir = dir.path().join("opt");
    let mut cmd = hub(&env_dir, &["serve", "--port", "0", "--data-dir"]);
    cmd.arg(&opt_dir).arg("--web-dir").arg(dir.path());
    let core = Core::start(cmd);
    assert_eq!(core_json(&opt_dir)["port"], core.port);
    assert!(!env_dir.exists());
}

#[test]
fn hub_port_environment_variable_sets_the_port() {
    let dir = tempfile::tempdir().unwrap();
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port().to_string();
    let out = hub(&dir.path().join("data"), &["serve"])
        .env("HUB_PORT", &port)
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&out.stderr).trim(),
        format!("Port {port} is in use.")
    );
}

#[test]
fn the_token_is_new_on_every_start_and_private() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let token_file = data.join("token");
    let mut tokens = Vec::new();
    for _ in 0..2 {
        let core = Core::serve(&data, dir.path());
        let token = fs::read_to_string(&token_file).unwrap();
        assert_eq!(token.len(), 43, "32 bytes in base64url");
        assert_eq!(private_file_problem(&token_file).unwrap(), None);
        tokens.push(token);
        drop(core);
    }
    assert_ne!(tokens[0], tokens[1]);
}

#[test]
fn ctrl_c_stops_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let mut core = Core::serve(&data, dir.path());
    assert!(data.join("core.json").exists());
    if !interrupt(core.pid()).unwrap() {
        eprintln!("skipped: this OS cannot send Ctrl+C to the core from a test");
        return;
    }
    assert_eq!(core.wait_exit(), Some(0));
    assert!(!data.join("core.json").exists());
    let log = fs::read_to_string(data.join("logs").join("core.log")).unwrap();
    assert!(log.contains(" INFO Stopped."), "{log}");
}

#[cfg(feature = "test-hooks")]
#[test]
fn hub_test_home_replaces_the_home_folder() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let os_home = dir.path().join("os-home");
    fs::create_dir(&home).unwrap();
    fs::create_dir(&os_home).unwrap();
    let mut cmd = common::exe();
    cmd.env("HUB_TEST_HOME", &home)
        // Even if the hook were missing, nothing lands in the real home folder.
        .env("USERPROFILE", &os_home)
        .env("HOME", &os_home)
        .env("HUB_TEST_PATH", dir.path())
        .args(["serve", "--port", "0", "--web-dir"])
        .arg(dir.path());
    let core = Core::start(cmd);
    assert_eq!(core_json(&home.join(".alweice-hub"))["port"], core.port);
    assert!(!os_home.join(".alweice-hub").exists());
}

/// `.test-bump-db`: the first run upgrades the database and bumps it past this version (1), a
/// second run finds it newer (3, which systemd does not restart), and so does the build without
/// the file.
#[cfg(feature = "test-hooks")]
#[test]
fn test_bump_db_upgrades_then_bumps_and_fails() {
    use common::install_env::run_timed;
    let dir = tempfile::tempdir().unwrap();
    let exe = dir
        .path()
        .join(format!("alweice-hub{}", std::env::consts::EXE_SUFFIX));
    common::copy_this_build(&exe);
    fs::write(common::sidecar(&exe, "test-bump-db"), "").unwrap();
    let data = dir.path().join("data");
    let serve = |exe: &std::path::Path| {
        let mut cmd = common::exe_at(exe);
        cmd.args(["serve", "--port", "0", "--data-dir"]).arg(&data);
        run_timed(cmd)
    };

    let out = serve(&exe);
    let stderr = common::text(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("serve fails on purpose (test-bump-db next to the executable)"),
        "{stderr}"
    );
    assert!(data.join("hub.db").is_file());

    let out = serve(&exe);
    let stderr = common::text(&out.stderr);
    assert_eq!(out.status.code(), Some(3), "{stderr}");
    assert!(
        stderr.contains(
            "serve fails on purpose (test-bump-db): This data folder was created by a newer \
             version."
        ),
        "{stderr}"
    );

    let out = serve(std::path::Path::new(env!("CARGO_BIN_EXE_alweice-hub")));
    let stderr = common::text(&out.stderr);
    assert_eq!(out.status.code(), Some(3), "{stderr}");
    assert!(
        stderr.contains("This data folder was created by a newer version."),
        "{stderr}"
    );
}
