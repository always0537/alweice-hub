//! ECDH comes from `p256`: ring cannot import a fixed private key.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use p256::elliptic_curve::sec1::ToSec1Point;
use p256::{PublicKey, SecretKey};
use ring::aead::{AES_128_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};

use super::crypto::{HEADER_FIXED_LEN, PUBLIC_KEY_LEN, derive};

pub struct TestBrowser {
    secret: SecretKey,
    auth: [u8; 16],
}

impl Default for TestBrowser {
    fn default() -> Self {
        Self::new()
    }
}

impl TestBrowser {
    pub fn new() -> TestBrowser {
        let rng = SystemRandom::new();
        let mut auth = [0; 16];
        rng.fill(&mut auth).expect("random bytes");
        loop {
            let mut private = [0; 32];
            rng.fill(&mut private).expect("random bytes");
            // Zero or a value above the curve order is not a key; another try finds one.
            if let Some(browser) = TestBrowser::from_private(&private, auth) {
                return browser;
            }
        }
    }

    pub fn from_private(private: &[u8; 32], auth: [u8; 16]) -> Option<TestBrowser> {
        let secret = SecretKey::from_slice(private).ok()?;
        Some(TestBrowser { secret, auth })
    }

    pub fn p256dh(&self) -> [u8; 65] {
        let point = self.secret.public_key().to_sec1_point(false);
        let mut out = [0; 65];
        out.copy_from_slice(point.as_bytes());
        out
    }

    pub fn auth(&self) -> [u8; 16] {
        self.auth
    }

    pub fn p256dh_b64(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.p256dh())
    }

    pub fn auth_b64(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.auth)
    }

    pub fn decrypt(&self, body: &[u8]) -> Result<Vec<u8>, String> {
        if body.len() < HEADER_FIXED_LEN {
            return Err(format!(
                "the body is {} bytes, shorter than a header",
                body.len()
            ));
        }
        let mut salt = [0; 16];
        salt.copy_from_slice(&body[..16]);
        let rs = u32::from_be_bytes([body[16], body[17], body[18], body[19]]);
        let idlen = usize::from(body[20]);
        if idlen != PUBLIC_KEY_LEN {
            return Err(format!("the key id is {idlen} bytes, not {PUBLIC_KEY_LEN}"));
        }
        let Some(as_public) = body.get(HEADER_FIXED_LEN..HEADER_FIXED_LEN + idlen) else {
            return Err("the body ends inside the key id".into());
        };
        let record = &body[HEADER_FIXED_LEN + idlen..];
        if record.len() > rs as usize {
            return Err(format!(
                "the record is {} bytes, over the record size {rs}",
                record.len()
            ));
        }
        if record.len() < AES_128_GCM.tag_len() + 1 {
            return Err(format!("the record is {} bytes, too short", record.len()));
        }
        let sender = PublicKey::from_sec1_bytes(as_public)
            .map_err(|_| "the key id is not a P-256 point".to_string())?;
        let shared =
            p256::ecdh::diffie_hellman(self.secret.to_nonzero_scalar(), sender.as_affine());
        let keys = derive(
            shared.raw_secret_bytes().as_slice(),
            &self.auth,
            &self.p256dh(),
            as_public,
            &salt,
        );
        let key = UnboundKey::new(&AES_128_GCM, &keys.cek)
            .map_err(|_| "the content key is not usable".to_string())?;
        let mut plain = record.to_vec();
        let opened = LessSafeKey::new(key)
            .open_in_place(
                Nonce::assume_unique_for_key(keys.nonce),
                Aad::empty(),
                &mut plain,
            )
            .map_err(|_| "AES-GCM could not open the record".to_string())?;
        // The padding: the delimiter (0x02 for the last record) and any zeros after it.
        let end = opened
            .iter()
            .rposition(|&b| b != 0)
            .ok_or_else(|| "the record has no delimiter".to_string())?;
        if opened[end] != 0x02 {
            return Err(format!(
                "the delimiter is {:#04x}, not 0x02 (the last record)",
                opened[end]
            ));
        }
        Ok(opened[..end].to_vec())
    }
}
