use super::*;
use crate::testing::assert_asks_nobody;

#[test]
fn asks_nobody() {
    let (git, root) = (Path::new("git"), Path::new("r"));
    assert_asks_nobody(|ssh_is_set| command(git, root, "origin", ssh_is_set));
}
