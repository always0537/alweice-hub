use super::*;
use crate::rig::{Rig, body, browser, text};

#[tokio::test]
async fn a_folder_is_made_in_home_and_beside_it() {
    let rig = Rig::new();
    let proj = rig.folder("proj");
    for (dir, name) in [
        (&*proj, "notes"),
        (&rig.home(), "top"),
        (rig.tmp.path(), "beside"),
    ] {
        let asked = body(&json!({"path": text(dir), "name": name}));
        let auth = browser();
        let made = run(&rig.state, auth.as_deref(), &HeaderMap::new(), asked).await;
        assert_eq!(text(&made.unwrap()), rig.normalized(&dir.join(name)));
        assert!(dir.join(name).is_dir(), "{name}");
    }
}
