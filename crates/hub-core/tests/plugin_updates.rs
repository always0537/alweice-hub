//! Updating installed plugins in every agent (PRD-55). Marketplaces are Git repositories on this
//! machine and the agents' plugins are in memory (`common::plugins`); no real CLI and no real
//! account is ever touched.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;

use common::plugins::{SKILL, core, install as put_in_store, list, names_in, row, store, write};
use common::sign_in;

#[test]
fn a_restart_puts_the_store_right() {
    let (mut c, _) = core();
    for name in ["jira", "anc"] {
        put_in_store(&c, "01GONE", name, &[("skills/a/SKILL.md", SKILL)]);
    }
    let store = store(&c);
    fs::rename(store.join("plugins/jira"), store.join(".old-jira")).unwrap();
    write(&store, ".old-anc/skills/a/SKILL.md", "old");
    c.restart();
    let cookie = sign_in(&c);
    let listed = list(&c, &cookie);
    for name in ["jira", "anc"] {
        assert_eq!(row(&listed, name)["installed"], true, "{name}");
        let text = fs::read_to_string(store.join("plugins").join(name).join("skills/a/SKILL.md"));
        assert_eq!(text.unwrap(), SKILL, "{name}");
    }
    assert_eq!(names_in(&store), [".claude-plugin", "plugins"]);
}
