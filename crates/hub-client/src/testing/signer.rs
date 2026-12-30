use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use ed25519_dalek::{Signer, SigningKey};

use crate::release::signing_message;
use crate::version::Version;

pub struct TestSigner {
    key: SigningKey,
}

impl TestSigner {
    pub fn from_seed(seed: [u8; 32]) -> TestSigner {
        TestSigner {
            key: SigningKey::from_bytes(&seed),
        }
    }

    pub fn public_key(&self) -> [u8; 32] {
        self.key.verifying_key().to_bytes()
    }

    pub fn public_key_hex(&self) -> String {
        self.public_key()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    pub fn sig_file(&self, version: &Version, sums: &[u8]) -> String {
        let signature = self.key.sign(&signing_message(version, sums));
        format!("{}\n", BASE64.encode(signature.to_bytes()))
    }
}
