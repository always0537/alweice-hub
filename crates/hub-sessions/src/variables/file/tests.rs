use std::fs;

use hub_folders::testing::link;

use super::*;
use crate::testing::alone::Alone;
use crate::variables::tests::assert_has;

#[tokio::test]
async fn the_byte_order_mark_and_the_link_stay() {
    let alone = Alone::start().await;
    let set_x = async |kind: &str, dir: &Path| {
        let record = alone.add_agent(kind, Some(dir), &dir.file_name().unwrap().to_string_lossy());
        let place = Place::of(&record, &alone.home(), &alone.state.kinds).unwrap();
        let change = Change {
            set: [("X".to_string(), "x".to_string())].into(),
            ..Change::default()
        };
        let changed = place.change(alone.state.clone(), change, || ()).await;
        assert_eq!(changed, Ok(()));
    };

    let marked = alone.folder("marked").join("config.toml");
    fs::write(&marked, "\u{feff}model = \"m\"\n").unwrap();
    set_x("codex", marked.parent().unwrap()).await;
    assert_has(&marked, &[("X", "x")]);
    let text = fs::read_to_string(&marked).unwrap();
    assert!(text.starts_with("\u{feff}model = \"m\"\n"), "{text:?}");
    assert_eq!(text.matches('\u{feff}').count(), 1);

    let real = alone.folder("elsewhere").join("real.json");
    fs::write(&real, "{}").unwrap();
    let linked = alone.folder("linked").join("settings.json");
    if !link(&real, &linked) {
        return;
    }
    set_x("claude", linked.parent().unwrap()).await;
    assert_has(&linked, &[("X", "x")]);
    assert!(fs::symlink_metadata(&linked).unwrap().is_symlink());
    assert!(fs::read_to_string(&real).unwrap().contains("\"X\""));
}
