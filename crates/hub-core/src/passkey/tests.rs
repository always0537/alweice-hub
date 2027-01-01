use hub_base::clock::ManualClock;
use hub_base::testing::{App, JSON, PASSWORD, Resp, START, part_env};
use hub_base::{BaseHooks, Db};
use rusqlite::Connection;
use tempfile::TempDir;

use super::*;
use crate::auth::{LOGIN_PATH, LOGOUT_PATH, STATE_PATH, set_password};
use crate::lock::LOCK_PATH;
use crate::rules::path_rules;
use crate::store;
use crate::webauthn::tests::{GOOD, Signer, attestation_object, auth_data, client_data};

const ATTESTED: u8 = 0x40;
const RP_ID: &str = "localhost";

struct Rig {
    dir: TempDir,
    clock: Arc<ManualClock>,
    app: App,
}

impl Rig {
    fn new() -> Rig {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::new(store::open(dir.path()).unwrap());
        let (env, clock) = part_env(dir.path(), None, db, BaseHooks::default());
        let routes = routes(env.auth.clone());
        let app = App::new(routes, &env.auth, path_rules().clone(), None);
        let rig = Rig { dir, clock, app };
        rig.set_password();
        rig
    }

    fn db(&self) -> Connection {
        store::open(self.dir.path()).unwrap()
    }

    fn set_password(&self) {
        set_password(&mut self.db(), PASSWORD).unwrap();
    }

    fn host(&self) -> String {
        format!("{RP_ID}:{}", self.app.port)
    }

    fn origin(&self) -> String {
        format!("http://{}", self.host())
    }

    async fn sign_in(&self) -> Browser<'_> {
        let body = json!({ "password": PASSWORD });
        let r = self.post(LOGIN_PATH, &[], &body).await;
        assert_eq!(r.status, 204, "{}", r.body);
        Browser {
            rig: self,
            cookie: r.cookie(),
        }
    }

    async fn post(&self, path: &str, who: &[(&str, &str)], body: &Value) -> Resp {
        let host = self.host();
        let headers = [&[JSON, ("Host", &host)], who].concat();
        self.app.req("POST", path, &headers, body.to_string()).await
    }

    fn read<T: rusqlite::types::FromSql>(&self, column: &str) -> T {
        let sql = format!("SELECT {column} FROM login_sessions");
        self.db().query_row(&sql, [], |r| r.get(0)).unwrap()
    }

    fn failures(&self) -> i64 {
        self.read("unlock_failures")
    }

    fn set_failures(&self, n: i64) {
        self.db()
            .execute("UPDATE login_sessions SET unlock_failures = ?1", [n])
            .unwrap();
    }

    fn sign_ins(&self) -> i64 {
        self.read("count(*)")
    }
}

struct Browser<'a> {
    rig: &'a Rig,
    cookie: String,
}

impl Browser<'_> {
    async fn post(&self, path: &str, body: Value) -> Resp {
        let who = [("Cookie", self.cookie.as_str())];
        self.rig.post(path, &who, &body).await
    }

    async fn register_options(&self, body: Value) -> Resp {
        self.post(REGISTER_OPTIONS_PATH, body).await
    }

    async fn register_challenge(&self) -> String {
        challenge_in(&self.register_options(json!({})).await)
    }

    async fn answer_register(&self, device: &Authenticator, challenge: &str) -> Resp {
        let credential = device.attest(&self.rig.origin(), challenge);
        self.post(REGISTER_PATH, json!({ "credential": credential }))
            .await
    }

    async fn register(&self, device: &Authenticator) {
        let challenge = self.register_challenge().await;
        assert_done(&self.answer_register(device, &challenge).await);
    }

    async fn unlock_body(&self, device: &Authenticator, count: u32) -> Value {
        let r = self.post(UNLOCK_PASSKEY_OPTIONS_PATH, json!({})).await;
        self.answer(device, &challenge_in(&r), count)
    }

    fn answer(&self, device: &Authenticator, challenge: &str, count: u32) -> Value {
        json!({ "credential": device.assert(&self.rig.origin(), challenge, count) })
    }

    async fn unlock(&self, body: &Value) -> Resp {
        self.post(UNLOCK_PASSKEY_PATH, body.clone()).await
    }

    async fn lock(&self) {
        assert_done(&self.post(LOCK_PATH, json!({})).await);
        assert!(self.is_locked().await);
    }

    async fn state(&self) -> Value {
        let r = self.rig.app.as_browser("GET", STATE_PATH, &self.cookie);
        r.await.json()
    }

    async fn is_locked(&self) -> bool {
        let r = self.rig.app.as_browser("GET", "/api/nope", &self.cookie);
        let status = r.await.status;
        assert!(status == 404 || status == 423, "{status}");
        status == 423
    }
}

struct Authenticator {
    id: Vec<u8>,
    signer: Signer,
}

impl Authenticator {
    fn es256() -> Authenticator {
        Authenticator {
            id: vec![1; 16],
            signer: Signer::es256(),
        }
    }

    fn rs256() -> Authenticator {
        Authenticator {
            id: vec![2; 32],
            signer: Signer::rs256(),
        }
    }

    fn attest(&self, origin: &str, challenge: &str) -> Value {
        let client = client_data("webauthn.create", &unb64(challenge), origin);
        let key = self.signer.cose();
        let data = auth_data(RP_ID, GOOD | ATTESTED, 1, Some((&self.id, &key)));
        self.credential(json!({
            "clientDataJSON": b64(&client),
            "attestationObject": b64(&attestation_object(&data)),
        }))
    }

    fn assert(&self, origin: &str, challenge: &str, count: u32) -> Value {
        let client = client_data("webauthn.get", &unb64(challenge), origin);
        let data = auth_data(RP_ID, GOOD, count, None);
        self.credential(json!({
            "clientDataJSON": b64(&client),
            "authenticatorData": b64(&data),
            "signature": b64(&self.signer.sign_assertion(&data, &client)),
            "userHandle": b64(&[1; 16]),
        }))
    }

    fn credential(&self, response: Value) -> Value {
        let id = b64(&self.id);
        json!({ "id": id, "rawId": id, "type": "public-key", "response": response })
    }
}

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

fn unb64(text: &str) -> Vec<u8> {
    URL_SAFE_NO_PAD.decode(text).unwrap()
}

#[track_caller]
fn challenge_in(r: &Resp) -> String {
    assert_eq!(r.status, 200, "{}", r.body);
    let challenge = &r.json()["publicKey"]["challenge"];
    challenge.as_str().unwrap().to_string()
}

#[track_caller]
fn assert_done(r: &Resp) {
    assert_eq!(r.status, 204, "{}", r.body);
}

#[track_caller]
fn assert_error(r: &Resp, status: u16, code: &str, message: &str) {
    assert_eq!(r.status, status, "{}", r.body);
    assert_eq!(r.code(), code, "{}", r.body);
    assert_eq!(r.json()["error"]["message"], message, "{}", r.body);
}

#[track_caller]
fn assert_wrong(r: &Resp, left: &str) {
    let message = format!("Wrong password. {left} left.");
    assert_error(r, 401, "WRONG_PASSWORD", &message);
}

#[track_caller]
fn assert_expired(r: &Resp) {
    assert_error(r, 400, "PASSKEY_EXPIRED", "That took too long. Try again.");
}

#[test]
fn a_challenge_is_taken_once_in_time_and_for_its_purpose() {
    use Purpose::{Register, Unlock};
    let challenges = Challenges::default();
    let issue = |purpose| unb64(&challenges.issue("d1", purpose, START));
    let bytes = issue(Unlock);
    assert_eq!(challenges.take("d2", Unlock, None, START), None);
    let late = START + CHALLENGE_SECS;
    assert_eq!(
        challenges.take("d1", Unlock, Some(&bytes), late - 1),
        Some(bytes.clone())
    );
    assert_eq!(challenges.take("d1", Unlock, Some(&bytes), START), None);

    let bytes = issue(Unlock);
    assert_eq!(challenges.take("d1", Unlock, Some(&bytes), late), None);
    let bytes = issue(Register);
    assert_eq!(challenges.take("d1", Unlock, Some(&bytes), START), None);
}

#[tokio::test]
async fn options_later_need_the_password() {
    let rig = Rig::new();
    let browser = rig.sign_in().await;
    rig.clock.advance(60);
    browser.register_challenge().await;
    rig.clock.advance(1);
    assert_error(
        &browser.register_options(json!({})).await,
        400,
        "PASSWORD_REQUIRED",
        "Enter your password to set up fingerprint unlock.",
    );
    for (password, message) in [
        (json!(5), "\"password\" must be a string."),
        (
            json!("a".repeat(1025)),
            "\"password\" must be at most 1024 characters.",
        ),
    ] {
        let r = browser.register_options(json!({ "password": password }));
        assert_error(&r.await, 400, "BAD_REQUEST", message);
    }
    assert_eq!(rig.failures(), 0);
}

#[tokio::test]
async fn a_wrong_password_counts_like_unlocking() {
    let rig = Rig::new();
    let browser = rig.sign_in().await;
    rig.clock.advance(61);
    let guess = || browser.register_options(json!({ "password": "wrong" }));
    assert_wrong(&guess().await, "4 attempts");
    assert_eq!(rig.failures(), 1);
    assert!(!browser.is_locked().await);
    for left in ["3 attempts", "2 attempts", "1 attempt"] {
        assert_wrong(&guess().await, left);
    }
    let r = guess().await;
    let message = "Too many wrong passwords. You've been signed out.";
    assert_error(&r, 401, "UNLOCK_SIGNED_OUT", message);
    assert!(r.header("set-cookie").unwrap().contains("Max-Age=0"));
    assert_eq!(rig.sign_ins(), 0);
}

#[tokio::test]
async fn the_right_password_gives_options() {
    let rig = Rig::new();
    let browser = rig.sign_in().await;
    rig.clock.advance(61);
    rig.set_failures(2);
    let r = browser.register_options(json!({ "password": PASSWORD }));
    let challenge = challenge_in(&r.await);
    assert_eq!(rig.failures(), 0);
    assert!(!browser.is_locked().await);
    let device = Authenticator::es256();
    assert_done(&browser.answer_register(&device, &challenge).await);
}

#[tokio::test]
async fn a_given_password_is_always_checked() {
    let rig = Rig::new();
    let browser = rig.sign_in().await;
    let r = browser.register_options(json!({ "password": "wrong" }));
    assert_wrong(&r.await, "4 attempts");
    assert_eq!(rig.failures(), 1);
    let r = browser.register_options(json!({ "password": PASSWORD }));
    challenge_in(&r.await);
    assert_eq!(rig.failures(), 0);
}

#[tokio::test]
async fn registering_again_replaces() {
    let rig = Rig::new();
    let browser = rig.sign_in().await;
    browser.register(&Authenticator::es256()).await;
    let second = Authenticator::rs256();
    browser.register(&second).await;
    assert_eq!(rig.read::<Vec<u8>>("passkey_id"), second.id);
    assert_eq!(rig.read::<Vec<u8>>("passkey_key"), second.signer.cose());
    assert_eq!(rig.read::<i64>("passkey_alg"), -257);
}

#[tokio::test]
async fn stale_challenges() {
    let rig = Rig::new();
    let browser = rig.sign_in().await;
    let device = Authenticator::es256();
    let never_issued = b64(&[1; 32]);
    assert_expired(&browser.answer_register(&device, &never_issued).await);
    let challenge = browser.register_challenge().await;
    rig.clock.advance(121);
    assert_expired(&browser.answer_register(&device, &challenge).await);

    let browser = rig.sign_in().await;
    let challenge = browser.register_challenge().await;
    assert_done(&browser.answer_register(&device, &challenge).await);
    assert_expired(&browser.answer_register(&device, &challenge).await);
}

#[tokio::test]
async fn a_new_challenge_replaces_the_old() {
    let rig = Rig::new();
    let browser = rig.sign_in().await;
    let first = browser.register_challenge().await;
    let second = browser.register_challenge().await;
    assert_ne!(first, second);
    let device = Authenticator::es256();
    assert_expired(&browser.answer_register(&device, &first).await);
    assert_expired(&browser.answer_register(&device, &second).await);
    for column in ["passkey_id", "passkey_key", "passkey_alg", "passkey_count"] {
        assert!(rig.read::<bool>(&format!("{column} IS NULL")), "{column}");
    }
}

#[tokio::test]
async fn registering_needs_an_unlocked_device() {
    let rig = Rig::new();
    let browser = rig.sign_in().await;
    let challenge = browser.register_challenge().await;
    browser.lock().await;
    let device = Authenticator::es256();
    for r in [
        browser.register_options(json!({})).await,
        browser.answer_register(&device, &challenge).await,
    ] {
        assert_error(&r, 423, "LOCKED", "The Hub is locked.");
    }
}

#[tokio::test]
async fn browser_only() {
    let rig = Rig::new();
    let bearer = rig.app.bearer();
    for path in [
        REGISTER_OPTIONS_PATH,
        REGISTER_PATH,
        UNLOCK_PASSKEY_OPTIONS_PATH,
        UNLOCK_PASSKEY_PATH,
    ] {
        let who = [("Authorization", bearer.as_str())];
        let r = rig.post(path, &who, &json!({})).await;
        let message = "This is only for a signed-in browser.";
        assert_error(&r, 403, "BROWSER_ONLY", message);
    }
}

#[tokio::test]
async fn stale_unlock_challenges() {
    let rig = Rig::new();
    let browser = rig.sign_in().await;
    let device = Authenticator::es256();
    browser.register(&device).await;
    browser.lock().await;
    let never_issued = browser.answer(&device, &b64(&[1; 32]), 2);
    assert_expired(&browser.unlock(&never_issued).await);
    let late = browser.unlock_body(&device, 2).await;
    rig.clock.advance(121);
    assert_expired(&browser.unlock(&late).await);
    let in_time = browser.unlock_body(&device, 3).await;
    assert_done(&browser.unlock(&in_time).await);

    let r = browser.register_options(json!({ "password": PASSWORD }));
    let to_register = challenge_in(&r.await);
    browser.lock().await;
    let for_another_use = browser.answer(&device, &to_register, 4);
    assert_expired(&browser.unlock(&for_another_use).await);
    let used = browser.unlock_body(&device, 5).await;
    assert_done(&browser.unlock(&used).await);
    browser.lock().await;
    assert_expired(&browser.unlock(&used).await);
    assert!(browser.is_locked().await);
}

#[tokio::test]
async fn unlock_when_not_locked_still_verifies() {
    let rig = Rig::new();
    let browser = rig.sign_in().await;
    let device = Authenticator::es256();
    browser.register(&device).await;
    rig.clock.advance(200);
    assert!(!browser.is_locked().await);
    let mut body = browser.unlock_body(&device, 2).await;
    body["credential"]["response"]["signature"] = json!(b64(&[0x30, 0x00]));
    assert_error(
        &browser.unlock(&body).await,
        400,
        "PASSKEY_INVALID",
        "Couldn't verify it's you. Try again or use your password.",
    );
    assert_expired(&browser.unlock(&body).await);
    assert_eq!(rig.failures(), 0);
    rig.set_failures(1);
    let body = browser.unlock_body(&device, 3).await;
    assert_done(&browser.unlock(&body).await);
    assert_eq!(rig.read::<i64>("passkey_count"), 3);
    assert_eq!(rig.failures(), 0);
    assert_eq!(rig.read::<i64>("last_used_at"), START + 200);
    rig.clock.advance(299);
    assert!(!browser.is_locked().await);
}

#[tokio::test]
async fn user_handle_may_be_null() {
    let rig = Rig::new();
    let browser = rig.sign_in().await;
    let device = Authenticator::rs256();
    browser.register(&device).await;
    browser.lock().await;
    let mut body = browser.unlock_body(&device, 2).await;
    body["credential"]["response"]["userHandle"] = Value::Null;
    assert_done(&browser.unlock(&body).await);
    browser.lock().await;
    let mut body = browser.unlock_body(&device, 3).await;
    let response = body["credential"]["response"].as_object_mut().unwrap();
    response.remove("userHandle").unwrap();
    assert_done(&browser.unlock(&body).await);
    assert!(!browser.is_locked().await);
}

#[tokio::test]
async fn a_new_sign_in_has_no_passkey() {
    let rig = Rig::new();
    let has_none = async |browser: Browser<'_>| {
        assert_eq!(browser.state().await["device"]["passkey"], false);
        let r = browser.post(UNLOCK_PASSKEY_OPTIONS_PATH, json!({})).await;
        assert_eq!(r.code(), "NO_PASSKEY", "{}", r.body);
    };
    let browser = rig.sign_in().await;
    browser.register(&Authenticator::es256()).await;
    assert_eq!(browser.state().await["device"]["passkey"], true);
    assert_done(&browser.post(LOGOUT_PATH, json!({})).await);
    has_none(rig.sign_in().await).await;

    let browser = rig.sign_in().await;
    browser.register(&Authenticator::es256()).await;
    rig.set_password();
    has_none(rig.sign_in().await).await;
}
