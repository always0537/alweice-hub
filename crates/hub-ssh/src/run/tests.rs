use super::*;

#[tokio::test]
async fn only_the_last_64_kb_are_kept() {
    let mut input = vec![b'a'; 200 * 1024];
    input.extend_from_slice(b"the end");
    let kept = read_tail(input.as_slice(), OUTPUT_LIMIT).await;
    assert_eq!(kept.len(), OUTPUT_LIMIT);
    assert!(kept.ends_with(b"the end"));

    let short = read_tail(&b"short"[..], OUTPUT_LIMIT).await;
    assert_eq!(short, b"short");
}

#[test]
fn a_character_cut_at_the_front_is_dropped() {
    let bytes = "é!".as_bytes();
    assert_eq!(text(&bytes[1..]), "!");
    assert_eq!(text("é!".as_bytes()), "é!");
    assert_eq!(text(&[0x80, 0x80]), "");
}

#[tokio::test]
async fn a_missing_program_is_ssh_missing() {
    let _children = crate::tests::CHILDREN.read().await;
    let dir = tempfile::tempdir().unwrap();
    let err = run(
        &dir.path().join("no-ssh-here"),
        Vec::new(),
        &[],
        Duration::from_secs(5),
    )
    .await
    .unwrap_err();
    assert_eq!(err, SshError::SshMissing);
}
