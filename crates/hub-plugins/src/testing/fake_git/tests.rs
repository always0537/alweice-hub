use super::super::read_files;
use super::*;

const URL: &str = "https://git.example/qa";

fn sha(id: &str) -> Option<Rev> {
    Some(Rev::Sha(id.to_string()))
}

#[tokio::test]
async fn downloads_what_was_committed() {
    let dir = tempfile::tempdir().unwrap();
    let git = FakeGit::default();
    let first = git.commit(URL, &[("a/x", "1"), ("b/x", "1")]);
    git.tag(URL, "v1");
    let last = git.commit_without(URL, "a", &[("c", "2")]);
    assert_ne!(first, last);
    let tag = |name: &str| Some(Rev::Ref(name.to_string()));
    let old = [("a/x", "1"), ("b/x", "1")];
    let new = [("b/x", "1"), ("c", "2")];
    let cases = [
        (None, &last, new),
        (tag("v1"), &first, old),
        (sha(&first), &first, old),
    ];
    for (at, (rev, commit, files)) in cases.into_iter().enumerate() {
        let to = dir.path().join(at.to_string());
        let done = git.download(URL, rev.as_ref(), &to, dir.path()).await;
        assert_eq!(done.as_ref(), Ok(commit));
        let files = files.map(|(rel, text)| (rel.to_string(), text.to_string()));
        assert_eq!(read_files(&to), files.into());
        let newest = git.newest(URL, rev.as_ref(), dir.path()).await;
        assert_eq!(newest.unwrap().as_ref(), Some(commit));
    }
    let to = dir.path().join("none");
    let missing = tag("v2");
    let none = git.newest(URL, missing.as_ref(), dir.path()).await;
    assert_eq!(none, Ok(None));
    let none = git.download(URL, missing.as_ref(), &to, dir.path());
    assert!(none.await.is_err());
    assert_eq!([git.asks(URL), git.downloads(URL)], [3, 4]);
}

#[tokio::test]
async fn fails_and_waits_when_told_to() {
    let dir = tempfile::tempdir().unwrap();
    let git = FakeGit::default();
    let ask = || git.newest(URL, None, dir.path());
    assert!(ask().await.is_err());
    let commit = git.commit(URL, &[]);
    git.fail(URL, "no");
    assert_eq!(ask().await, Err("no".to_string()));
    git.mend(URL);

    let held = git.hold(URL);
    assert!(!git.has_waited(URL));
    let let_go = async {
        while !git.has_waited(URL) {
            tokio::task::yield_now().await;
        }
        held.add_permits(1);
    };
    let (answer, ()) = tokio::join!(ask(), let_go);
    assert_eq!(answer, Ok(Some(commit)));
}
