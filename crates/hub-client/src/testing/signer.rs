//! A Release signer for tests: an Ed25519 key made from a seed, its public key (as
//! `<executable>.test-update-key` holds it) and `SHA256SUMS.sig` contents. The key is computed on
//! the spot and never written to a key file.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use ed25519_dalek::{Signer, SigningKey};

use crate::release::signing_message;
use crate::version::Version;

pub struct TestSigner {
    key: SigningKey,
}

impl TestSigner {
    /// The key for `seed`: the same seed always gives the same key.
    pub fn from_seed(seed: [u8; 32]) -> TestSigner {
        TestSigner {
            key: SigningKey::from_bytes(&seed),
        }
    }

    /// The public key, as `update_public_key()` returns it.
    pub fn public_key(&self) -> [u8; 32] {
        self.key.verifying_key().to_bytes()
    }

    /// The public key as 64 lowercase hex characters: the content of `<exe>.test-update-key`.
    pub fn public_key_hex(&self) -> String {
        self.public_key()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// The content of `SHA256SUMS.sig` for `version` and these `SHA256SUMS` bytes:
    /// standard base64 of the signature over `signing_message(version, sums)`, then `\n`.
    pub fn sig_file(&self, version: &Version, sums: &[u8]) -> String {
        let signature = self.key.sign(&signing_message(version, sums));
        format!("{}\n", BASE64.encode(signature.to_bytes()))
    }
}
