use std::collections::HashSet;
use std::sync::Arc;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{Signature, VerifyingKey};
use tempfile::TempDir;

use super::crypto::{self, EncryptError, MAX_PAYLOAD, RECORD_SIZE};
use super::testing::TestBrowser;
use super::vapid::{SUBJECT, TOKEN_LIFETIME, audience};
use super::{NewSubscription, Push, SaveError, Subscription, check_endpoint};
use crate::clock::{Clock, ManualClock};
use crate::log::Log;
use crate::server::Db;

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

// ---- Subscriptions ----

const FCM: &str = "https://fcm.googleapis.com/fcm/send/one";
const FCM_2: &str = "https://fcm.googleapis.com/fcm/send/two";
const WNS: &str = "https://wns2-by3p.notify.windows.com/w/?token=abc";

/// A subscription with a test browser's keys.
fn new_sub(endpoint: &str, browser: &TestBrowser) -> NewSubscription {
    NewSubscription {
        endpoint: endpoint.to_string(),
        p256dh: browser.p256dh().to_vec(),
        auth: browser.auth().to_vec(),
    }
}

/// A stored subscription row: endpoint, p256dh, auth, id_hash, gone.
type Row = (String, Vec<u8>, Vec<u8>, String, i64);

impl Fixture {
    /// A sign-in that ends at `expires_at`, named `name`.
    async fn sign_in(&self, id_hash: &str, expires_at: i64, name: Option<&str>) {
        let (id_hash, name) = (id_hash.to_string(), name.map(str::to_string));
        self.db
            .call(move |conn| {
                conn.execute(
                    "INSERT INTO login_sessions (id_hash, expires_at, extended_at, device_id, name)
                     VALUES (?1, ?2, 0, lower(hex(randomblob(16))), ?3)",
                    rusqlite::params![id_hash, expires_at, name],
                )
            })
            .await
            .unwrap();
    }

    /// A subscription row written straight into the database.
    async fn insert(&self, endpoint: &str, id_hash: &str, gone: bool) -> TestBrowser {
        let browser = TestBrowser::new();
        let row = (
            endpoint.to_string(),
            browser.p256dh().to_vec(),
            browser.auth().to_vec(),
            id_hash.to_string(),
            i64::from(gone),
        );
        self.db
            .call(move |conn| {
                conn.execute(
                    "INSERT INTO push_subscriptions (endpoint, p256dh, auth, id_hash, gone)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    rusqlite::params![row.0, row.1, row.2, row.3, row.4],
                )
            })
            .await
            .unwrap();
        browser
    }

    async fn rows(&self) -> Vec<Row> {
        self.db
            .call(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT endpoint, p256dh, auth, id_hash, gone FROM push_subscriptions
                     ORDER BY endpoint",
                )?;
                stmt.query_map([], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })?
                .collect()
            })
            .await
            .unwrap()
    }
}

fn row(endpoint: &str, browser: &TestBrowser, id_hash: &str, gone: i64) -> Row {
    (
        endpoint.to_string(),
        browser.p256dh().to_vec(),
        browser.auth().to_vec(),
        id_hash.to_string(),
        gone,
    )
}

#[tokio::test]
async fn saves_a_subscription() {
    let f = fixture();
    let browser = TestBrowser::new();
    f.push.save("a", new_sub(FCM, &browser)).await.unwrap();
    assert_eq!(f.rows().await, vec![row(FCM, &browser, "a", 0)]);
}

#[tokio::test]
async fn rebinds_an_endpoint() {
    let f = fixture();
    let first = TestBrowser::new();
    f.push.save("a", new_sub(FCM, &first)).await.unwrap();
    let second = TestBrowser::new();
    f.push.save("b", new_sub(FCM, &second)).await.unwrap();
    assert_eq!(f.rows().await, vec![row(FCM, &second, "b", 0)]);
}

#[tokio::test]
async fn one_subscription_per_sign_in() {
    let f = fixture();
    let browser = TestBrowser::new();
    f.push.save("a", new_sub(FCM, &browser)).await.unwrap();
    f.push.save("b", new_sub(WNS, &browser)).await.unwrap();
    f.push.save("a", new_sub(FCM_2, &browser)).await.unwrap();
    assert_eq!(
        f.rows().await,
        vec![row(FCM_2, &browser, "a", 0), row(WNS, &browser, "b", 0)]
    );
}

#[tokio::test]
async fn refuses_what_is_not_a_subscription() {
    let f = fixture();
    let browser = TestBrowser::new();
    let kept = f.insert(FCM, "a", false).await;
    let before = vec![row(FCM, &kept, "a", 0)];
    let long = format!("https://fcm.googleapis.com/{}", "x".repeat(2048));
    let mut cases: Vec<NewSubscription> = ["ftp://x", "not a url", "", "https://", long.as_str()]
        .iter()
        .map(|endpoint| new_sub(endpoint, &browser))
        .collect();
    let mut short_key = new_sub(FCM_2, &browser);
    short_key.p256dh.pop();
    let mut compressed = new_sub(FCM_2, &browser);
    compressed.p256dh[0] = 0x02;
    let mut short_auth = new_sub(FCM_2, &browser);
    short_auth.auth.pop();
    let mut long_auth = new_sub(FCM_2, &browser);
    long_auth.auth.push(0);
    let mut no_key = new_sub(FCM_2, &browser);
    no_key.p256dh.clear();
    cases.extend([short_key, compressed, short_auth, long_auth, no_key]);
    for sub in cases {
        let endpoint = sub.endpoint.chars().take(40).collect::<String>();
        assert_eq!(
            f.push.save("b", sub).await,
            Err(SaveError::Invalid),
            "{endpoint}"
        );
    }
    assert_eq!(f.rows().await, before);

    // 2048 characters is the most taken.
    let most = format!("https://fcm.googleapis.com/{}", "x".repeat(2048 - 27));
    assert_eq!(most.chars().count(), 2048);
    f.push.save("b", new_sub(&most, &browser)).await.unwrap();
}

#[test]
fn production_refuses_http() {
    assert_eq!(
        check_endpoint("http://127.0.0.1:1/x", false),
        Err(SaveError::Invalid)
    );
    assert_eq!(
        check_endpoint("http://fcm.googleapis.com/x", false),
        Err(SaveError::Invalid)
    );
    assert_eq!(check_endpoint("http://127.0.0.1:1/x", true), Ok(()));
    assert_eq!(
        check_endpoint("https://fcm.googleapis.com/x", false),
        Ok(())
    );
    assert_eq!(
        check_endpoint("ftp://127.0.0.1/x", true),
        Err(SaveError::Invalid)
    );
}

#[tokio::test]
async fn allows_the_four_push_services() {
    let f = fixture();
    for (i, host) in [
        "fcm.googleapis.com",
        "FCM.GoogleApis.com",
        "wns2-by3p.notify.windows.com",
        "web.push.apple.com",
        "updates.push.services.mozilla.com",
    ]
    .iter()
    .enumerate()
    {
        let endpoint = format!("https://{host}/push/{i}");
        assert_eq!(check_endpoint(&endpoint, false), Ok(()), "{endpoint}");
        f.push
            .save(&format!("s{i}"), new_sub(&endpoint, &TestBrowser::new()))
            .await
            .unwrap();
    }
    assert_eq!(f.rows().await.len(), 5);
}

#[tokio::test]
async fn refuses_other_hosts() {
    let f = fixture();
    for host in [
        "evil.example",
        "fcm.googleapis.com.evil.example",
        "notfcm.googleapis.com",
        "googleapis.com",
        "windows.com",
        "192.168.1.1",
    ] {
        let endpoint = format!("https://{host}/push/1");
        assert_eq!(
            check_endpoint(&endpoint, false),
            Err(SaveError::UnknownService),
            "{endpoint}"
        );
        assert_eq!(
            f.push
                .save("a", new_sub(&endpoint, &TestBrowser::new()))
                .await,
            Err(SaveError::UnknownService),
            "{endpoint}"
        );
    }
    assert!(f.rows().await.is_empty());
}

#[test]
fn production_refuses_local_hosts() {
    for endpoint in ["https://127.0.0.1/x", "https://localhost/x"] {
        assert_eq!(
            check_endpoint(endpoint, false),
            Err(SaveError::UnknownService),
            "{endpoint}"
        );
        assert_eq!(check_endpoint(endpoint, true), Ok(()), "{endpoint}");
    }
}

#[tokio::test]
async fn a_gone_endpoint_stays_out() {
    let f = fixture();
    let old = f.insert(FCM, "a", true).await;
    let before = vec![row(FCM, &old, "a", 1)];
    assert_eq!(
        f.push.save("a", new_sub(FCM, &TestBrowser::new())).await,
        Err(SaveError::Gone)
    );
    assert_eq!(
        f.push.save("b", new_sub(FCM, &TestBrowser::new())).await,
        Err(SaveError::Gone)
    );
    assert_eq!(f.rows().await, before);
}

#[tokio::test]
async fn removes_a_sign_ins_subscription() {
    let f = fixture();
    f.insert(FCM, "a", false).await;
    let other = f.insert(WNS, "c", false).await;
    f.push.remove_for("a").await.unwrap();
    f.push.remove_for("b").await.unwrap();
    assert_eq!(f.rows().await, vec![row(WNS, &other, "c", 0)]);
}

#[tokio::test]
async fn lists_sign_ins_with_a_subscription() {
    let f = fixture();
    f.insert(FCM, "a", false).await;
    f.insert(WNS, "b", true).await;
    assert_eq!(
        f.push.with_subscription().await.unwrap(),
        HashSet::from(["a".to_string()])
    );
}

#[tokio::test]
async fn live_keeps_only_signed_in_devices() {
    let f = fixture();
    let now = f.clock.now();
    f.sign_in("a", now + 1, Some("Chrome on Windows")).await;
    f.sign_in("b", now + 1, Some("Edge on Windows")).await;
    f.sign_in("d", now, Some("Safari on iPhone")).await;
    let a = f.insert("https://fcm.googleapis.com/a", "a", false).await;
    let b = f.insert("https://fcm.googleapis.com/b", "b", true).await;
    f.insert("https://fcm.googleapis.com/c", "c", false).await;
    f.insert("https://fcm.googleapis.com/d", "d", false).await;
    assert_eq!(
        f.push.live().await.unwrap(),
        vec![Subscription {
            endpoint: "https://fcm.googleapis.com/a".into(),
            p256dh: a.p256dh(),
            auth: a.auth(),
            id_hash: "a".into(),
            device_name: "Chrome on Windows".into(),
        }]
    );
    assert_eq!(
        f.rows().await,
        vec![
            row("https://fcm.googleapis.com/a", &a, "a", 0),
            row("https://fcm.googleapis.com/b", &b, "b", 1),
        ]
    );
}

#[tokio::test]
async fn unnamed_device() {
    let f = fixture();
    f.sign_in("a", f.clock.now() + 60, None).await;
    f.insert(FCM, "a", false).await;
    assert_eq!(
        f.push.live().await.unwrap()[0].device_name,
        "Unknown device"
    );
    assert_eq!(
        f.push.for_sign_in("a").await.unwrap().unwrap().device_name,
        "Unknown device"
    );
}

#[tokio::test]
async fn finds_a_sign_ins_subscription() {
    let f = fixture();
    f.sign_in("a", f.clock.now() + 60, Some("Chrome on Windows"))
        .await;
    let a = f.insert(FCM, "a", false).await;
    f.insert(WNS, "b", true).await;
    assert_eq!(
        f.push.for_sign_in("a").await.unwrap(),
        Some(Subscription {
            endpoint: FCM.into(),
            p256dh: a.p256dh(),
            auth: a.auth(),
            id_hash: "a".into(),
            device_name: "Chrome on Windows".into(),
        })
    );
    assert_eq!(f.push.for_sign_in("b").await.unwrap(), None);
    assert_eq!(f.push.for_sign_in("c").await.unwrap(), None);
}
