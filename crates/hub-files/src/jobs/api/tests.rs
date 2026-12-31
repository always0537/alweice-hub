use super::super::JobState;
use super::*;
use crate::rig::{Answer, Rig, body, browser, eventually, text};

async fn started(rig: &Rig, asked: &Value) -> Result<Value, ApiError> {
    let auth = browser();
    start_job(&rig.state, auth.as_deref(), &HeaderMap::new(), body(asked)).await
}

fn asked(op: &str, source: &Path, dest: &Path) -> Value {
    json!({"op": op, "sources": [text(source)], "dest": text(dest)})
}

async fn refused(rig: &Rig, asked: &Value) -> (u16, &'static str, String) {
    let e = started(rig, asked).await.unwrap_err();
    assert!(rig.state.files.jobs.list().is_empty());
    (e.status.as_u16(), e.code, e.message)
}

#[tokio::test]
async fn a_bad_request_starts_nothing() {
    let rig = Rig::new();
    let file = rig.file("src/a.txt", b"a");
    let dest = rig.folder("dest");
    let too_many: Vec<String> = (0..=1000).map(|n| format!("~/f{n}")).collect();
    let mut bad = vec![asked("link", &file, &dest)];
    for sources in [json!([]), json!("~/a"), json!([1]), json!(too_many)] {
        bad.push(json!({"op": "copy", "sources": sources, "dest": text(&dest)}));
    }
    for asked in &bad {
        let (status, code, _) = refused(&rig, asked).await;
        assert_eq!((status, code), (400, "BAD_REQUEST"), "{asked}");
    }
    let relative = asked("copy", Path::new("src/a.txt"), &dest);
    let (status, code, _) = refused(&rig, &relative).await;
    assert_eq!((status, code), (400, "DIR_NOT_ABSOLUTE"));
}

#[tokio::test]
async fn a_destination_must_be_a_folder_that_is_not_hubs() {
    let rig = Rig::new();
    let file = rig.file("src/a.txt", b"a");
    for (dest, status, code) in [
        (rig.at("nowhere"), 404, "DIR_NOT_FOUND"),
        (file.clone(), 400, "NOT_A_DIR"),
        (rig.data_dir(), 403, "PATH_LOCKED"),
    ] {
        let told = refused(&rig, &asked("copy", &file, &dest)).await;
        assert_eq!((told.0, told.1), (status, code), "{dest:?}");
    }
}

#[tokio::test]
async fn a_folder_does_not_go_into_itself() {
    let rig = Rig::new();
    let (folder, sub) = (rig.folder("a"), rig.folder("a/sub"));
    for (op, dest, message) in [
        ("move", &sub, "Can't move a folder into itself."),
        ("copy", &folder, "Can't copy a folder into itself."),
    ] {
        let expected = (400, "INTO_ITSELF", message.to_string());
        assert_eq!(refused(&rig, &asked(op, &folder, dest)).await, expected);
    }
}

#[tokio::test]
async fn a_move_into_where_it_is_is_done_at_once() {
    let rig = Rig::new();
    let file = rig.file("src/a.txt", b"a");
    let started = started(&rig, &asked("move", &file, &rig.at("src"))).await;
    let job = &started.unwrap()["job"];
    assert_eq!(job["state"], "done", "{job}");
    assert_eq!(job["results"], json!([]));
    assert_eq!(std::fs::read(&file).unwrap(), b"a");
}

async fn asking(rig: &Rig) -> String {
    let file = rig.file("src/x.txt", b"new");
    let dest = rig.file("dest/x.txt", b"old");
    let asked = asked("copy", &file, dest.parent().unwrap());
    let answer = start(rig.state(), browser(), HeaderMap::new(), body(&asked)).await;
    let id = Answer::of(answer).await.json()["job"]["id"].clone();
    let id = id.as_str().unwrap().to_string();
    let state = || rig.state.files.jobs.get(&id).unwrap().state;
    eventually("the job asks", || state() == JobState::Asking).await;
    id
}

async fn answered(rig: &Rig, id: &str, how: &str) -> Answer {
    let another = Auth::Cookie {
        id_hash: "another-browser".to_string(),
    };
    let asked = body(&json!({"answers": {"x.txt": how}}));
    let id = UrlPath(id.to_string());
    let answer = answer(
        rig.state(),
        id,
        Some(Extension(another)),
        HeaderMap::new(),
        asked,
    );
    Answer::of(answer.await).await
}

#[tokio::test]
async fn a_job_goes_on_without_the_browser_that_started_it() {
    let rig = Rig::new();
    let id = asking(&rig).await;
    assert_eq!(answered(&rig, &id, "replace").await.status, 200);
    let state = || rig.state.files.jobs.get(&id).unwrap().state;
    eventually("the job is done", || state() == JobState::Done).await;
    assert_eq!(std::fs::read(rig.at("dest/x.txt")).unwrap(), b"new");
}

#[tokio::test]
async fn a_job_is_gone_after_a_restart() {
    let rig = Rig::new();
    let id = asking(&rig).await;
    let rig = rig.restarted();
    let listed = list(rig.state(), browser(), HeaderMap::new()).await;
    assert_eq!(Answer::of(listed).await.json(), json!({ "jobs": [] }));
    let r = answered(&rig, &id, "keep").await;
    r.assert_error(404, "JOB_NOT_FOUND");
}
