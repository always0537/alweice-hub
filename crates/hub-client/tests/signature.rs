//! The Release signature: the signed message, the release key, and what
//! `verify_sums_signature_with` accepts and refuses.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use hub_client::release::{
    PUBLIC_KEY, SignatureError, signing_message, verify_sums_signature_with,
};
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
