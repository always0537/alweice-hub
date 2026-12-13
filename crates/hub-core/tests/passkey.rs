//! Passkeys (PRD-27, "fingerprint unlock") over real HTTP: registering one and unlocking with
//! it, with a software authenticator ("fake authenticator") that signs as a real one does.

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

/// The test-only RSA key of the unit tests (see `src/webauthn/fixtures/README.md`).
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

/// A software authenticator holding one credential.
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

    fn alg(&self) -> i64 {
        match self.key {
            Key::Es(_) => -7,
            Key::Rs(_) => -257,
        }
    }

    /// The COSE key of the credential.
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

    /// The `credential` of a registration answering `challenge` (base64url).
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

    /// The `credential` of an assertion answering `challenge` (base64url).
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

/// What an authenticator answers: the challenge, the page's origin and the rpId it signs for,
/// its flags and its sign count.
struct Answer {
    challenge: String,
    origin: String,
    rp_id: String,
    flags: u8,
    count: u32,
}

impl Answer {
    /// A good answer at `localhost` to `challenge`.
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

/// A core with the password set.
fn core() -> TestCore {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    c
}

fn localhost(c: &TestCore) -> String {
    format!("localhost:{}", c.port)
}

/// Signs in at `host` from Chrome on Windows; the `Cookie` header value.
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

/// Signs in at `localhost`.
fn sign_in(c: &TestCore) -> String {
    sign_in_at(c, &localhost(c))
}

/// A POST with the cookie and a JSON body, at `host`.
fn post_at(c: &TestCore, host: &str, path: &str, cookie: &str, body: &Value) -> Resp {
    let body = body.to_string();
    c.req(
        "POST",
        path,
        &[JSON, ("Host", host), ("Cookie", cookie)],
        Some(&body),
    )
}

/// A POST with the cookie and a JSON body, at `localhost`.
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

/// The challenge of `POST /api/passkey/register/options` with `{}`.
fn register_challenge(c: &TestCore, cookie: &str) -> String {
    let r = post(c, REGISTER_OPTIONS, cookie, &json!({}));
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["publicKey"]["challenge"]
        .as_str()
        .unwrap()
        .to_string()
}

/// Registers `authenticator` for the sign-in, within its first minute.
fn register(c: &TestCore, cookie: &str, authenticator: &Authenticator) {
    let challenge = register_challenge(c, cookie);
    let credential = authenticator.attest(&Answer::to(c, &challenge));
    let r = post(c, REGISTER, cookie, &json!({ "credential": credential }));
    assert_eq!(r.status, 204, "{}", r.body);
}

/// `(passkey_id, passkey_key, passkey_alg, passkey_count)` of the only sign-in.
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

/// `unlock_failures` of the only sign-in.
fn failures(c: &TestCore) -> i64 {
    c.db()
        .query_row("SELECT unlock_failures FROM login_sessions", [], |r| {
            r.get(0)
        })
        .unwrap()
}

fn sign_ins(c: &TestCore) -> i64 {
    c.db()
        .query_row("SELECT count(*) FROM login_sessions", [], |r| r.get(0))
        .unwrap()
}

/// `device.passkey` of `GET /api/auth/state`.
fn has_passkey(c: &TestCore, cookie: &str) -> bool {
    let r = get(c, "/api/auth/state", cookie);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["device"]["passkey"].as_bool().unwrap()
}

/// Whether the gate answers 423 to an ordinary request.
fn is_locked(c: &TestCore, cookie: &str) -> bool {
    let r = get(c, "/api/sessions", cookie);
    assert!(r.status == 200 || r.status == 423, "{}", r.body);
    r.status == 423
}

fn lock(c: &TestCore, cookie: &str) {
    assert_eq!(post(c, "/api/lock", cookie, &json!({})).status, 204);
}

#[test]
fn options_within_a_minute_need_no_password() {
    let c = core();
    let cookie = sign_in(&c);
    c.clock.advance(60);
    let r = post(&c, REGISTER_OPTIONS, &cookie, &json!({}));
    assert_eq!(r.status, 200, "{}", r.body);
    let options = r.json()["publicKey"].clone();
    assert_eq!(unb64(options["challenge"].as_str().unwrap()).len(), 32);
    let device_id: String = c
        .db()
        .query_row("SELECT device_id FROM login_sessions", [], |r| r.get(0))
        .unwrap();
    let user_id = unb64(options["user"]["id"].as_str().unwrap());
    assert_eq!(user_id.len(), 16);
    let hex: String = user_id.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(hex, device_id);
    let challenge = options["challenge"].clone();
    let user = options["user"]["id"].clone();
    assert_eq!(
        options,
        json!({
            "challenge": challenge,
            "rp": { "id": "localhost", "name": "Alweice Hub" },
            "user": {
                "id": user,
                "name": "Alweice Hub (Chrome on Windows)",
                "displayName": "Alweice Hub (Chrome on Windows)",
            },
            "pubKeyCredParams": [
                { "type": "public-key", "alg": -7 },
                { "type": "public-key", "alg": -257 },
            ],
            "authenticatorSelection": {
                "residentKey": "discouraged",
                "userVerification": "required",
            },
            "attestation": "none",
            "timeout": 120000,
        })
    );
}

#[test]
fn options_later_need_the_password() {
    let c = core();
    let cookie = sign_in(&c);
    c.clock.advance(61);
    let r = post(&c, REGISTER_OPTIONS, &cookie, &json!({}));
    assert_error(
        &r,
        400,
        "PASSWORD_REQUIRED",
        "Enter your password to set up fingerprint unlock.",
    );
    // The password must be a string, of at most 1024 characters.
    let r = post(&c, REGISTER_OPTIONS, &cookie, &json!({ "password": 5 }));
    assert_error(&r, 400, "BAD_REQUEST", "\"password\" must be a string.");
    let long = "a".repeat(1025);
    let r = post(&c, REGISTER_OPTIONS, &cookie, &json!({ "password": long }));
    assert_error(
        &r,
        400,
        "BAD_REQUEST",
        "\"password\" must be at most 1024 characters.",
    );
    assert_eq!(failures(&c), 0);
}

#[test]
fn a_wrong_password_counts_like_unlocking() {
    let c = core();
    let cookie = sign_in(&c);
    c.clock.advance(61);
    let wrong = json!({ "password": "wrong" });
    let r = post(&c, REGISTER_OPTIONS, &cookie, &wrong);
    assert_error(
        &r,
        401,
        "WRONG_PASSWORD",
        "Wrong password. 4 attempts left.",
    );
    assert_eq!(failures(&c), 1);
    assert!(!is_locked(&c, &cookie));
    for left in [3, 2] {
        let r = post(&c, REGISTER_OPTIONS, &cookie, &wrong);
        let message = format!("Wrong password. {left} attempts left.");
        assert_error(&r, 401, "WRONG_PASSWORD", &message);
    }
    let r = post(&c, REGISTER_OPTIONS, &cookie, &wrong);
    assert_error(&r, 401, "WRONG_PASSWORD", "Wrong password. 1 attempt left.");
    let r = post(&c, REGISTER_OPTIONS, &cookie, &wrong);
    assert_error(
        &r,
        401,
        "UNLOCK_SIGNED_OUT",
        "Too many wrong passwords. You've been signed out.",
    );
    assert!(
        r.header("set-cookie").unwrap().contains("Max-Age=0"),
        "{:?}",
        r.headers
    );
    assert_eq!(sign_ins(&c), 0);
}

#[test]
fn the_right_password_gives_options() {
    let c = core();
    let cookie = sign_in(&c);
    c.clock.advance(61);
    c.db()
        .execute("UPDATE login_sessions SET unlock_failures = 2", [])
        .unwrap();
    let r = post(
        &c,
        REGISTER_OPTIONS,
        &cookie,
        &json!({ "password": PASSWORD }),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(failures(&c), 0);
    assert!(!is_locked(&c, &cookie));
    // The options are good for registering.
    let challenge = r.json()["publicKey"]["challenge"]
        .as_str()
        .unwrap()
        .to_string();
    let credential = Authenticator::es256().attest(&Answer::to(&c, &challenge));
    let r = post(&c, REGISTER, &cookie, &json!({ "credential": credential }));
    assert_eq!(r.status, 204, "{}", r.body);
}

#[test]
fn a_given_password_is_always_checked() {
    let c = core();
    let cookie = sign_in(&c);
    let r = post(
        &c,
        REGISTER_OPTIONS,
        &cookie,
        &json!({ "password": "wrong" }),
    );
    assert_error(
        &r,
        401,
        "WRONG_PASSWORD",
        "Wrong password. 4 attempts left.",
    );
    assert_eq!(failures(&c), 1);
    let r = post(
        &c,
        REGISTER_OPTIONS,
        &cookie,
        &json!({ "password": PASSWORD }),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(failures(&c), 0);
}

#[test]
fn unavailable_addresses() {
    let mut c = core();
    c.proxy_origins = ["http://mypc.lan:8080", "http://192.168.1.103:8080"]
        .into_iter()
        .map(|o| hub_core::config::ProxyOrigin::parse(o).unwrap())
        .collect();
    // Restarted before signing in: a restart locks every sign-in.
    c.restart();
    let loopback = format!("127.0.0.1:{}", c.port);
    let use_localhost = format!(
        "Fingerprint unlock works at http://localhost:{}. Open the Hub there to set it up.",
        c.port
    );
    for (host, message) in [
        (loopback.as_str(), use_localhost.as_str()),
        (
            "mypc.lan:8080",
            "Fingerprint unlock needs an HTTPS address.",
        ),
        (
            "192.168.1.103:8080",
            "Fingerprint unlock needs a web address with a name, not an IP address.",
        ),
    ] {
        let cookie = sign_in_at(&c, host);
        for path in [REGISTER_OPTIONS, REGISTER] {
            // Before the password: a wrong one uses up no guess.
            let r = post_at(&c, host, path, &cookie, &json!({ "password": "wrong" }));
            assert_error(&r, 409, "PASSKEY_UNAVAILABLE", message);
        }
        let unused: i64 = c
            .db()
            .query_row("SELECT max(unlock_failures) FROM login_sessions", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(unused, 0, "{host}");
    }
}

#[test]
fn options_behind_an_https_proxy() {
    let mut c = core();
    c.proxy_origins =
        vec![hub_core::config::ProxyOrigin::parse("https://mypc.example.ts.net").unwrap()];
    c.restart();
    let host = "mypc.example.ts.net";
    let cookie = sign_in_at(&c, host);
    let r = post_at(&c, host, REGISTER_OPTIONS, &cookie, &json!({}));
    assert_eq!(r.status, 200, "{}", r.body);
    let options = r.json()["publicKey"].clone();
    assert_eq!(options["rp"]["id"], "mypc.example.ts.net");
    // A passkey made for that address registers there.
    let answer = Answer {
        origin: "https://mypc.example.ts.net".to_string(),
        rp_id: "mypc.example.ts.net".to_string(),
        ..Answer::to(&c, options["challenge"].as_str().unwrap())
    };
    let credential = Authenticator::es256().attest(&answer);
    let r = post_at(
        &c,
        host,
        REGISTER,
        &cookie,
        &json!({ "credential": credential }),
    );
    assert_eq!(r.status, 204, "{}", r.body);
}

#[test]
fn register_es256_and_rs256() {
    for authenticator in [Authenticator::es256(), Authenticator::rs256()] {
        let c = core();
        let cookie = sign_in(&c);
        assert!(!has_passkey(&c, &cookie));
        let challenge = register_challenge(&c, &cookie);
        let answer = Answer {
            count: 7,
            ..Answer::to(&c, &challenge)
        };
        let credential = authenticator.attest(&answer);
        let r = post(&c, REGISTER, &cookie, &json!({ "credential": credential }));
        assert_eq!(r.status, 204, "{}", r.body);
        assert_eq!(
            passkey_row(&c),
            (
                Some(authenticator.id.clone()),
                Some(authenticator.cose()),
                Some(authenticator.alg()),
                Some(7)
            )
        );
        assert!(has_passkey(&c, &cookie));
    }
}

#[test]
fn registering_again_replaces() {
    let c = core();
    let cookie = sign_in(&c);
    register(&c, &cookie, &Authenticator::es256());
    let second = Authenticator::rs256();
    register(&c, &cookie, &second);
    let (id, key, alg, _) = passkey_row(&c);
    assert_eq!(id, Some(second.id.clone()));
    assert_eq!(key, Some(second.cose()));
    assert_eq!(alg, Some(-257));
}

#[test]
fn stale_challenges() {
    let c = core();
    let cookie = sign_in(&c);
    let authenticator = Authenticator::es256();
    let expired =
        |r: &Resp| assert_error(r, 400, "PASSKEY_EXPIRED", "That took too long. Try again.");
    // No options asked for.
    let credential = authenticator.attest(&Answer::to(&c, &b64(&[1; 32])));
    expired(&post(
        &c,
        REGISTER,
        &cookie,
        &json!({ "credential": credential }),
    ));
    // Answered after two minutes.
    let challenge = register_challenge(&c, &cookie);
    c.clock.advance(121);
    let credential = authenticator.attest(&Answer::to(&c, &challenge));
    expired(&post(
        &c,
        REGISTER,
        &cookie,
        &json!({ "credential": credential }),
    ));
    // Used twice (a new sign-in: more than a minute has gone by).
    let cookie = sign_in(&c);
    let challenge = register_challenge(&c, &cookie);
    let credential = authenticator.attest(&Answer::to(&c, &challenge));
    let body = json!({ "credential": credential });
    assert_eq!(post(&c, REGISTER, &cookie, &body).status, 204);
    expired(&post(&c, REGISTER, &cookie, &body));
}

#[test]
fn a_new_challenge_replaces_the_old() {
    let c = core();
    let cookie = sign_in(&c);
    let authenticator = Authenticator::es256();
    let first = register_challenge(&c, &cookie);
    let second = register_challenge(&c, &cookie);
    assert_ne!(first, second);
    let credential = authenticator.attest(&Answer::to(&c, &first));
    let r = post(&c, REGISTER, &cookie, &json!({ "credential": credential }));
    assert_error(&r, 400, "PASSKEY_EXPIRED", "That took too long. Try again.");
    // That attempt used up the second one too.
    let credential = authenticator.attest(&Answer::to(&c, &second));
    let r = post(&c, REGISTER, &cookie, &json!({ "credential": credential }));
    assert_eq!(r.code(), "PASSKEY_EXPIRED", "{}", r.body);
    assert_eq!(passkey_row(&c), (None, None, None, None));
}

/// Makes a `credential` answering a challenge (base64url).
type MakeCredential<'a> = Box<dyn Fn(&str) -> Value + 'a>;

#[test]
fn bad_registrations() {
    let c = core();
    let cookie = sign_in(&c);
    let good = Authenticator::es256();
    register(&c, &cookie, &good);
    let before = passkey_row(&c);
    let other = Authenticator::rs256();
    let invalid = "Couldn't set up fingerprint unlock. Try again.";
    let cases: Vec<(&str, MakeCredential)> = vec![
        (
            "origin",
            Box::new(|ch| {
                other.attest(&Answer {
                    origin: "http://localhost:1".to_string(),
                    ..Answer::to(&c, ch)
                })
            }),
        ),
        (
            "UV=0",
            Box::new(|ch| {
                other.attest(&Answer {
                    flags: UP,
                    ..Answer::to(&c, ch)
                })
            }),
        ),
        (
            "another challenge",
            Box::new(|_| other.attest(&Answer::to(&c, &b64(&[2; 32])))),
        ),
        (
            "not CBOR",
            Box::new(|ch| {
                let mut credential = other.attest(&Answer::to(&c, ch));
                credential["response"]["attestationObject"] = json!(b64(b"not cbor"));
                credential
            }),
        ),
        (
            "not base64url",
            Box::new(|ch| {
                let mut credential = other.attest(&Answer::to(&c, ch));
                credential["response"]["clientDataJSON"] = json!("***");
                credential
            }),
        ),
        (
            "clientDataJSON not JSON",
            Box::new(|ch| {
                let mut credential = other.attest(&Answer::to(&c, ch));
                credential["response"]["clientDataJSON"] = json!(b64(b"{"));
                credential
            }),
        ),
        (
            "no rawId",
            Box::new(|ch| {
                let mut credential = other.attest(&Answer::to(&c, ch));
                credential.as_object_mut().unwrap().remove("rawId");
                credential
            }),
        ),
        (
            "another rawId",
            Box::new(|ch| {
                let mut credential = other.attest(&Answer::to(&c, ch));
                credential["rawId"] = json!(b64(&[3; 16]));
                credential["id"] = json!(b64(&[3; 16]));
                credential
            }),
        ),
        (
            "no response",
            Box::new(|ch| {
                let mut credential = other.attest(&Answer::to(&c, ch));
                credential.as_object_mut().unwrap().remove("response");
                credential
            }),
        ),
    ];
    for (what, make) in cases {
        let challenge = register_challenge(&c, &cookie);
        let r = post(
            &c,
            REGISTER,
            &cookie,
            &json!({ "credential": make(&challenge) }),
        );
        assert_error(&r, 400, "PASSKEY_INVALID", invalid);
        assert_eq!(passkey_row(&c), before, "{what}");
    }
    // No credential at all.
    register_challenge(&c, &cookie);
    let r = post(&c, REGISTER, &cookie, &json!({}));
    assert_error(&r, 400, "PASSKEY_INVALID", invalid);
    // A body that is not an object.
    let r = post(&c, REGISTER, &cookie, &json!([]));
    assert_error(&r, 400, "BAD_REQUEST", "The body must be a JSON object.");
    // EdDSA.
    let challenge = register_challenge(&c, &cookie);
    let eddsa = cose(&[
        (1, Cbor::from(1)),
        (3, Cbor::from(-8)),
        (-1, Cbor::from(6)),
        (-2, Cbor::Bytes(vec![1; 32])),
    ]);
    let credential = other.attest_with_key(&Answer::to(&c, &challenge), &eddsa);
    let r = post(&c, REGISTER, &cookie, &json!({ "credential": credential }));
    assert_error(
        &r,
        400,
        "PASSKEY_UNSUPPORTED",
        "This device's fingerprint unlock isn't supported.",
    );
    assert_eq!(passkey_row(&c), before);
}

#[test]
fn registering_needs_an_unlocked_device() {
    let c = core();
    let cookie = sign_in(&c);
    let challenge = register_challenge(&c, &cookie);
    lock(&c, &cookie);
    let r = post(&c, REGISTER_OPTIONS, &cookie, &json!({}));
    assert_eq!(
        (r.status, r.code()),
        (423, "LOCKED".to_string()),
        "{}",
        r.body
    );
    let credential = Authenticator::es256().attest(&Answer::to(&c, &challenge));
    let r = post(&c, REGISTER, &cookie, &json!({ "credential": credential }));
    assert_eq!(
        (r.status, r.code()),
        (423, "LOCKED".to_string()),
        "{}",
        r.body
    );
}

#[test]
fn browser_only() {
    let c = core();
    let bearer = c.bearer();
    for path in [REGISTER_OPTIONS, REGISTER, UNLOCK_OPTIONS, UNLOCK] {
        let r = c.req(
            "POST",
            path,
            &[JSON, ("Host", &localhost(&c)), ("Authorization", &bearer)],
            Some("{}"),
        );
        assert_error(
            &r,
            403,
            "BROWSER_ONLY",
            "This is only for a signed-in browser.",
        );
    }
}

/// The `publicKey` of `POST /api/unlock/passkey/options`.
fn unlock_options(c: &TestCore, cookie: &str) -> Value {
    let r = post(c, UNLOCK_OPTIONS, cookie, &json!({}));
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["publicKey"].clone()
}

/// An assertion by `authenticator` with sign count `count`, answering new unlock options.
fn unlock_body(c: &TestCore, cookie: &str, authenticator: &Authenticator, count: u32) -> Value {
    let options = unlock_options(c, cookie);
    let answer = Answer {
        count,
        ..Answer::to(c, options["challenge"].as_str().unwrap())
    };
    json!({ "credential": authenticator.assertion(&answer) })
}

/// `(unlock_failures, last_used_at)` of the only sign-in.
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

fn assert_expired(r: &Resp) {
    assert_error(r, 400, "PASSKEY_EXPIRED", "That took too long. Try again.");
}

#[test]
fn unlock_options_without_a_passkey() {
    let c = core();
    let cookie = sign_in(&c);
    let r = post(&c, UNLOCK_OPTIONS, &cookie, &json!({}));
    assert_error(
        &r,
        409,
        "NO_PASSKEY",
        "Fingerprint unlock isn't set up on this device.",
    );
    // Locked too.
    lock(&c, &cookie);
    let r = post(&c, UNLOCK_OPTIONS, &cookie, &json!({}));
    assert_eq!(r.code(), "NO_PASSKEY", "{}", r.body);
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
fn unlock_options_at_an_unusable_address() {
    let c = core();
    let cookie = sign_in(&c);
    register(&c, &cookie, &Authenticator::es256());
    let loopback = format!("127.0.0.1:{}", c.port);
    for path in [UNLOCK_OPTIONS, UNLOCK] {
        let r = post_at(&c, &loopback, path, &cookie, &json!({}));
        let message = format!(
            "Fingerprint unlock works at http://localhost:{}. Open the Hub there to set it up.",
            c.port
        );
        assert_error(&r, 409, "PASSKEY_UNAVAILABLE", &message);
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

    // A signature with one byte changed.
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

    // Another credential, though its signature is good.
    let stranger = Authenticator::es256();
    let body = unlock_body(&c, &cookie, &stranger, 2);
    assert_unlock_invalid(&post(&c, UNLOCK, &cookie, &body));

    // Not the parts of an assertion.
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
    // The real one still unlocks.
    let body = unlock_body(&c, &cookie, &authenticator, 2);
    assert_eq!(post(&c, UNLOCK, &cookie, &body).status, 204);
}

#[test]
fn stale_unlock_challenges() {
    let c = core();
    let cookie = sign_in(&c);
    let authenticator = Authenticator::es256();
    register(&c, &cookie, &authenticator);
    lock(&c, &cookie);
    // No options asked for.
    let answer = Answer::to(&c, &b64(&[1; 32]));
    let body = json!({ "credential": authenticator.assertion(&answer) });
    assert_expired(&post(&c, UNLOCK, &cookie, &body));
    // Answered after two minutes.
    let body = unlock_body(&c, &cookie, &authenticator, 2);
    c.clock.advance(121);
    assert_expired(&post(&c, UNLOCK, &cookie, &body));
    // Options for registering do not unlock.
    // (Unlocked first: registering needs an unlocked device; locked again after.)
    let body = unlock_body(&c, &cookie, &authenticator, 3);
    assert_eq!(post(&c, UNLOCK, &cookie, &body).status, 204);
    let r = post(
        &c,
        REGISTER_OPTIONS,
        &cookie,
        &json!({ "password": PASSWORD }),
    );
    let challenge = r.json()["publicKey"]["challenge"]
        .as_str()
        .unwrap()
        .to_string();
    lock(&c, &cookie);
    let answer = Answer {
        count: 4,
        ..Answer::to(&c, &challenge)
    };
    let body = json!({ "credential": authenticator.assertion(&answer) });
    assert_expired(&post(&c, UNLOCK, &cookie, &body));
    // Used twice.
    let body = unlock_body(&c, &cookie, &authenticator, 5);
    assert_eq!(post(&c, UNLOCK, &cookie, &body).status, 204);
    lock(&c, &cookie);
    assert_expired(&post(&c, UNLOCK, &cookie, &body));
    assert!(is_locked(&c, &cookie));
}

#[test]
fn unlock_when_not_locked_still_verifies() {
    let c = core();
    let cookie = sign_in(&c);
    let authenticator = Authenticator::es256();
    register(&c, &cookie, &authenticator);
    c.clock.advance(200);
    assert!(!is_locked(&c, &cookie));
    // A bad one, and one without a challenge: errors as usual, nothing counted.
    let mut body = unlock_body(&c, &cookie, &authenticator, 2);
    body["credential"]["response"]["signature"] = json!(b64(&[0x30, 0x00]));
    assert_unlock_invalid(&post(&c, UNLOCK, &cookie, &body));
    assert_expired(&post(&c, UNLOCK, &cookie, &body));
    assert_eq!(use_row(&c).0, 0);
    // A good one.
    set_failures(&c, 1);
    let body = unlock_body(&c, &cookie, &authenticator, 3);
    assert_eq!(post(&c, UNLOCK, &cookie, &body).status, 204);
    assert_eq!(passkey_row(&c).3, Some(3));
    assert_eq!(use_row(&c), (0, Some(common::START + 200)));
    // In use since: 299 seconds later it is still unlocked (it was signed in 499 ago).
    c.clock.advance(299);
    assert!(!is_locked(&c, &cookie));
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

#[test]
fn user_handle_may_be_null() {
    let c = core();
    let cookie = sign_in(&c);
    let authenticator = Authenticator::rs256();
    register(&c, &cookie, &authenticator);
    lock(&c, &cookie);
    let mut body = unlock_body(&c, &cookie, &authenticator, 2);
    body["credential"]["response"]["userHandle"] = Value::Null;
    assert_eq!(post(&c, UNLOCK, &cookie, &body).status, 204);
    // Or missing.
    lock(&c, &cookie);
    let mut body = unlock_body(&c, &cookie, &authenticator, 3);
    body["credential"]["response"]
        .as_object_mut()
        .unwrap()
        .remove("userHandle");
    assert_eq!(post(&c, UNLOCK, &cookie, &body).status, 204);
    assert!(!is_locked(&c, &cookie));
}

#[test]
fn a_new_sign_in_has_no_passkey() {
    let c = core();
    let no_passkey = |cookie: &str| {
        assert!(!has_passkey(&c, cookie));
        let r = post(&c, UNLOCK_OPTIONS, cookie, &json!({}));
        assert_eq!(r.code(), "NO_PASSKEY", "{}", r.body);
    };
    // Signed out and in again.
    let cookie = sign_in(&c);
    register(&c, &cookie, &Authenticator::es256());
    assert!(has_passkey(&c, &cookie));
    assert_eq!(
        post(&c, "/api/auth/logout", &cookie, &json!({})).status,
        204
    );
    no_passkey(&sign_in(&c));
    // The password set again.
    let cookie = sign_in(&c);
    register(&c, &cookie, &Authenticator::es256());
    c.set_password(PASSWORD);
    no_passkey(&sign_in(&c));
}
