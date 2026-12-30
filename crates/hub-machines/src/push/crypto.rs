//! ring cannot import a fixed ECDH private key, so [`encrypt_with`] takes the shared secret:
//! the RFC 8291 Appendix A test needs that.

use ring::aead::{AES_128_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::agreement::{ECDH_P256, EphemeralPrivateKey, UnparsedPublicKey, agree_ephemeral};
use ring::hkdf;
use ring::hmac;
use ring::rand::{SecureRandom, SystemRandom};

pub(crate) const RECORD_SIZE: u32 = 4096;
/// Push services mostly take 4 KB bodies.
pub(crate) const MAX_PAYLOAD: usize = 3000;
#[cfg_attr(not(any(test, feature = "test-hooks")), allow(dead_code))]
pub(crate) const PUBLIC_KEY_LEN: usize = 65;
pub(crate) const HEADER_FIXED_LEN: usize = 21;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum EncryptError {
    TooLarge,
    Failed(&'static str),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Keys {
    pub prk_key: [u8; 32],
    pub key_info: Vec<u8>,
    pub ikm: [u8; 32],
    pub prk: [u8; 32],
    pub cek: [u8; 16],
    pub nonce: [u8; 12],
}

#[derive(Debug)]
pub(crate) struct Encrypted {
    #[cfg_attr(not(test), allow(dead_code))]
    pub keys: Keys,
    #[cfg_attr(not(test), allow(dead_code))]
    pub header: Vec<u8>,
    #[cfg_attr(not(test), allow(dead_code))]
    pub ciphertext: Vec<u8>,
    pub body: Vec<u8>,
}

struct Len(usize);

impl hkdf::KeyType for Len {
    fn len(&self) -> usize {
        self.0
    }
}

pub(crate) fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let tag = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), data);
    let mut out = [0; 32];
    out.copy_from_slice(tag.as_ref());
    out
}

pub(crate) fn hkdf_expand<const N: usize>(prk: &[u8; 32], info: &[u8]) -> [u8; N] {
    let mut out = [0; N];
    hkdf::Prk::new_less_safe(hkdf::HKDF_SHA256, prk)
        .expand(&[info], Len(N))
        .and_then(|okm| okm.fill(&mut out))
        .expect("HKDF-SHA-256 gives up to 255 * 32 bytes");
    out
}

/// RFC 8291 section 3.4.
pub(crate) fn derive(
    ecdh_secret: &[u8],
    auth_secret: &[u8],
    ua_public: &[u8],
    as_public: &[u8],
    salt: &[u8],
) -> Keys {
    let prk_key = hmac_sha256(auth_secret, ecdh_secret);
    let mut key_info = b"WebPush: info\0".to_vec();
    key_info.extend_from_slice(ua_public);
    key_info.extend_from_slice(as_public);
    let ikm = hkdf_expand::<32>(&prk_key, &key_info);
    let prk = hmac_sha256(salt, &ikm);
    let cek = hkdf_expand::<16>(&prk, b"Content-Encoding: aes128gcm\0");
    let nonce = hkdf_expand::<12>(&prk, b"Content-Encoding: nonce\0");
    Keys {
        prk_key,
        key_info,
        ikm,
        prk,
        cek,
        nonce,
    }
}

pub(crate) fn header(salt: &[u8; 16], rs: u32, as_public: &[u8]) -> Vec<u8> {
    let mut header = Vec::with_capacity(HEADER_FIXED_LEN + as_public.len());
    header.extend_from_slice(salt);
    header.extend_from_slice(&rs.to_be_bytes());
    header.push(as_public.len() as u8);
    header.extend_from_slice(as_public);
    header
}

/// `0x02` is the delimiter of the last record.
pub(crate) fn encrypt_with(
    ecdh_secret: &[u8],
    auth_secret: &[u8],
    ua_public: &[u8],
    as_public: &[u8],
    salt: &[u8; 16],
    payload: &[u8],
    rs: u32,
) -> Result<Encrypted, EncryptError> {
    let keys = derive(ecdh_secret, auth_secret, ua_public, as_public, salt);
    let key = UnboundKey::new(&AES_128_GCM, &keys.cek)
        .map_err(|_| EncryptError::Failed("the content key is not usable"))?;
    let mut ciphertext = Vec::with_capacity(payload.len() + 1 + AES_128_GCM.tag_len());
    ciphertext.extend_from_slice(payload);
    ciphertext.push(0x02);
    LessSafeKey::new(key)
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(keys.nonce),
            Aad::empty(),
            &mut ciphertext,
        )
        .map_err(|_| EncryptError::Failed("AES-GCM failed"))?;
    let header = header(salt, rs, as_public);
    let mut body = header.clone();
    body.extend_from_slice(&ciphertext);
    Ok(Encrypted {
        keys,
        header,
        ciphertext,
        body,
    })
}

pub(crate) fn encrypt(
    ua_public: &[u8; 65],
    auth: &[u8; 16],
    payload: &[u8],
) -> Result<Vec<u8>, EncryptError> {
    if payload.len() > MAX_PAYLOAD {
        return Err(EncryptError::TooLarge);
    }
    let rng = SystemRandom::new();
    let as_private = EphemeralPrivateKey::generate(&ECDH_P256, &rng)
        .map_err(|_| EncryptError::Failed("no sender key"))?;
    let as_public = as_private
        .compute_public_key()
        .map_err(|_| EncryptError::Failed("no sender public key"))?;
    let mut salt = [0; 16];
    rng.fill(&mut salt)
        .map_err(|_| EncryptError::Failed("no salt"))?;
    let ecdh_secret = agree_ephemeral(
        as_private,
        &UnparsedPublicKey::new(&ECDH_P256, ua_public),
        |secret| secret.to_vec(),
    )
    .map_err(|_| EncryptError::Failed("the browser key is not a P-256 point"))?;
    let encrypted = encrypt_with(
        &ecdh_secret,
        auth,
        ua_public,
        as_public.as_ref(),
        &salt,
        payload,
        RECORD_SIZE,
    )?;
    Ok(encrypted.body)
}
