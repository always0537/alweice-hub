use std::collections::BTreeMap;

use super::*;

#[test]
fn asks_nobody() {
    for (ssh_is_set, ssh) in [(false, Some("ssh -o BatchMode=yes")), (true, None)] {
        let cmd = command(Path::new("git"), Path::new("r"), "origin", ssh_is_set);
        let envs = cmd.as_std().get_envs();
        let envs: BTreeMap<_, _> = envs
            .filter_map(|(name, value)| Some((name.to_str()?, value?.to_str()?)))
            .collect();
        for (name, value) in [
            ("GIT_TERMINAL_PROMPT", Some("0")),
            ("GCM_INTERACTIVE", Some("never")),
            ("GIT_ASKPASS", Some("")),
            ("SSH_ASKPASS", Some("")),
            ("GIT_SSH_COMMAND", ssh),
        ] {
            assert_eq!(envs.get(name).copied(), value, "{name}");
        }
    }
}
