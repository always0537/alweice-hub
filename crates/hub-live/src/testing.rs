use std::path::Path;

use crate::tool::Asker;

pub fn asker(session: &str, cwd: &Path) -> Asker {
    Asker {
        session: session.to_string(),
        agent: "agent".to_string(),
        kind: "kind".to_string(),
        cwd: cwd.to_path_buf(),
    }
}
