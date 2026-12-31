use super::*;

#[tokio::test]
async fn a_folder_that_is_gone() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(must_exist(tmp.path()).await, Ok(()));
    let e = must_exist(&tmp.path().join("gone")).await.unwrap_err();
    let told = (e.status.as_u16(), e.code, &*e.message);
    assert_eq!(told, (404, "FOLDER_NOT_FOUND", "Folder not found."));
}
