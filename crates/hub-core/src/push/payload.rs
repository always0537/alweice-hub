//! What a push says (PRD-25 I6): `{"v":1,"kind":…,"session":…,"title":…}`. Only the kind and
//! the conversation's title (decisions 14, 20): never what the agent said, a request, a folder
//! or an agent's name.

use serde_json::json;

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
