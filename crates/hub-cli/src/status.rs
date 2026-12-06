//! `status [--json]`.

use std::path::{Path, PathBuf};

use hub_core::runtime::{self, is_under};
use hub_core::{API, PROBE_TIMEOUT, Probe, log, probe, version};
use hub_platform::{AutostartState, LINGER_HINT, Platform};
use serde::Serialize;

use crate::common::{log_path, query_npm, url};
use crate::out::out;

/// Everything `status` reports, gathered before formatting.
pub struct StatusView {
    pub version: String,
    pub port: u16,
    pub probe: Probe,
    pub autostart: AutostartState,
    pub mechanism: String,
    pub linger: Option<bool>,
    pub data_dir: PathBuf,
    pub log: PathBuf,
}

const INDENT: &str = "           ";

impl StatusView {
    /// The running core is an older copy from this data folder's `runtime/`.
    fn outdated_copy(&self) -> Option<&str> {
        let Probe::Running(info) = &self.probe else {
            return None;
        };
        let root = runtime::runtime_root(&self.data_dir);
        let canonical_root = std::fs::canonicalize(&root).unwrap_or_else(|_| root.clone());
        let in_runtime = is_under(Path::new(&info.exec_path), &root, &canonical_root);
        (in_runtime && info.version != self.version).then_some(info.version.as_str())
    }
}

pub fn format_status(s: &StatusView) -> String {
    let mut lines = vec![format!("Alweice Hub {}", s.version)];
    match &s.probe {
        Probe::Running(info) => {
            lines.push(format!("Running:   yes, pid {}, {}", info.pid, url(s.port)));
            if let Some(running) = s.outdated_copy() {
                lines.push(format!(
                    "{INDENT}Running {running}; run alweice-hub restart to use {}",
                    s.version
                ));
            }
        }
        Probe::Stopped => lines.push("Running:   no".to_string()),
        Probe::Foreign(_) => lines.push(format!(
            "Running:   no, port {} is used by another program",
            s.port
        )),
    }
    lines.push(match &s.autostart {
        AutostartState::Registered { .. } => format!("At login:  yes ({})", s.mechanism),
        AutostartState::NotRegistered => "At login:  no".to_string(),
        AutostartState::Unavailable => format!("At login:  unavailable (no {})", s.mechanism),
    });
    if s.linger == Some(false) {
        lines.push(format!("{INDENT}{LINGER_HINT}"));
    }
    lines.push(format!("Data:      {}", s.data_dir.display()));
    lines.push(format!("Log:       {}", s.log.display()));
    lines.join("\n")
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StatusJson<'a> {
    version: &'a str,
    api: u32,
    port: u16,
    state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    running_version: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    running_api: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    running_exec_path: Option<&'a str>,
    manager: &'a str,
    autostart: Option<bool>,
    linger: Option<bool>,
    launcher: Option<&'a [String]>,
    data_dir: String,
    log: String,
}

/// One line, no indentation.
pub fn format_json(s: &StatusView) -> String {
    let running = match &s.probe {
        Probe::Running(info) => Some(info),
        _ => None,
    };
    let json = StatusJson {
        version: &s.version,
        api: API,
        port: s.port,
        state: match s.probe {
            Probe::Running(_) => "running",
            Probe::Stopped => "stopped",
            Probe::Foreign(_) => "foreign",
        },
        running_version: running.map(|i| i.version.as_str()),
        running_api: running.map(|i| i.api),
        pid: running.map(|i| i.pid),
        running_exec_path: running.map(|i| i.exec_path.as_str()),
        manager: &s.mechanism,
        autostart: match s.autostart {
            AutostartState::Registered { .. } => Some(true),
            AutostartState::NotRegistered => Some(false),
            AutostartState::Unavailable => None,
        },
        linger: s.linger,
        launcher: match &s.autostart {
            AutostartState::Registered { argv, .. } => Some(argv),
            _ => None,
        },
        data_dir: s.data_dir.to_string_lossy().into_owned(),
        log: s.log.to_string_lossy().into_owned(),
    };
    serde_json::to_string(&json).unwrap_or_default()
}

pub async fn status(platform: &Platform, data_dir: &Path, port: u16, json: bool) -> i32 {
    if let Err(e) = runtime::ensure_runtime_copy(platform, data_dir) {
        log::append(
            platform,
            "cli",
            &format!(
                "could not prepare {}: {e}",
                runtime::version_dir(data_dir).display()
            ),
        );
    }
    let view = gather(platform, data_dir, port).await;
    out(&if json {
        format_json(&view)
    } else {
        format_status(&view)
    });
    0
}

/// Probes the port and reads the login item.
pub async fn gather(platform: &Platform, data_dir: &Path, port: u16) -> StatusView {
    let probe = probe(platform, port, PROBE_TIMEOUT, data_dir).await;
    // An unreadable login item shows as not registered; the log says why.
    let autostart = query_npm(platform).unwrap_or(AutostartState::NotRegistered);
    let linger = match autostart {
        AutostartState::Registered { .. } => platform.linger.lingering(),
        _ => None,
    };
    StatusView {
        version: version().to_string(),
        port,
        probe,
        autostart,
        mechanism: platform.autostart.mechanism().to_string(),
        linger,
        data_dir: data_dir.to_path_buf(),
        log: log_path(platform, data_dir),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hub_core::{ForeignKind, HubInfo};

    fn data() -> PathBuf {
        PathBuf::from("/home/u/.alweice-hub")
    }

    fn view(probe: Probe) -> StatusView {
        StatusView {
            version: "0.2.0".to_string(),
            port: 7800,
            probe,
            autostart: AutostartState::NotRegistered,
            mechanism: "systemd".to_string(),
            linger: None,
            data_dir: data(),
            log: data().join("logs").join("hub.log"),
        }
    }

    fn running(version: &str, exec_path: PathBuf) -> Probe {
        Probe::Running(HubInfo {
            version: version.to_string(),
            api: 1,
            pid: 4242,
            exec_path: exec_path.to_string_lossy().into_owned(),
        })
    }

    fn tail(s: &StatusView) -> String {
        format!(
            "Data:      {}\nLog:       {}",
            s.data_dir.display(),
            s.log.display()
        )
    }

    #[test]
    fn running_same_version() {
        let v = view(running(
            "0.2.0",
            data().join("runtime").join("0.2.0").join("alweice-hub"),
        ));
        assert_eq!(
            format_status(&v),
            format!(
                "Alweice Hub 0.2.0\nRunning:   yes, pid 4242, http://127.0.0.1:7800\nAt login:  no\n{}",
                tail(&v)
            )
        );
    }

    #[test]
    fn running_older_copy_gets_the_restart_hint() {
        let v = view(running(
            "0.1.9",
            data().join("runtime").join("0.1.9").join("alweice-hub"),
        ));
        assert_eq!(
            format_status(&v),
            format!(
                "Alweice Hub 0.2.0\nRunning:   yes, pid 4242, http://127.0.0.1:7800\n           Running 0.1.9; run alweice-hub restart to use 0.2.0\nAt login:  no\n{}",
                tail(&v)
            )
        );
    }

    #[test]
    fn other_version_outside_runtime_has_no_hint() {
        let v = view(running("0.1.9", PathBuf::from("/usr/lib/node/alweice-hub")));
        assert_eq!(
            format_status(&v),
            format!(
                "Alweice Hub 0.2.0\nRunning:   yes, pid 4242, http://127.0.0.1:7800\nAt login:  no\n{}",
                tail(&v)
            )
        );
    }

    #[test]
    fn stopped_and_foreign() {
        let v = view(Probe::Stopped);
        assert_eq!(
            format_status(&v),
            format!(
                "Alweice Hub 0.2.0\nRunning:   no\nAt login:  no\n{}",
                tail(&v)
            )
        );
        let v = view(Probe::Foreign(ForeignKind::Timeout));
        assert_eq!(
            format_status(&v),
            format!(
                "Alweice Hub 0.2.0\nRunning:   no, port 7800 is used by another program\nAt login:  no\n{}",
                tail(&v)
            )
        );
    }

    #[test]
    fn at_login_states_and_linger() {
        let mut v = view(Probe::Stopped);
        v.autostart = AutostartState::Registered {
            argv: vec!["x".to_string(), "run".to_string()],
            port: 7800,
        };
        v.linger = Some(false);
        assert_eq!(
            format_status(&v),
            format!(
                "Alweice Hub 0.2.0\nRunning:   no\nAt login:  yes (systemd)\n           {LINGER_HINT}\n{}",
                tail(&v)
            )
        );
        for linger in [Some(true), None] {
            v.linger = linger;
            assert_eq!(
                format_status(&v),
                format!(
                    "Alweice Hub 0.2.0\nRunning:   no\nAt login:  yes (systemd)\n{}",
                    tail(&v)
                )
            );
        }
        v.autostart = AutostartState::Unavailable;
        v.linger = None;
        assert_eq!(
            format_status(&v),
            format!(
                "Alweice Hub 0.2.0\nRunning:   no\nAt login:  unavailable (no systemd)\n{}",
                tail(&v)
            )
        );
    }

    #[test]
    fn json_running_has_every_field_in_order() {
        let mut v = view(running("0.2.0", PathBuf::from("/x/alweice-hub")));
        v.autostart = AutostartState::Registered {
            argv: vec!["/x/alweice-hub".to_string(), "run".to_string()],
            port: 7800,
        };
        let json = format_json(&v);
        assert!(!json.contains('\n'));
        let keys: Vec<String> =
            serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&json)
                .unwrap()
                .keys()
                .cloned()
                .collect();
        let order: Vec<usize> = [
            "\"version\"",
            "\"api\"",
            "\"port\"",
            "\"state\"",
            "\"runningVersion\"",
            "\"runningApi\"",
            "\"pid\"",
            "\"runningExecPath\"",
            "\"manager\"",
            "\"autostart\"",
            "\"linger\"",
            "\"launcher\"",
            "\"dataDir\"",
            "\"log\"",
        ]
        .iter()
        .map(|k| {
            json.find(k)
                .unwrap_or_else(|| panic!("{k} missing in {json}"))
        })
        .collect();
        assert!(order.windows(2).all(|w| w[0] < w[1]), "{json}");
        assert_eq!(keys.len(), 14);
        assert!(json.contains(r#""state":"running""#));
        assert!(json.contains(r#""autostart":true"#));
        assert!(json.contains(r#""linger":null"#));
    }

    #[test]
    fn unavailable_login_item_from_the_platform() {
        let dir = tempfile::tempdir().unwrap();
        let state = hub_platform::FakeState::new(dir.path().join("home"))
            .with_data_dir(dir.path().to_path_buf());
        state.set_autostart_available(false);
        let platform = Platform::fake(state);
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let v = rt.block_on(gather(&platform, dir.path(), port));
        assert!(
            format_status(&v).contains(
                "
At login:  unavailable (no fake)
"
            ),
            "{}",
            format_status(&v)
        );
        let json: serde_json::Value = serde_json::from_str(&format_json(&v)).unwrap();
        assert!(json["autostart"].is_null());
    }

    #[test]
    fn json_stopped_leaves_out_running_fields() {
        let mut v = view(Probe::Stopped);
        v.autostart = AutostartState::Unavailable;
        let value: serde_json::Value = serde_json::from_str(&format_json(&v)).unwrap();
        assert_eq!(value["state"], "stopped");
        for key in ["runningVersion", "runningApi", "pid", "runningExecPath"] {
            assert!(value.get(key).is_none(), "{key}");
        }
        assert!(value["autostart"].is_null());
        assert!(value["launcher"].is_null());
    }
}
