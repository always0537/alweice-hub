//! The Release signature: the signed message, the release key, what
//! `verify_sums_signature_with` accepts and refuses, the test signer, and the key a test build
//! takes from `<executable>.test-update-key`.

use std::path::PathBuf;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use hub_client::release::{
    PUBLIC_KEY, SignatureError, signing_message, update_public_key, verify_sums_signature,
    verify_sums_signature_with,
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
fn signature_error_messages() {
    assert_eq!(
        SignatureError::Malformed.to_string(),
        "SHA256SUMS.sig is not a valid signature"
    );
    assert_eq!(
        SignatureError::Mismatch.to_string(),
        "The signature in SHA256SUMS.sig does not match SHA256SUMS"
    );
    assert_eq!(
        SignatureError::Missing.to_string(),
        "The release has no SHA256SUMS.sig"
    );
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

/// An older Release's `SHA256SUMS` and signature do not pass for a newer version.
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

#[test]
fn test_signer_is_deterministic() {
    let a = TestSigner::from_seed([1; 32]);
    let b = TestSigner::from_seed([1; 32]);
    assert_eq!(a.public_key(), b.public_key());
    assert_ne!(a.public_key(), TestSigner::from_seed([2; 32]).public_key());

    let hex = a.public_key_hex();
    assert_eq!(hex.len(), 64);
    assert!(
        hex.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)),
        "{hex}"
    );
    let decoded: Vec<u8> = (0..32)
        .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
        .collect();
    assert_eq!(decoded, a.public_key());

    let sig = a.sig_file(&v("0.4.0"), SUMS);
    let body = sig.strip_suffix('\n').expect("ends with a newline");
    assert_eq!(body.len(), 88, "{sig:?}");
    assert!(
        body.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/' | b'=')),
        "{sig:?}"
    );
    assert_eq!(BASE64.decode(body).unwrap().len(), 64);
}

/// `<this test executable>.test-update-key`, removed when dropped (also on a panic).
struct SidecarGuard(PathBuf);

impl SidecarGuard {
    fn new() -> SidecarGuard {
        let mut name = std::env::current_exe().unwrap().into_os_string();
        name.push(".test-update-key");
        SidecarGuard(PathBuf::from(name))
    }

    fn write(&self, text: &str) {
        std::fs::write(&self.0, text).unwrap();
    }
}

impl Drop for SidecarGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Everything whose result depends on the sidecar file, in one test so that tests running in
/// parallel never see each other's file.
#[test]
fn test_build_key_switch() {
    let signer = TestSigner::from_seed([1; 32]);
    let sig = signer.sig_file(&v("0.4.0"), SUMS);
    let sidecar = SidecarGuard::new();

    // No sidecar: no key, nothing verifies.
    assert!(!sidecar.0.exists(), "{} is left over", sidecar.0.display());
    assert_eq!(update_public_key(), None);
    assert_eq!(
        verify_sums_signature(&v("0.4.0"), SUMS, &sig),
        Err(SignatureError::Mismatch)
    );

    // The signer's key, with whitespace around it; then the same in upper case.
    let hex = signer.public_key_hex();
    for text in [format!("  {hex} \n"), format!("{}\n", hex.to_uppercase())] {
        sidecar.write(&text);
        assert_eq!(update_public_key(), Some(signer.public_key()), "{text:?}");
        assert_eq!(
            verify_sums_signature(&v("0.4.0"), SUMS, &sig),
            Ok(()),
            "{text:?}"
        );
    }

    // Not a key: 63 hex characters, a non-hex character, only whitespace.
    let mut with_g = hex.clone();
    with_g.replace_range(10..11, "g");
    for text in [hex[..63].to_string(), with_g, " \n\t ".to_string()] {
        sidecar.write(&text);
        assert_eq!(update_public_key(), None, "{text:?}");
    }
}
