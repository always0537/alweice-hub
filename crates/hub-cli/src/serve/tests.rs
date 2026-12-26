use hub_client::release::SignatureError;

use super::*;

#[test]
fn only_a_release_that_could_not_be_asked_is_unavailable() {
    let status = |status| ReleaseError::Status {
        url: "u".into(),
        status,
    };
    for e in [
        status(404),
        ReleaseError::Signature(SignatureError::Missing),
        ReleaseError::Signature(SignatureError::Mismatch),
        ReleaseError::Sums("line 1".into()),
    ] {
        let why = e.to_string();
        assert_eq!(release_of(Err(e)), Release::NotReleased(why));
    }
    for e in [
        status(503),
        ReleaseError::Network {
            url: "u".into(),
            message: "down".into(),
        },
    ] {
        let why = e.to_string();
        assert_eq!(release_of(Err(e)), Release::Unavailable(why));
    }
    let sums = [("alweice-hub-x", "a"), ("install.sh", "b")]
        .map(|(name, hash)| (name.to_string(), hash.to_string()));
    assert_eq!(
        release_of(Ok(sums.into())),
        Release::Hashes(vec!["a".into()])
    );
}
