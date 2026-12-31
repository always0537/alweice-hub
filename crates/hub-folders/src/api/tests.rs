use super::*;
use crate::Follower;
use crate::rig::Rig;
use crate::testing::s;

#[tokio::test]
async fn a_folder_that_is_gone() {
    let rig = Rig::new();
    let gone = rig.at("gone");
    let follower = Follower::Session("s1".to_string());
    rig.folders.track(&follower, &gone);
    let browser = Auth::Cookie {
        id_hash: "a-browser".to_string(),
    };
    let folder = s(&gone).to_string();
    let asked = changes(
        State(rig.state.clone()),
        Some(Extension(browser)),
        HeaderMap::new(),
        Ok(Query(ChangesQuery { folder })),
    );
    let e = asked.await.err().unwrap();
    let told = (e.status.as_u16(), e.code, &*e.message);
    assert_eq!(told, (404, "FOLDER_NOT_FOUND", "Folder not found."));
}
