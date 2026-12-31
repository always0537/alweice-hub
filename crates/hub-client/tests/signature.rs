use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use hub_client::release::{
    PUBLIC_KEY, SignatureError, signing_message, verify_sums_signature_with,
};
use hub_client::testing::signer::TestSigner;
use hub_client::version::Version;

const SUMS: &[u8] =
    b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  alweice-hub-linux-x64\n";

fn v(s: &str) -> Version {
    Version::parse(s).unwrap()
}

#[test]
fn signing_message_is_the_prefix_and_the_sums() {
    assert_eq!(
        signing_message(&v("0.4.0"), b"abc\n"),
        b"alweice-hub release v0.4.0\nabc\n".to_vec()
    );
}

#[test]
fn malformed_signature_files() {
    let short = format!("{}\n", BASE64.encode([7u8; 63]));
    let long = format!("{}\n", BASE64.encode([7u8; 65]));
    for text in ["@@@\n", short.as_str(), long.as_str(), ""] {
        for key in [Some(PUBLIC_KEY), None] {
            assert_eq!(
                verify_sums_signature_with(key, &v("0.4.0"), SUMS, text),
                Err(SignatureError::Malformed),
                "{text:?}"
            );
        }
    }
}

#[test]
fn public_key_is_the_release_key() {
    let hex: String = PUBLIC_KEY.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(
        hex,
        "d0d185e89be69dbf24995ed6357f2c153b65c19e80e1c3a3bbec1affa04b532b"
    );
    assert!(ed25519_dalek::VerifyingKey::from_bytes(&PUBLIC_KEY).is_ok());
}

#[test]
fn signature_from_the_key_verifies() {
    let signer = TestSigner::from_seed([1; 32]);
    let sig = signer.sig_file(&v("0.4.0"), SUMS);
    assert_eq!(
        verify_sums_signature_with(Some(signer.public_key()), &v("0.4.0"), SUMS, &sig),
        Ok(())
    );
}

#[test]
fn signature_from_another_key_is_a_mismatch() {
    let key = TestSigner::from_seed([1; 32]).public_key();
    let sig = TestSigner::from_seed([2; 32]).sig_file(&v("0.4.0"), SUMS);
    assert_eq!(
        verify_sums_signature_with(Some(key), &v("0.4.0"), SUMS, &sig),
        Err(SignatureError::Mismatch)
    );
}

#[test]
fn signature_for_another_version_is_a_mismatch() {
    let signer = TestSigner::from_seed([1; 32]);
    let sig = signer.sig_file(&v("0.3.0"), SUMS);
    assert_eq!(
        verify_sums_signature_with(Some(signer.public_key()), &v("0.4.0"), SUMS, &sig),
        Err(SignatureError::Mismatch)
    );
}

#[test]
fn changed_sums_are_a_mismatch() {
    let signer = TestSigner::from_seed([1; 32]);
    let sig = signer.sig_file(&v("0.4.0"), SUMS);
    let mut changed = SUMS.to_vec();
    changed[0] = b'1';
    assert_ne!(changed, SUMS);
    assert_eq!(
        verify_sums_signature_with(Some(signer.public_key()), &v("0.4.0"), &changed, &sig),
        Err(SignatureError::Mismatch)
    );
}

#[test]
fn no_key_or_bad_key_is_a_mismatch() {
    let sig = TestSigner::from_seed([1; 32]).sig_file(&v("0.4.0"), SUMS);
    // Not a valid Ed25519 point (unlike all 0x00 or all 0xff, which the library accepts).
    let bad = [0x02; 32];
    assert!(ed25519_dalek::VerifyingKey::from_bytes(&bad).is_err());
    for key in [None, Some(bad)] {
        assert_eq!(
            verify_sums_signature_with(key, &v("0.4.0"), SUMS, &sig),
            Err(SignatureError::Mismatch),
            "{key:?}"
        );
    }
}

#[test]
fn signature_file_whitespace_is_ignored() {
    let signer = TestSigner::from_seed([1; 32]);
    let sig = signer.sig_file(&v("0.4.0"), SUMS);
    let bare = sig.trim();
    for text in [
        format!("  {bare}  \n\n"),
        format!("{bare}\r\n"),
        format!("\t{bare}"),
    ] {
        assert_eq!(
            verify_sums_signature_with(Some(signer.public_key()), &v("0.4.0"), SUMS, &text),
            Ok(()),
            "{text:?}"
        );
    }
}
