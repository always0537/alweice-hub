use std::collections::HashSet;
use std::sync::Arc;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hub_base::Db;
use hub_base::clock::{Clock, ManualClock};
use hub_base::log::Log;
use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{Signature, VerifyingKey};
use serde_json::json;
use sha2::{Digest, Sha256};
use tempfile::TempDir;

use super::crypto::{self, EncryptError, MAX_PAYLOAD, RECORD_SIZE};
use super::testing::TestBrowser;
use super::vapid::{SUBJECT, TOKEN_LIFETIME, audience};
use super::{NewSubscription, Push, SaveError, Subscription, check_endpoint, payload};
use crate::push::NoticeKind;
use crate::self_update::UpdateResult;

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
    assert_eq!(b64(CEK_INFO), b"Content-Encoding: aes128gcm\0");
    assert_eq!(b64(NONCE_INFO), b"Content-Encoding: nonce\0");
    assert_eq!(encrypted.header, b64(HEADER));
    assert_eq!(encrypted.header.len(), 86);
    assert_eq!(b64(PADDED), [plaintext.as_slice(), &[0x02]].concat());
    assert_eq!(encrypted.ciphertext, b64(CIPHERTEXT));
    assert_eq!(encrypted.body, b64(BODY));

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

    assert_eq!(&body[16..20], &[0x00, 0x00, 0x10, 0x00]);
    assert_eq!(body[20], 65);
    assert_eq!(body[21], 0x04);
    assert_eq!(body.len(), 21 + 65 + payload.len() + 1 + 16);

    let again = crypto::encrypt(&browser.p256dh(), &browser.auth(), payload).unwrap();
    assert_ne!(&again[..16], &body[..16]);
    assert_ne!(&again[21..86], &body[21..86]);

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
    assert!(verifying.verify(b"something else", &signature).is_err());

    f.clock.advance(100);
    let later = key
        .authorization("https://fcm.googleapis.com/fcm/send/abc", f.clock.now())
        .unwrap();
    assert_eq!(parse_authorization(&later).1["exp"], now + 100 + 43200);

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

fn parsed(body: &[u8]) -> serde_json::Value {
    serde_json::from_slice(body).unwrap()
}

fn dev_box() -> Option<payload::Machine<'static>> {
    Some(payload::Machine {
        id: "m1",
        name: "dev-box",
    })
}

#[test]
fn a_remote_notice_names_the_machine() {
    let body = payload::notice(NoticeKind::Done, "S", "T", dev_box(), false);
    assert_eq!(
        parsed(&body),
        json!({"v": 1, "kind": "done", "session": "S", "title": "T",
               "machine": {"id": "m1", "name": "dev-box"}})
    );
    let body = payload::notice(NoticeKind::NeedsYou, "S", "", dev_box(), false);
    assert_eq!(
        parsed(&body),
        json!({"v": 1, "kind": "needs_you", "session": "S", "title": "",
               "machine": {"id": "m1", "name": "dev-box"}})
    );
}

#[test]
fn a_local_notice_has_no_machine() {
    let body = payload::notice(NoticeKind::Failed, "S", "T", None, false);
    assert_eq!(
        parsed(&body),
        json!({"v": 1, "kind": "failed", "session": "S", "title": "T"})
    );
}

#[test]
fn a_remote_topic_hashes_the_machine_and_the_session() {
    let topic = payload::remote_topic("m1", "S");
    assert_eq!(
        topic,
        URL_SAFE_NO_PAD.encode(&Sha256::digest("m1:S".as_bytes())[..24])
    );
    assert_eq!(topic.len(), 32);
    assert_ne!(topic, payload::remote_topic("m2", "S"));
    assert_eq!(
        payload::topic("S"),
        URL_SAFE_NO_PAD.encode(&Sha256::digest("S".as_bytes())[..24])
    );
}

const FCM: &str = "https://fcm.googleapis.com/fcm/send/one";
const FCM_2: &str = "https://fcm.googleapis.com/fcm/send/two";
const WNS: &str = "https://wns2-by3p.notify.windows.com/w/?token=abc";

fn new_sub(endpoint: &str, browser: &TestBrowser) -> NewSubscription {
    NewSubscription {
        endpoint: endpoint.to_string(),
        p256dh: browser.p256dh().to_vec(),
        auth: browser.auth().to_vec(),
    }
}

type Row = (String, Vec<u8>, Vec<u8>, String, i64);

impl Fixture {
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

    // Endpoints shaped as the push services give them: a colon in the path, a query with
    // percent-escapes.
    for endpoint in [
        "https://fcm.googleapis.com/fcm/send/dQw4w9WgXcQ:APA91bF-xY_z0123456789abcdef",
        "https://wns2-ln2p.notify.windows.com/w/?token=BQYAAABx%2bAbC%2fdEf%3d",
        "https://updates.push.services.mozilla.com/wpush/v2/gAAAAABk-x_Y",
    ] {
        assert_eq!(check_endpoint(endpoint, false), Ok(()), "{endpoint}");
    }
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

#[cfg(feature = "test-hooks")]
mod sending {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::mpsc::{Receiver, channel};
    use std::thread;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::push::SendError;

    #[derive(Debug)]
    struct Request {
        line: String,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    }

    impl Request {
        fn header(&self, name: &str) -> Option<&str> {
            self.headers
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.as_str())
        }
    }

    struct FakeService {
        base: String,
        requests: Receiver<Request>,
    }

    impl FakeService {
        fn start(response: Option<String>) -> FakeService {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let (sent, requests) = channel();
            thread::spawn(move || {
                for stream in listener.incoming() {
                    let Ok(stream) = stream else { return };
                    let request = read_request(&stream);
                    if sent.send(request).is_err() {
                        return;
                    }
                    match &response {
                        Some(response) => {
                            let _ = (&stream).write_all(response.as_bytes());
                        }
                        None => thread::sleep(Duration::from_secs(60)),
                    }
                }
            });
            FakeService { base, requests }
        }

        fn status(status: &str) -> FakeService {
            FakeService::start(Some(format!(
                "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            )))
        }

        fn endpoint(&self, name: &str) -> String {
            format!("{}/push/{name}", self.base)
        }

        fn request(&self) -> Request {
            self.requests.recv_timeout(Duration::from_secs(10)).unwrap()
        }

        fn got_nothing(&self) -> bool {
            self.requests.try_recv().is_err()
        }
    }

    fn read_request(stream: &TcpStream) -> Request {
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let mut headers = Vec::new();
        loop {
            let mut header = String::new();
            reader.read_line(&mut header).unwrap();
            let header = header.trim_end();
            if header.is_empty() {
                break;
            }
            let (name, value) = header.split_once(':').unwrap();
            headers.push((name.trim().to_string(), value.trim().to_string()));
        }
        let length = headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case("content-length"))
            .map_or(0, |(_, v)| v.parse().unwrap());
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        Request {
            line: line.trim_end().to_string(),
            headers,
            body,
        }
    }

    fn sub_for(endpoint: &str) -> (Subscription, TestBrowser) {
        let browser = TestBrowser::new();
        let sub = Subscription {
            endpoint: endpoint.to_string(),
            p256dh: browser.p256dh(),
            auth: browser.auth(),
            id_hash: "a".into(),
            device_name: "Pixel 9".into(),
        };
        (sub, browser)
    }

    impl Fixture {
        fn log(&self) -> String {
            std::fs::read_to_string(self.dir.path().join("logs").join("core.log"))
                .unwrap_or_default()
        }

        async fn saved(&self, endpoint: &str) -> (Subscription, TestBrowser) {
            let (sub, browser) = sub_for(endpoint);
            self.push
                .save("a", new_sub(endpoint, &browser))
                .await
                .unwrap();
            (sub, browser)
        }

        async fn gone(&self, endpoint: &str) -> i64 {
            self.rows()
                .await
                .into_iter()
                .find(|row| row.0 == endpoint)
                .unwrap()
                .4
        }
    }

    fn assert_logged(log: &str, level: &str, path: &str, has: &[&str]) {
        let lines: Vec<&str> = log
            .lines()
            .filter(|line| line.contains(&format!(" {level} ")))
            .collect();
        assert_eq!(lines.len(), 1, "{log}");
        for part in ["Pixel 9", "127.0.0.1"].iter().chain(has) {
            assert!(lines[0].contains(part), "{part} not in {}", lines[0]);
        }
        assert!(!lines[0].contains(path), "{path} in {}", lines[0]);
    }

    #[tokio::test]
    async fn sends_an_encrypted_push() {
        let f = fixture();
        let service = FakeService::status("201 Created");
        let endpoint = service.endpoint("one");
        let (sub, browser) = f.saved(&endpoint).await;
        let payload = br#"{"title":"Done"}"#;
        f.push.send(&sub, payload, Some("session-1")).await.unwrap();

        let request = service.request();
        assert_eq!(request.line, "POST /push/one HTTP/1.1");
        assert_eq!(request.header("Content-Encoding"), Some("aes128gcm"));
        assert_eq!(
            request.header("Content-Type"),
            Some("application/octet-stream")
        );
        assert_eq!(request.header("TTL"), Some("86400"));
        assert_eq!(request.header("Urgency"), Some("high"));
        assert_eq!(request.header("Topic"), Some("session-1"));
        let key = f.push.public_key().await.unwrap();
        let authorization = request.header("Authorization").unwrap();
        let (_, claims, _, _, k) = parse_authorization(authorization);
        assert_eq!(k, key);
        assert_eq!(claims["aud"], service.base);
        assert_eq!(claims["exp"], f.clock.now() + 43200);
        assert_eq!(browser.decrypt(&request.body).unwrap(), payload);
        assert_eq!(f.log(), "");
    }

    #[tokio::test]
    async fn no_topic_header() {
        let f = fixture();
        let service = FakeService::status("201 Created");
        let (sub, _) = f.saved(&service.endpoint("one")).await;
        f.push.send(&sub, b"x", None).await.unwrap();
        assert_eq!(service.request().header("Topic"), None);
    }

    #[tokio::test]
    async fn any_2xx_is_ok() {
        for status in ["200 OK", "202 Accepted"] {
            let f = fixture();
            let service = FakeService::status(status);
            let (sub, _) = f.saved(&service.endpoint("one")).await;
            assert_eq!(f.push.send(&sub, b"x", None).await, Ok(()), "{status}");
            assert_eq!(f.log(), "");
        }
    }

    #[tokio::test]
    async fn gone_marks_the_subscription() {
        for (status, code) in [("404 Not Found", "404"), ("410 Gone", "410")] {
            let f = fixture();
            let service = FakeService::status(status);
            let endpoint = service.endpoint("secret-path");
            let (sub, _) = f.saved(&endpoint).await;
            assert_eq!(
                f.push.send(&sub, b"x", None).await,
                Err(SendError::Gone),
                "{status}"
            );
            assert_eq!(f.gone(&endpoint).await, 1);
            assert_logged(&f.log(), "INFO", "secret-path", &[code]);
            assert!(!f.log().contains(" ERROR "));
            assert!(f.push.live().await.unwrap().is_empty());
            assert_eq!(f.push.for_sign_in("a").await.unwrap(), None);
        }
    }

    #[tokio::test]
    async fn other_answers_fail_and_are_logged() {
        for (status, code) in [
            ("500 Internal Server Error", "500"),
            ("429 Too Many Requests", "429"),
            ("400 Bad Request", "400"),
        ] {
            let f = fixture();
            let service = FakeService::status(status);
            let endpoint = service.endpoint("secret-path");
            let (sub, _) = f.saved(&endpoint).await;
            assert_eq!(
                f.push.send(&sub, b"x", None).await,
                Err(SendError::Failed(code.to_string())),
                "{status}"
            );
            assert_eq!(f.gone(&endpoint).await, 0);
            assert_logged(&f.log(), "ERROR", "secret-path", &[code]);
        }

        let f = fixture();
        let elsewhere = FakeService::status("201 Created");
        let service = FakeService::start(Some(format!(
            "HTTP/1.1 301 Moved Permanently\r\nLocation: {}\r\nContent-Length: 0\r\n\
             Connection: close\r\n\r\n",
            elsewhere.endpoint("moved")
        )));
        let endpoint = service.endpoint("secret-path");
        let (sub, _) = f.saved(&endpoint).await;
        assert_eq!(
            f.push.send(&sub, b"x", None).await,
            Err(SendError::Failed("301".into()))
        );
        service.request();
        assert!(elsewhere.got_nothing());
        assert_eq!(f.gone(&endpoint).await, 0);
        assert_logged(&f.log(), "ERROR", "secret-path", &["301"]);
    }

    #[tokio::test]
    async fn unreachable_fails() {
        let f = fixture();
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let endpoint = format!("http://127.0.0.1:{port}/push/secret-path");
        let (sub, _) = f.saved(&endpoint).await;
        assert!(matches!(
            f.push.send(&sub, b"x", None).await,
            Err(SendError::Failed(_))
        ));
        assert_eq!(f.gone(&endpoint).await, 0);
        assert_logged(&f.log(), "ERROR", "secret-path", &[]);
    }

    #[tokio::test]
    async fn a_silent_service_times_out() {
        let mut f = fixture();
        f.push = Push::new(f.db.clone(), Log::new(f.dir.path()), f.clock.clone())
            .with_timeouts(Duration::from_millis(300), Duration::from_millis(300));
        let service = FakeService::start(None);
        let (sub, _) = f.saved(&service.endpoint("secret-path")).await;
        let started = Instant::now();
        assert!(matches!(
            f.push.send(&sub, b"x", None).await,
            Err(SendError::Failed(_))
        ));
        let took = started.elapsed();
        assert!(took >= Duration::from_millis(250), "{took:?}");
        assert!(took < Duration::from_secs(5), "{took:?}");
        service.request();
        assert_logged(&f.log(), "ERROR", "secret-path", &[]);
    }

    #[tokio::test]
    async fn too_large_is_not_sent() {
        let f = fixture();
        let service = FakeService::status("201 Created");
        let (sub, _) = f.saved(&service.endpoint("secret-path")).await;
        assert_eq!(
            f.push.send(&sub, &[b'a'; 3001], None).await,
            Err(SendError::Failed("payload too large".into()))
        );
        assert!(service.got_nothing());
        assert_logged(&f.log(), "ERROR", "secret-path", &["payload too large"]);
    }
}

#[test]
fn an_update_notice_is_cut_to_what_fits() {
    let message = "\n\u{1}語".repeat(5000 / 3);
    let name = "\u{1}".repeat(40);
    let machine = Some(("01MB5K3NBAHF2Y2NVK0WDKR9MB", name.as_str()));
    let body = payload::update_notice(machine, &UpdateResult::failed(message.clone())).unwrap();
    assert!(body.len() <= MAX_PAYLOAD, "{}", body.len());
    let first: String = message.chars().take(200).collect();
    assert_eq!(parsed(&body)["message"], first);
}

#[cfg(feature = "test-hooks")]
mod updates {
    use std::time::Duration;

    use super::*;
    use crate::machines::tests::{Harness, harness, m1, row};
    use crate::self_update::{AskedBy, Begin, Progress, Stage};
    use crate::state::tests::state_with;
    use crate::testing::FakeUpdater;
    use crate::testing::push::{Got, PushService, WAIT};

    struct Told {
        h: Harness,
        service: PushService,
        browser: TestBrowser,
    }

    impl Told {
        async fn new() -> Told {
            let h = harness(vec![row("m1", 1)]);
            h.db.call(|conn| {
                conn.execute(
                    "INSERT INTO login_sessions (id_hash, expires_at, extended_at, device_id)
                     VALUES ('a', 1900000000, 0, 'd')",
                    [],
                )
            })
            .await
            .unwrap();
            let (service, browser) = (PushService::start(), TestBrowser::new());
            let subscription = new_sub(&service.endpoint("phone"), &browser);
            h.push.save("a", subscription).await.unwrap();
            Told {
                h,
                service,
                browser,
            }
        }

        async fn next(&self) -> Got {
            let limit = tokio::time::Instant::now() + WAIT;
            loop {
                match self.service.got.try_recv() {
                    Ok(got) => return got,
                    Err(_) if tokio::time::Instant::now() < limit => {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                    Err(e) => panic!("{e}"),
                }
            }
        }

        async fn next_payload(&self) -> serde_json::Value {
            self.next().await.payload(&self.browser)
        }

        fn nothing_more(&self) {
            assert!(self.service.got.try_recv().is_err());
        }
    }

    fn done() -> UpdateResult {
        UpdateResult::Done {
            from: Some("0.21.0".to_string()),
            to: "0.22.0".to_string(),
        }
    }

    fn up_to_date() -> UpdateResult {
        UpdateResult::UpToDate {
            version: "0.22.0".to_string(),
        }
    }

    fn expected(machine: serde_json::Value, end: serde_json::Value) -> serde_json::Value {
        let mut body = json!({"v": 1, "kind": "hub-update", "machine": machine});
        for (key, value) in end.as_object().unwrap() {
            body[key] = value.clone();
        }
        body
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_update_is_told() {
        let told_done = json!({"status": "done", "version": "0.22.0"});
        let told_failed = json!({"status": "failed", "message": "boom"});
        let mut topics = HashSet::new();
        for (by, ended, first) in [
            (AskedBy::Web, done(), Some(&told_done)),
            (
                AskedBy::Web,
                UpdateResult::failed("boom"),
                Some(&told_failed),
            ),
            (AskedBy::Web, up_to_date(), None),
            (AskedBy::Hub, done(), None),
            (AskedBy::Command, UpdateResult::failed("boom"), None),
        ] {
            let t = Told::new().await;
            let updater: Arc<FakeUpdater> = Arc::default();
            let stage = Stage::Ended(ended);
            updater.set_progress(vec![Some(Progress { by, stage })]);
            let state = state_with(&t.h, updater.clone()).await;
            state.follow();
            state.self_update.taken_over().await;
            if let Some(first) = first {
                let got = t.next().await;
                let expected = expected(json!(null), first.clone());
                assert_eq!(got.payload(&t.browser), expected);
                topics.insert(got.header("Topic").unwrap().to_string());
            }

            let without_a_stop = UpdateResult::failed("no network");
            updater.set_results(vec![Some(without_a_stop)]);
            let begun = state.self_update.begin(AskedBy::Web).await;
            assert_eq!(begun, Begin::Started);
            let why = json!({"status": "failed", "message": "no network"});
            assert_eq!(t.next_payload().await, expected(json!(null), why));
            t.nothing_more();
        }
        assert_eq!(topics.len(), 2);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_remote_update_is_told_by_the_hub_that_asked() {
        let machine = json!({"id": "m1", "name": row("m1", 1).name});
        let told_done = json!({"status": "done", "version": "0.22.0"});
        let told_failed = json!({"status": "failed", "message": "boom"});
        for (ended, told) in [
            (done(), Some(told_done)),
            (UpdateResult::failed("boom"), Some(told_failed)),
            (UpdateResult::Canceled, None),
            (up_to_date(), None),
        ] {
            let mut t = Told::new().await;
            let _forward = t.h.updating().await;
            t.h.poll_finds(json!(ended)).await;
            if ended != UpdateResult::Canceled {
                t.h.read_again("tok-1").await;
            }
            if let Some(told) = told {
                assert_eq!(t.next_payload().await, expected(machine.clone(), told));
            }
            let last = UpdateResult::failed("the last one");
            t.h.machines.tell_how_it_ended(&m1(), &last);
            assert_eq!(t.next_payload().await["message"], "the last one");
            t.nothing_more();
        }
    }
}
