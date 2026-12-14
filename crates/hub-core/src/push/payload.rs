//! What a push says (PRD-25 I6): `{"v":1,"kind":…,"session":…,"title":…}`. Only the kind and
//! the conversation's title (decisions 14, 20): never what the agent said, a request, a folder
//! or an agent's name. A remote machine's conversation also has the machine's id and name
//! (DESIGN-34 I3): `"machine":{"id":…,"name":…}`.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::sessions::NoticeKind;

/// The push body: `kind`, the session it is about (`None`: none) and its title.
fn body(kind: &str, session: Option<&str>, title: &str) -> Vec<u8> {
    json!({ "v": 1, "kind": kind, "session": session, "title": title })
        .to_string()
        .into_bytes()
}

/// The test notification sent on turning notifications on (decision 31).
pub(crate) fn test() -> Vec<u8> {
    body("test", None, "")
}

/// A notice about `session`, whose title is `title` (`""`: none).
pub(crate) fn notice(kind: NoticeKind, session: &str, title: &str) -> Vec<u8> {
    body(kind.as_str(), Some(session), title)
}

/// A notice about `session` of the remote machine whose id is `machine` and name `name`.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn remote_notice(
    kind: NoticeKind,
    session: &str,
    title: &str,
    machine: &str,
    name: &str,
) -> Vec<u8> {
    json!({
        "v": 1,
        "kind": kind.as_str(),
        "session": session,
        "title": title,
        "machine": { "id": machine, "name": name },
    })
    .to_string()
    .into_bytes()
}

/// The push `Topic` of a session's notices: the first 24 bytes of the SHA-256 of its id, as
/// base64url (32 characters, as RFC 8030 allows). A newer notice of the session replaces one
/// the push service has not delivered yet, so a device that was away gets one per session.
pub(crate) fn topic(session: &str) -> String {
    URL_SAFE_NO_PAD.encode(&Sha256::digest(session.as_bytes())[..24])
}

/// The push `Topic` of the notices of `session` on the remote machine `machine` (its id): as
/// [`topic`], of `"<machine>:<session>"`, so the same session id on two machines never shares
/// one.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn remote_topic(machine: &str, session: &str) -> String {
    topic(&format!("{machine}:{session}"))
}
