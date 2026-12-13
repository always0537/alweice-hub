use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use super::crypto::{self, EncryptError, MAX_PAYLOAD, RECORD_SIZE};
use super::testing::TestBrowser;

/// A base64url value as RFC 8291 prints it: wrapped, with whitespace that is not part of it.
fn b64(text: &str) -> Vec<u8> {
    let text: String = text.split_whitespace().collect();
    URL_SAFE_NO_PAD.decode(text).unwrap()
}

fn array<const N: usize>(bytes: &[u8]) -> [u8; N] {
    bytes.try_into().unwrap()
}

// RFC 8291 Appendix A and section 5, copied from the RFC text
// (https://www.rfc-editor.org/rfc/rfc8291.txt).
const PLAINTEXT: &str = "V2hlbiBJIGdyb3cgdXAsIEkgd2FudCB0byBiZSBhIHdhdGVybWVsb24";
const AS_PUBLIC: &str = "BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIg
      Dll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8";
const UA_PUBLIC: &str = "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-
      JvLexhqUzORcx aOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
const UA_PRIVATE: &str = "q1dXpw3UpT5VOmu_cf_v6ih07Aems3njxI-JWgLcM94";
const SALT: &str = "DGv6ra1nlYgDCS1FRnbzlw";
const AUTH_SECRET: &str = "BTBZMqHH6r4Tts7J_aSIgg";
const ECDH_SECRET: &str = "kyrL1jIIOHEzg3sM2ZWRHDRB62YACZhhSlknJ672kSs";
const PRK_KEY: &str = "Snr3JMxaHVDXHWJn5wdC52WjpCtd2EIEGBykDcZW32k";
const KEY_INFO: &str = "V2ViUHVzaDogaW5mbwAEJXGyvs3942BVG
      q8e0PTNNmwR zr5VX4m8t7GGpTM5FzFo7OLr4BhZe9MEebhuPI-OztV3
      ylkYfpJGmQ22ggCLDgT-M_SrDepxkU21WCP3O1SUj0Ew
      bZIHMtu5pZpTKGSCIA5Zent7wmC6HCJ5mFgJkuk5cwAv MBKiiujwa7t45ewP";
const IKM: &str = "S4lYMb_L0FxCeq0WhDx813KgSYqU26kOyzWUdsXYyrg";
const PRK: &str = "09_eUZGrsvxChDCGRCdkLiDXrReGOEVeSCdCcPBSJSc";
const CEK_INFO: &str = "Q29udGVudC1FbmNvZGluZzogYWVzMTI4Z2NtAA";
const CEK: &str = "oIhVW04MRdy2XN9CiKLxTg";
const NONCE_INFO: &str = "Q29udGVudC1FbmNvZGluZzogbm9uY2UA";
const NONCE: &str = "4h_95klXJ5E_qnoN";
const HEADER: &str = "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z 9KsN6nGRTbVYI_c7VJSPQTBtkgcy27ml
   mlMoZIIgDll6e3vCYLocInmYWAmS6Tlz AC8wEqKK6PBru3jl7A8";
const PADDED: &str = "V2hlbiBJIGdyb3cgdXAsIEkgd2FudCB0 byBiZSBhIHdhdGVybWVsb24C";
const CIPHERTEXT: &str = "8pfeW0KbunFT06SuDKoJH9Ql87S1QUrd irN6GcG7sFz1y1sqLgVi1VhjVkHsUoEs
   bI_0LpXMuGvnzQ";
const BODY: &str = "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27ml
   mlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPT
   pK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN";

#[test]
fn rfc8291_appendix_a() {
    let plaintext = b64(PLAINTEXT);
    assert_eq!(plaintext, b"When I grow up, I want to be a watermelon");
    let encrypted = crypto::encrypt_with(
        &b64(ECDH_SECRET),
        &b64(AUTH_SECRET),
        &b64(UA_PUBLIC),
        &b64(AS_PUBLIC),
        &array(&b64(SALT)),
        &plaintext,
        RECORD_SIZE,
    )
    .unwrap();
    let keys = &encrypted.keys;
    assert_eq!(keys.prk_key.to_vec(), b64(PRK_KEY));
    assert_eq!(keys.key_info, b64(KEY_INFO));
    assert_eq!(keys.ikm.to_vec(), b64(IKM));
    assert_eq!(keys.prk.to_vec(), b64(PRK));
    assert_eq!(keys.cek.to_vec(), b64(CEK));
    assert_eq!(keys.nonce.to_vec(), b64(NONCE));
    // The two info strings the RFC lists are the ones `derive` uses.
    assert_eq!(b64(CEK_INFO), b"Content-Encoding: aes128gcm\0");
    assert_eq!(b64(NONCE_INFO), b"Content-Encoding: nonce\0");
    assert_eq!(encrypted.header, b64(HEADER));
    assert_eq!(encrypted.header.len(), 86);
    assert_eq!(b64(PADDED), [plaintext.as_slice(), &[0x02]].concat());
    assert_eq!(encrypted.ciphertext, b64(CIPHERTEXT));
    assert_eq!(encrypted.body, b64(BODY));

    // The test browser, given the RFC's browser keys, opens the RFC's body: its decryption is
    // right, so the round trip below proves the encryption.
    let browser =
        TestBrowser::from_private(&array(&b64(UA_PRIVATE)), array(&b64(AUTH_SECRET))).unwrap();
    assert_eq!(browser.p256dh().to_vec(), b64(UA_PUBLIC));
    assert_eq!(browser.decrypt(&b64(BODY)).unwrap(), plaintext);
}

#[test]
fn round_trips_through_a_browser_key() {
    let browser = TestBrowser::new();
    let payload = br#"{"title":"Alweice Hub","body":"Done"}"#;
    let body = crypto::encrypt(&browser.p256dh(), &browser.auth(), payload).unwrap();
    assert_eq!(browser.decrypt(&body).unwrap(), payload);

    // The header: salt (16), record size 4096, key id length 65, then the sender's public key.
    assert_eq!(&body[16..20], &[0x00, 0x00, 0x10, 0x00]);
    assert_eq!(body[20], 65);
    assert_eq!(body[21], 0x04);
    assert_eq!(body.len(), 21 + 65 + payload.len() + 1 + 16);

    // A new salt and sender key every time.
    let again = crypto::encrypt(&browser.p256dh(), &browser.auth(), payload).unwrap();
    assert_ne!(&again[..16], &body[..16]);
    assert_ne!(&again[21..86], &body[21..86]);

    // Another browser cannot read it.
    assert!(TestBrowser::new().decrypt(&body).is_err());
}

#[test]
fn a_broken_body_is_an_error() {
    let browser = TestBrowser::new();
    let body = crypto::encrypt(&browser.p256dh(), &browser.auth(), b"hello").unwrap();
    assert!(browser.decrypt(&[]).is_err());
    assert!(browser.decrypt(&body[..40]).is_err());
    let mut changed = body.clone();
    *changed.last_mut().unwrap() ^= 1;
    assert!(browser.decrypt(&changed).is_err());
    let mut wrong_idlen = body.clone();
    wrong_idlen[20] = 64;
    assert!(browser.decrypt(&wrong_idlen).is_err());
}

#[test]
fn test_browser_keys() {
    let browser = TestBrowser::new();
    let p256dh = browser.p256dh();
    assert_eq!(p256dh[0], 0x04);
    assert_eq!(
        URL_SAFE_NO_PAD.decode(browser.p256dh_b64()).unwrap(),
        p256dh
    );
    assert_eq!(
        URL_SAFE_NO_PAD.decode(browser.auth_b64()).unwrap(),
        browser.auth()
    );
    assert_ne!(TestBrowser::new().p256dh(), p256dh);
    assert!(TestBrowser::from_private(&[0; 32], [0; 16]).is_none());
}

#[test]
fn payload_limit() {
    let browser = TestBrowser::new();
    let most = vec![b'a'; MAX_PAYLOAD];
    assert_eq!(MAX_PAYLOAD, 3000);
    let body = crypto::encrypt(&browser.p256dh(), &browser.auth(), &most).unwrap();
    assert_eq!(browser.decrypt(&body).unwrap(), most);
    let over = vec![b'a'; MAX_PAYLOAD + 1];
    assert_eq!(
        crypto::encrypt(&browser.p256dh(), &browser.auth(), &over),
        Err(EncryptError::TooLarge)
    );
}

#[test]
fn a_browser_key_off_the_curve_is_refused() {
    let mut key = TestBrowser::new().p256dh();
    key[64] ^= 1;
    assert!(matches!(
        crypto::encrypt(&key, &[0; 16], b"x"),
        Err(EncryptError::Failed(_))
    ));
}

// ---- The push core and its VAPID key ----

use std::sync::Arc;

use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{Signature, VerifyingKey};
use tempfile::TempDir;

use super::Push;
use super::vapid::{SUBJECT, TOKEN_LIFETIME, audience};
use crate::clock::{Clock, ManualClock};
use crate::log::Log;
use crate::server::Db;

/// A push core on a new data folder, at unix time 1_700_000_000.
struct Fixture {
    dir: TempDir,
    db: Db,
    clock: Arc<ManualClock>,
    push: Push,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::new(crate::store::open(dir.path()).unwrap());
    let clock = Arc::new(ManualClock::new(1_700_000_000));
    let push = Push::new(db.clone(), Log::new(dir.path()), clock.clone());
    Fixture {
        dir,
        db,
        clock,
        push,
    }
}

impl Fixture {
    async fn count(&self, sql: &'static str) -> i64 {
        self.db
            .call(move |conn| conn.query_row(sql, [], |r| r.get(0)))
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn public_key_is_made_once() {
    let f = fixture();
    assert_eq!(f.count("SELECT count(*) FROM push_vapid").await, 0);
    let key = f.push.public_key().await.unwrap();
    assert_eq!(key.len(), 87);
    assert!(!key.contains('='));
    let bytes = URL_SAFE_NO_PAD.decode(&key).unwrap();
    assert_eq!(bytes.len(), 65);
    assert_eq!(bytes[0], 0x04);
    assert_eq!(f.count("SELECT count(*) FROM push_vapid").await, 1);
    assert_eq!(f.push.public_key().await.unwrap(), key);
    assert_eq!(f.count("SELECT count(*) FROM push_vapid").await, 1);

    // Another core on the same folder (a restart) has the same key.
    let again = Push::new(f.db.clone(), Log::new(f.dir.path()), f.clock.clone());
    assert_eq!(again.public_key().await.unwrap(), key);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_first_keys_agree() {
    for _ in 0..10 {
        let f = fixture();
        let (a, b) = tokio::join!(f.push.public_key(), f.push.public_key());
        assert_eq!(a.unwrap(), b.unwrap());
        assert_eq!(f.count("SELECT count(*) FROM push_vapid").await, 1);
    }
}

/// The parts of a VAPID `Authorization` header: the token's header, claims, the signed text
/// and the signature, and `k`.
fn parse_authorization(
    value: &str,
) -> (
    serde_json::Value,
    serde_json::Value,
    String,
    Vec<u8>,
    String,
) {
    let rest = value.strip_prefix("vapid t=").unwrap();
    let (token, k) = rest.split_once(", k=").unwrap();
    let parts: Vec<&str> = token.split('.').collect();
    assert_eq!(parts.len(), 3, "{token}");
    let header = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[0]).unwrap()).unwrap();
    let claims = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1]).unwrap()).unwrap();
    let signature = URL_SAFE_NO_PAD.decode(parts[2]).unwrap();
    (
        header,
        claims,
        format!("{}.{}", parts[0], parts[1]),
        signature,
        k.to_string(),
    )
}

#[tokio::test]
async fn vapid_token_checks_out() {
    let f = fixture();
    let public_key = f.push.public_key().await.unwrap();
    let key = f.push.key().await.unwrap();
    let now = f.clock.now();
    let value = key
        .authorization("https://fcm.googleapis.com/fcm/send/abc", now)
        .unwrap();
    let (header, claims, signed, signature, k) = parse_authorization(&value);
    assert_eq!(header, serde_json::json!({"typ": "JWT", "alg": "ES256"}));
    assert_eq!(
        claims,
        serde_json::json!({
            "aud": "https://fcm.googleapis.com",
            "exp": now + 43200,
            "sub": "https://github.com/always0537/alweice-hub",
        })
    );
    assert_eq!(TOKEN_LIFETIME, 43200);
    assert_eq!(SUBJECT, "https://github.com/always0537/alweice-hub");
    assert_eq!(k, public_key);
    let verifying =
        VerifyingKey::from_sec1_bytes(&URL_SAFE_NO_PAD.decode(&public_key).unwrap()).unwrap();
    let signature = Signature::from_slice(&signature).unwrap();
    verifying.verify(signed.as_bytes(), &signature).unwrap();
    // Another text does not pass with that signature.
    assert!(verifying.verify(b"something else", &signature).is_err());

    // The clock moves: so does `exp`.
    f.clock.advance(100);
    let later = key
        .authorization("https://fcm.googleapis.com/fcm/send/abc", f.clock.now())
        .unwrap();
    assert_eq!(parse_authorization(&later).1["exp"], now + 100 + 43200);

    // A port written in the endpoint is part of `aud`.
    let local = key.authorization("http://127.0.0.1:4567/p/1", now).unwrap();
    assert_eq!(
        parse_authorization(&local).1["aud"],
        "http://127.0.0.1:4567"
    );
}

#[test]
fn audience_is_the_origin() {
    assert_eq!(
        audience("https://fcm.googleapis.com/fcm/send/abc").as_deref(),
        Some("https://fcm.googleapis.com")
    );
    assert_eq!(
        audience("https://web.push.apple.com:443/x").as_deref(),
        Some("https://web.push.apple.com:443")
    );
    assert_eq!(
        audience("http://127.0.0.1:4567/p/1").as_deref(),
        Some("http://127.0.0.1:4567")
    );
    assert_eq!(audience("not a url"), None);
    assert_eq!(audience("/only/a/path"), None);
}
