//! What the window shows: `HubState`, sent on `hub://state` and returned by `hub_state`.

use serde::Serialize;

use crate::status::Kind;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoreView {
    /// This program's version: the core runs in this process.
    pub version: String,
    pub api: u32,
    /// `None` until the core has bound a port.
    pub port: Option<u16>,
    pub at_login: bool,
}

/// Only the updater (a later version) makes these; until then `HubState::update` is always `None`.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum UpdatePhase {
    Available,
    Downloading,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateView {
    pub version: String,
    pub phase: UpdatePhase,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubState {
    pub kind: Kind,
    pub core: CoreView,
    pub log: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub update: Option<UpdateView>,
}

/// `hub_update` acts only while an update is available or has failed.
pub fn accepts_update(update: Option<&UpdateView>) -> bool {
    update.is_some_and(|u| matches!(u.phase, UpdatePhase::Available | UpdatePhase::Failed))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(kind: Kind, port: Option<u16>) -> HubState {
        HubState {
            kind,
            core: CoreView {
                version: "0.2.0".to_string(),
                api: 1,
                port,
                at_login: false,
            },
            log: r"C:\Users\u\.alweice-hub\logs\hub.log".to_string(),
            update: None,
        }
    }

    #[test]
    fn running_matches_the_interface_example() {
        let json = serde_json::to_string(&state(Kind::Running, Some(7800))).unwrap();
        assert_eq!(
            json,
            r#"{"kind":"running","core":{"version":"0.2.0","api":1,"port":7800,"atLogin":false},"log":"C:\\Users\\u\\.alweice-hub\\logs\\hub.log"}"#
        );
    }

    #[test]
    fn every_kind() {
        for (kind, name) in [
            (Kind::Loading, "loading"),
            (Kind::Running, "running"),
            (Kind::Stopped, "stopped"),
            (Kind::StartFailed, "startFailed"),
        ] {
            let value = serde_json::to_value(state(kind, Some(7801))).unwrap();
            assert_eq!(value["kind"], name);
            assert!(value.get("update").is_none());
        }
    }

    #[test]
    fn no_port_is_null() {
        let json = serde_json::to_string(&state(Kind::Loading, None)).unwrap();
        assert!(json.contains(r#""port":null"#), "{json}");
    }

    #[test]
    fn update_is_written_when_present() {
        let mut s = state(Kind::Running, Some(7800));
        s.update = Some(UpdateView {
            version: "0.3.0".to_string(),
            phase: UpdatePhase::Failed,
            log: None,
        });
        let value = serde_json::to_value(&s).unwrap();
        assert_eq!(
            value["update"],
            serde_json::json!({"version": "0.3.0", "phase": "failed"})
        );
    }

    #[test]
    fn update_requests_are_ignored_without_an_offer() {
        assert!(!accepts_update(None));
        let mut u = UpdateView {
            version: "0.3.0".to_string(),
            phase: UpdatePhase::Downloading,
            log: None,
        };
        assert!(!accepts_update(Some(&u)));
        u.phase = UpdatePhase::Available;
        assert!(accepts_update(Some(&u)));
        u.phase = UpdatePhase::Failed;
        assert!(accepts_update(Some(&u)));
    }
}
