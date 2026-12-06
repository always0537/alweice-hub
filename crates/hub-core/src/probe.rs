//! Is a core of this data directory running on a port?

use std::path::Path;
use std::time::Duration;

use hub_platform::Platform;
use serde::Deserialize;

use crate::http::{self, HttpError};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HubInfo {
    pub version: String,
    pub api: u32,
    pub pid: u32,
    pub exec_path: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForeignKind {
    Timeout,
    Reset,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Probe {
    Running(HubInfo),
    Stopped,
    Foreign(ForeignKind),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HubResponse {
    name: String,
    version: String,
    api: u32,
    pid: u32,
    data_dir: String,
    exec_path: String,
}

/// The timeout the CLI uses for every probe.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

/// `Running` only for a core that reports exactly this `data_dir`; another user's core, or one
/// isolated by a test, is `Foreign(Other)`.
pub async fn probe(platform: &Platform, port: u16, timeout: Duration, data_dir: &Path) -> Probe {
    let response = match http::request(platform, port, "GET", "/api/hub", &[], timeout).await {
        Ok(r) => r,
        Err(HttpError::Refused) => return Probe::Stopped,
        Err(HttpError::Timeout) => return Probe::Foreign(ForeignKind::Timeout),
        Err(HttpError::Reset) => return Probe::Foreign(ForeignKind::Reset),
        Err(HttpError::Other(_)) => return Probe::Foreign(ForeignKind::Other),
    };
    if response.status != 200 {
        return Probe::Foreign(ForeignKind::Other);
    }
    match serde_json::from_slice::<HubResponse>(&response.body) {
        Ok(hub) if hub.name == "alweice-hub" && hub.data_dir == *data_dir.to_string_lossy() => {
            Probe::Running(HubInfo {
                version: hub.version,
                api: hub.api,
                pid: hub.pid,
                exec_path: hub.exec_path,
            })
        }
        _ => Probe::Foreign(ForeignKind::Other),
    }
}
