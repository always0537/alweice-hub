use super::*;

const A: &str = "alweice-01AAAAAAAAAAAAAAAAAAAAAAAA";
const B: &str = "alweice-01BBBBBBBBBBBBBBBBBBBBBBBB";

fn line(alias: &str, key: &str) -> String {
    format!("{alias} ssh-ed25519 {key}")
}

#[tokio::test]
async fn add_replaces_the_aliases_line_and_keeps_the_others() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("known_hosts");
    add(&file, A, &line(A, "KEY1")).await.unwrap();
    add(&file, B, &line(B, "KEY2")).await.unwrap();
    add(&file, A, &line(A, "KEY3")).await.unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    assert_eq!(text, format!("{}\n{}\n", line(B, "KEY2"), line(A, "KEY3")));
    assert_eq!(
        add(&file, A, &line(B, "KEY4")).await,
        Err(SshError::Io(format!("the host key line is not for {A}")))
    );
}

#[tokio::test]
async fn remove_takes_out_only_that_alias() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("known_hosts");
    // No file: nothing to do.
    remove(&file, A).await.unwrap();
    assert!(!file.exists());
    std::fs::write(
        &file,
        format!("# mine\n{}\n{}\n", line(A, "K1"), line(B, "K2")),
    )
    .unwrap();
    // Not there: the file is left as it is.
    remove(&file, "alweice-other").await.unwrap();
    remove(&file, A).await.unwrap();
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        format!("# mine\n{}\n", line(B, "K2"))
    );
    let leftovers: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
    assert_eq!(leftovers.len(), 1, "a temporary file was left");
}

#[tokio::test]
async fn a_file_where_the_folder_should_be_is_an_io_error() {
    let dir = tempfile::tempdir().unwrap();
    let not_a_folder = dir.path().join("ssh");
    std::fs::write(&not_a_folder, "x").unwrap();
    let file = not_a_folder.join("known_hosts");
    assert!(matches!(remove(&file, A).await, Err(SshError::Io(_))));
    assert!(matches!(
        add(&file, A, &line(A, "K")).await,
        Err(SshError::Io(_))
    ));
    assert!(matches!(first_line(&file).await, Err(SshError::Io(_))));
}

#[test]
fn hosts_and_key_types_of_lines() {
    let l = line(A, "AAAA");
    assert_eq!(host_of(&l), Some(A));
    assert_eq!(key_type_of(&l), Some("ssh-ed25519"));
    assert_eq!(host_of("  # comment"), None);
    assert_eq!(host_of(""), None);
}

#[tokio::test]
async fn aliases_match_without_case() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("known_hosts");
    let lower = A.to_lowercase();
    add(&file, A, &line(&lower, "K1")).await.unwrap();
    remove(&file, A).await.unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "");
}
