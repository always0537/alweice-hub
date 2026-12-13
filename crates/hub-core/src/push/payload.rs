//! What a push says (PRD-25 I6): `{"v":1,"kind":…,"session":…,"title":…}`. Only the kind and
//! the conversation's title (decisions 14, 20): never what the agent said, a request, a folder
//! or an agent's name.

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
    let kind = match kind {
        NoticeKind::NeedsYou => "needs_you",
        NoticeKind::Done => "done",
        NoticeKind::Failed => "failed",
    };
    body(kind, Some(session), title)
}

/// The push `Topic` of a session's notices: the first 24 bytes of the SHA-256 of its id, as
/// base64url (32 characters, as RFC 8030 allows). A newer notice of the session replaces one
/// the push service has not delivered yet, so a device that was away gets one per session.
pub(crate) fn topic(session: &str) -> String {
    URL_SAFE_NO_PAD.encode(&Sha256::digest(session.as_bytes())[..24])
}
