use std::path::Path;

use serde_json::{Value, json};

use crate::alone::Alone;
use crate::alone::projects::key_of;
use crate::folder::tests::link;
use crate::testing::write;

async fn view(alone: &Alone, agent: &str, cwd: &Path) -> Value {
    json!(alone.projects.view(agent, cwd).await.unwrap().unwrap())
}

#[tokio::test]
async fn what_the_hub_turned_off_can_be_turned_on() {
    let (alone, _) = Alone::with_projects().await;
    let root = alone.new_repo("one");
    let names = ".agents/plugins.json";
    write(&root, names, r#"{"exclude":["wiki"]}"#);
    let way = root.with_file_name("way");
    assert!(link(&root, &way));
    alone.work_in(&[&root]).await;
    alone.work_in_repo(&way, &root, &key_of(&root)).await;
    let set = alone.set_in(&root, "agy", "jira", Some(false)).await;
    assert!(set.is_ok_and(|codes| codes.is_empty()));
    let text = std::fs::read_to_string(root.join(names)).unwrap();
    assert_eq!(text, r#"{"exclude":["wiki","jira"]}"#);
    for cwd in [&root, &way] {
        let shown = view(&alone, "agy", cwd).await;
        let blocked = |at: usize| shown["plugins"][at]["blocked"].clone();
        assert_eq!(shown["plugins"][0]["set"], false);
        assert_eq!((blocked(0), blocked(1)), (Value::Null, json!("excluded")));
    }
    alone.plugins.shutdown().await;
}
