use crate::alone::{Alone, url_of};
use crate::testing::{SKILL, row, write};

#[tokio::test]
async fn a_commit_is_looked_into_once() {
    let alone = Alone::start_with(&[], |_| {}).await;
    let id = alone.add_jira("qa").await;
    let skills = async || row(&alone.list().await, "jira")["skills"].clone();
    assert_eq!(skills().await, 1);
    let folder = alone.inner().marketplaces().join(&id);
    write(&folder, "jira/skills/b/SKILL.md", SKILL);
    assert_eq!(skills().await, 1);

    for name in ["b", "c"] {
        let file = (&*format!("jira/skills/{name}/SKILL.md"), SKILL);
        alone.git.commit(&url_of("qa"), &[file]);
    }
    assert_eq!(alone.refresh(&id).await, None);
    assert_eq!(skills().await, 3);
    alone.plugins.shutdown().await;
}
