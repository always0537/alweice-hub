mod common;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ciborium::Value as Cbor;
use common::live::PASSWORD;
use common::{JSON, Resp, TestCore};
use ring::digest::{SHA256, digest};
use ring::rand::SystemRandom;
use ring::rsa::PublicKeyComponents;
use ring::signature::{
    ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair, RSA_PKCS1_SHA256, RsaKeyPair,
};
use serde_json::{Value, json};

const TEST_ONLY_RSA_KEY: &[u8] = include_bytes!("../src/webauthn/fixtures/test_only_rsa_2048.pk8");

const CHROME_WINDOWS: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

const REGISTER_OPTIONS: &str = "/api/passkey/register/options";
const REGISTER: &str = "/api/passkey/register";
const UNLOCK_OPTIONS: &str = "/api/unlock/passkey/options";
const UNLOCK: &str = "/api/unlock/passkey";

const UP: u8 = 0x01;
const UV: u8 = 0x04;
const AT: u8 = 0x40;

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

fn unb64(text: &str) -> Vec<u8> {
    URL_SAFE_NO_PAD.decode(text).unwrap()
}

struct Authenticator {
    id: Vec<u8>,
    key: Key,
}

enum Key {
    Es(EcdsaKeyPair),
    Rs(RsaKeyPair),
}

impl Authenticator {
    fn es256() -> Authenticator {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
        let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng)
            .unwrap();
        Authenticator {
            id: rand_bytes(16),
            key: Key::Es(key),
        }
    }

    fn rs256() -> Authenticator {
        Authenticator {
            id: rand_bytes(32),
            key: Key::Rs(RsaKeyPair::from_pkcs8(TEST_ONLY_RSA_KEY).unwrap()),
        }
    }

    fn cose(&self) -> Vec<u8> {
        match &self.key {
            Key::Es(k) => {
                let point = k.public_key().as_ref();
                cose(&[
                    (1, Cbor::from(2)),
                    (3, Cbor::from(-7)),
                    (-1, Cbor::from(1)),
                    (-2, Cbor::Bytes(point[1..33].to_vec())),
                    (-3, Cbor::Bytes(point[33..].to_vec())),
                ])
            }
            Key::Rs(k) => {
                let public = PublicKeyComponents::<Vec<u8>>::from(k.public());
                cose(&[
                    (1, Cbor::from(3)),
                    (3, Cbor::from(-257)),
                    (-1, Cbor::Bytes(public.n)),
                    (-2, Cbor::Bytes(public.e)),
                ])
            }
        }
    }

    fn sign(&self, message: &[u8]) -> Vec<u8> {
        let rng = SystemRandom::new();
        match &self.key {
            Key::Es(k) => k.sign(&rng, message).unwrap().as_ref().to_vec(),
            Key::Rs(k) => {
                let mut sig = vec![0; k.public().modulus_len()];
                k.sign(&RSA_PKCS1_SHA256, &rng, message, &mut sig).unwrap();
                sig
            }
        }
    }

    fn attest(&self, a: &Answer) -> Value {
        self.attest_with_key(a, &self.cose())
    }

    fn attest_with_key(&self, a: &Answer, key: &[u8]) -> Value {
        let client_data = client_data("webauthn.create", &a.challenge, &a.origin);
        let mut data = auth_data(&a.rp_id, a.flags | AT, a.count);
        data.extend_from_slice(&[0; 16]);
        data.extend_from_slice(&u16::try_from(self.id.len()).unwrap().to_be_bytes());
        data.extend_from_slice(&self.id);
        data.extend_from_slice(key);
        let object = Cbor::Map(vec![
            (Cbor::from("fmt"), Cbor::from("none")),
            (Cbor::from("attStmt"), Cbor::Map(vec![])),
            (Cbor::from("authData"), Cbor::Bytes(data)),
        ]);
        let mut attestation = Vec::new();
        ciborium::into_writer(&object, &mut attestation).unwrap();
        json!({
            "id": b64(&self.id),
            "rawId": b64(&self.id),
            "type": "public-key",
            "response": {
                "clientDataJSON": b64(&client_data),
                "attestationObject": b64(&attestation),
            },
        })
    }

    fn assertion(&self, a: &Answer) -> Value {
        let client_data = client_data("webauthn.get", &a.challenge, &a.origin);
        let data = auth_data(&a.rp_id, a.flags, a.count);
        let mut message = data.clone();
        message.extend_from_slice(digest(&SHA256, &client_data).as_ref());
        json!({
            "id": b64(&self.id),
            "rawId": b64(&self.id),
            "type": "public-key",
            "response": {
                "clientDataJSON": b64(&client_data),
                "authenticatorData": b64(&data),
                "signature": b64(&self.sign(&message)),
                "userHandle": b64(&[1; 16]),
            },
        })
    }
}

struct Answer {
    challenge: String,
    origin: String,
    rp_id: String,
    flags: u8,
    count: u32,
}

impl Answer {
    fn to(c: &TestCore, challenge: &str) -> Answer {
        Answer {
            challenge: challenge.to_string(),
            origin: format!("http://localhost:{}", c.port),
            rp_id: "localhost".to_string(),
            flags: UP | UV,
            count: 1,
        }
    }
}

fn rand_bytes(n: usize) -> Vec<u8> {
    (0..n).map(|_| rand::random::<u8>()).collect()
}

fn cose(entries: &[(i64, Cbor)]) -> Vec<u8> {
    let map = entries
        .iter()
        .map(|(k, v)| (Cbor::from(*k), v.clone()))
        .collect();
    let mut out = Vec::new();
    ciborium::into_writer(&Cbor::Map(map), &mut out).unwrap();
    out
}

fn client_data(kind: &str, challenge: &str, origin: &str) -> Vec<u8> {
    json!({ "type": kind, "challenge": challenge, "origin": origin, "crossOrigin": false })
        .to_string()
        .into_bytes()
}

fn auth_data(rp_id: &str, flags: u8, count: u32) -> Vec<u8> {
    let mut out = digest(&SHA256, rp_id.as_bytes()).as_ref().to_vec();
    out.push(flags);
    out.extend_from_slice(&count.to_be_bytes());
    out
}

fn core() -> TestCore {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    c
}

fn localhost(c: &TestCore) -> String {
    format!("localhost:{}", c.port)
}

fn sign_in_at(c: &TestCore, host: &str) -> String {
    let body = json!({ "password": PASSWORD }).to_string();
    let r = c.req(
        "POST",
        "/api/auth/login",
        &[JSON, ("Host", host), ("User-Agent", CHROME_WINDOWS)],
        Some(&body),
    );
    assert_eq!(r.status, 204, "{}", r.body);
    r.header("set-cookie")
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

fn sign_in(c: &TestCore) -> String {
    sign_in_at(c, &localhost(c))
}

fn post_at(c: &TestCore, host: &str, path: &str, cookie: &str, body: &Value) -> Resp {
    let body = body.to_string();
    c.req(
        "POST",
        path,
        &[JSON, ("Host", host), ("Cookie", cookie)],
        Some(&body),
    )
}

fn post(c: &TestCore, path: &str, cookie: &str, body: &Value) -> Resp {
    post_at(c, &localhost(c), path, cookie, body)
}

fn get(c: &TestCore, path: &str, cookie: &str) -> Resp {
    c.req(
        "GET",
        path,
        &[("Host", &localhost(c)), ("Cookie", cookie)],
        None,
    )
}

fn assert_error(r: &Resp, status: u16, code: &str, message: &str) {
    assert_eq!(r.status, status, "{}", r.body);
    assert_eq!(r.code(), code, "{}", r.body);
    assert_eq!(r.json()["error"]["message"], message, "{}", r.body);
}

fn register_challenge(c: &TestCore, cookie: &str) -> String {
    let r = post(c, REGISTER_OPTIONS, cookie, &json!({}));
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["publicKey"]["challenge"]
        .as_str()
        .unwrap()
        .to_string()
}

fn register(c: &TestCore, cookie: &str, authenticator: &Authenticator) {
    let challenge = register_challenge(c, cookie);
    let credential = authenticator.attest(&Answer::to(c, &challenge));
    let r = post(c, REGISTER, cookie, &json!({ "credential": credential }));
    assert_eq!(r.status, 204, "{}", r.body);
}

type PasskeyRow = (Option<Vec<u8>>, Option<Vec<u8>>, Option<i64>, Option<i64>);

fn passkey_row(c: &TestCore) -> PasskeyRow {
    c.db()
        .query_row(
            "SELECT passkey_id, passkey_key, passkey_alg, passkey_count FROM login_sessions",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap()
}

fn is_locked(c: &TestCore, cookie: &str) -> bool {
    let r = get(c, "/api/sessions", cookie);
    assert!(r.status == 200 || r.status == 423, "{}", r.body);
    r.status == 423
}

fn lock(c: &TestCore, cookie: &str) {
    assert_eq!(post(c, "/api/lock", cookie, &json!({})).status, 204);
}

fn unlock_options(c: &TestCore, cookie: &str) -> Value {
    let r = post(c, UNLOCK_OPTIONS, cookie, &json!({}));
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["publicKey"].clone()
}

fn unlock_body(c: &TestCore, cookie: &str, authenticator: &Authenticator, count: u32) -> Value {
    let options = unlock_options(c, cookie);
    let answer = Answer {
        count,
        ..Answer::to(c, options["challenge"].as_str().unwrap())
    };
    json!({ "credential": authenticator.assertion(&answer) })
}

fn use_row(c: &TestCore) -> (i64, Option<i64>) {
    c.db()
        .query_row(
            "SELECT unlock_failures, last_used_at FROM login_sessions",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
}

fn set_failures(c: &TestCore, n: i64) {
    c.db()
        .execute("UPDATE login_sessions SET unlock_failures = ?1", [n])
        .unwrap();
}

fn assert_unlock_invalid(r: &Resp) {
    assert_error(
        r,
        400,
        "PASSKEY_INVALID",
        "Couldn't verify it's you. Try again or use your password.",
    );
}

#[test]
fn unlock_with_a_passkey() {
    for authenticator in [Authenticator::es256(), Authenticator::rs256()] {
        let c = core();
        let cookie = sign_in(&c);
        register(&c, &cookie, &authenticator);
        lock(&c, &cookie);
        assert!(is_locked(&c, &cookie));
        set_failures(&c, 2);
        c.clock.advance(10);

        let options = unlock_options(&c, &cookie);
        let challenge = options["challenge"].as_str().unwrap().to_string();
        assert_eq!(unb64(&challenge).len(), 32);
        assert_eq!(
            options,
            json!({
                "challenge": challenge,
                "rpId": "localhost",
                "allowCredentials": [{ "type": "public-key", "id": b64(&authenticator.id) }],
                "userVerification": "required",
                "timeout": 120000,
            })
        );
        let answer = Answer {
            count: 5,
            ..Answer::to(&c, &challenge)
        };
        let body = json!({ "credential": authenticator.assertion(&answer) });
        let r = post(&c, UNLOCK, &cookie, &body);
        assert_eq!(r.status, 204, "{}", r.body);
        assert!(!is_locked(&c, &cookie));
        assert_eq!(passkey_row(&c).3, Some(5));
        assert_eq!(use_row(&c), (0, Some(common::START + 10)));
    }
}

#[test]
fn a_bad_assertion_does_not_count() {
    let c = core();
    let cookie = sign_in(&c);
    let authenticator = Authenticator::es256();
    register(&c, &cookie, &authenticator);
    lock(&c, &cookie);
    set_failures(&c, 2);

    let mut body = unlock_body(&c, &cookie, &authenticator, 2);
    let mut signature = unb64(
        body["credential"]["response"]["signature"]
            .as_str()
            .unwrap(),
    );
    let last = signature.len() - 1;
    signature[last] ^= 1;
    body["credential"]["response"]["signature"] = json!(b64(&signature));
    assert_unlock_invalid(&post(&c, UNLOCK, &cookie, &body));
    assert!(is_locked(&c, &cookie));
    assert_eq!(use_row(&c).0, 2);

    let stranger = Authenticator::es256();
    let body = unlock_body(&c, &cookie, &stranger, 2);
    assert_unlock_invalid(&post(&c, UNLOCK, &cookie, &body));

    let mut body = unlock_body(&c, &cookie, &authenticator, 2);
    body["credential"]["response"]
        .as_object_mut()
        .unwrap()
        .remove("authenticatorData");
    assert_unlock_invalid(&post(&c, UNLOCK, &cookie, &body));
    let mut body = unlock_body(&c, &cookie, &authenticator, 2);
    body["credential"]["type"] = json!("password");
    assert_unlock_invalid(&post(&c, UNLOCK, &cookie, &body));

    assert!(is_locked(&c, &cookie));
    assert_eq!(use_row(&c).0, 2);
    assert_eq!(passkey_row(&c).3, Some(1));
    let body = unlock_body(&c, &cookie, &authenticator, 2);
    assert_eq!(post(&c, UNLOCK, &cookie, &body).status, 204);
}

#[test]
fn a_count_going_back_is_refused() {
    let c = core();
    let cookie = sign_in(&c);
    let authenticator = Authenticator::es256();
    let challenge = register_challenge(&c, &cookie);
    let answer = Answer {
        count: 5,
        ..Answer::to(&c, &challenge)
    };
    let credential = authenticator.attest(&answer);
    assert_eq!(
        post(&c, REGISTER, &cookie, &json!({ "credential": credential })).status,
        204
    );
    lock(&c, &cookie);
    for count in [3, 5] {
        let body = unlock_body(&c, &cookie, &authenticator, count);
        assert_unlock_invalid(&post(&c, UNLOCK, &cookie, &body));
    }
    assert!(is_locked(&c, &cookie));
    assert_eq!(passkey_row(&c).3, Some(5));
}
