use ciborium::Value as Cbor;
use ring::rand::SystemRandom;
use ring::signature::{
    ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair, RSA_PKCS1_SHA256, RsaKeyPair,
};
use serde_json::{Value, json};

use super::*;

/// A 2048-bit RSA key made for these tests only (`openssl genpkey`, converted to PKCS#8); it
/// signs nothing else.
const TEST_ONLY_RSA_KEY: &[u8] = include_bytes!("fixtures/test_only_rsa_2048.pk8");

const RP_ID: &str = "localhost";
const ORIGIN: &str = "http://localhost:7801";
const CHALLENGE: &[u8] = &[7; 32];

/// A software authenticator.
enum Signer {
    Es(EcdsaKeyPair),
    Rs(RsaKeyPair),
}

impl Signer {
    fn es256() -> Signer {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
        Signer::Es(
            EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng)
                .unwrap(),
        )
    }

    fn rs256() -> Signer {
        Signer::Rs(RsaKeyPair::from_pkcs8(TEST_ONLY_RSA_KEY).unwrap())
    }

    fn alg(&self) -> i64 {
        match self {
            Signer::Es(_) => ES256,
            Signer::Rs(_) => RS256,
        }
    }

    /// Its COSE key.
    fn cose(&self) -> Vec<u8> {
        match self {
            Signer::Es(k) => {
                let point = k.public_key().as_ref();
                cose(&[
                    (1, Cbor::from(2)),
                    (3, Cbor::from(ES256)),
                    (-1, Cbor::from(1)),
                    (-2, Cbor::Bytes(point[1..33].to_vec())),
                    (-3, Cbor::Bytes(point[33..].to_vec())),
                ])
            }
            Signer::Rs(k) => {
                let public = RsaPublicKeyComponents::<Vec<u8>>::from(k.public());
                cose(&[
                    (1, Cbor::from(3)),
                    (3, Cbor::from(RS256)),
                    (-1, Cbor::Bytes(public.n)),
                    (-2, Cbor::Bytes(public.e)),
                ])
            }
        }
    }

    fn sign(&self, message: &[u8]) -> Vec<u8> {
        let rng = SystemRandom::new();
        match self {
            Signer::Es(k) => k.sign(&rng, message).unwrap().as_ref().to_vec(),
            Signer::Rs(k) => {
                let mut sig = vec![0; k.public().modulus_len()];
                k.sign(&RSA_PKCS1_SHA256, &rng, message, &mut sig).unwrap();
                sig
            }
        }
    }

    /// The signature of an assertion.
    fn sign_assertion(&self, auth_data: &[u8], client_data: &[u8]) -> Vec<u8> {
        let mut message = auth_data.to_vec();
        message.extend_from_slice(digest(&SHA256, client_data).as_ref());
        self.sign(&message)
    }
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

fn client_data(kind: &str, challenge: &[u8], origin: &str) -> Vec<u8> {
    json!({
        "type": kind,
        "challenge": URL_SAFE_NO_PAD.encode(challenge),
        "origin": origin,
        "crossOrigin": false,
    })
    .to_string()
    .into_bytes()
}

/// `authData`; with `credential` (id, COSE key) the attested credential data is added.
fn auth_data(rp_id: &str, flags: u8, count: u32, credential: Option<(&[u8], &[u8])>) -> Vec<u8> {
    let mut out = digest(&SHA256, rp_id.as_bytes()).as_ref().to_vec();
    out.push(flags);
    out.extend_from_slice(&count.to_be_bytes());
    if let Some((id, key)) = credential {
        out.extend_from_slice(&[0; 16]);
        out.extend_from_slice(&u16::try_from(id.len()).unwrap().to_be_bytes());
        out.extend_from_slice(id);
        out.extend_from_slice(key);
    }
    out
}

fn attestation_object(auth_data: &[u8]) -> Vec<u8> {
    let map = Cbor::Map(vec![
        (Cbor::from("fmt"), Cbor::from("none")),
        (Cbor::from("attStmt"), Cbor::Map(vec![])),
        (Cbor::from("authData"), Cbor::Bytes(auth_data.to_vec())),
    ]);
    let mut out = Vec::new();
    ciborium::into_writer(&map, &mut out).unwrap();
    out
}

const CREDENTIAL_ID: &[u8] = &[9; 20];
const GOOD: u8 = UP | UV;

/// A registration by `signer` with these parts changed from a good one.
struct Registration<'a> {
    kind: &'a str,
    challenge: &'a [u8],
    origin: &'a str,
    rp_id: &'a str,
    flags: u8,
    key: Option<Vec<u8>>,
}

impl Default for Registration<'_> {
    fn default() -> Self {
        Registration {
            kind: "webauthn.create",
            challenge: CHALLENGE,
            origin: ORIGIN,
            rp_id: RP_ID,
            flags: GOOD | AT,
            key: None,
        }
    }
}

impl Registration<'_> {
    fn verify(self, signer: &Signer) -> Result<Registered, PasskeyError> {
        let key = self.key.unwrap_or_else(|| signer.cose());
        let attested = (self.flags & AT != 0).then_some((CREDENTIAL_ID, key.as_slice()));
        let data = auth_data(self.rp_id, self.flags, 3, attested);
        verify_registration(
            &client_data(self.kind, self.challenge, self.origin),
            &attestation_object(&data),
            CHALLENGE,
            ORIGIN,
            RP_ID,
        )
    }
}

#[test]
fn registers_es256() {
    let signer = Signer::es256();
    let got = Registration::default().verify(&signer).unwrap();
    assert_eq!(
        got,
        Registered {
            id: CREDENTIAL_ID.to_vec(),
            key: signer.cose(),
            alg: ES256,
            count: 3,
        }
    );
}

#[test]
fn registers_rs256() {
    let signer = Signer::rs256();
    let got = Registration::default().verify(&signer).unwrap();
    assert_eq!(got.alg, RS256);
    assert_eq!(got.key, signer.cose());
}

#[test]
fn extensions_after_the_key_are_not_stored() {
    let signer = Signer::es256();
    let key = signer.cose();
    let mut data = auth_data(RP_ID, GOOD | AT | 0x80, 0, Some((CREDENTIAL_ID, &key)));
    let mut extensions = Vec::new();
    let ext = Cbor::Map(vec![(Cbor::from("credProtect"), Cbor::from(2))]);
    ciborium::into_writer(&ext, &mut extensions).unwrap();
    data.extend_from_slice(&extensions);
    let got = verify_registration(
        &client_data("webauthn.create", CHALLENGE, ORIGIN),
        &attestation_object(&data),
        CHALLENGE,
        ORIGIN,
        RP_ID,
    )
    .unwrap();
    assert_eq!(got.key, key);
}

#[test]
fn registration_rejects_bad_responses() {
    let signer = Signer::es256();
    let cases = [
        (
            "type",
            Registration {
                kind: "webauthn.get",
                ..Default::default()
            },
        ),
        (
            "challenge",
            Registration {
                challenge: &[8; 32],
                ..Default::default()
            },
        ),
        (
            "origin",
            Registration {
                origin: "http://localhost:7802",
                ..Default::default()
            },
        ),
        (
            "rpIdHash",
            Registration {
                rp_id: "example.com",
                ..Default::default()
            },
        ),
        (
            "UP=0",
            Registration {
                flags: UV | AT,
                ..Default::default()
            },
        ),
        (
            "UV=0",
            Registration {
                flags: UP | AT,
                ..Default::default()
            },
        ),
        (
            "no attested credential data",
            Registration {
                flags: GOOD,
                ..Default::default()
            },
        ),
        (
            "x is short",
            Registration {
                key: Some(cose(&[
                    (1, Cbor::from(2)),
                    (3, Cbor::from(ES256)),
                    (-1, Cbor::from(1)),
                    (-2, Cbor::Bytes(vec![1; 31])),
                    (-3, Cbor::Bytes(vec![1; 32])),
                ])),
                ..Default::default()
            },
        ),
        (
            "no alg",
            Registration {
                key: Some(cose(&[(1, Cbor::from(2))])),
                ..Default::default()
            },
        ),
    ];
    for (what, case) in cases {
        assert_eq!(case.verify(&signer), Err(PasskeyError::Invalid), "{what}");
    }
}

#[test]
fn registration_rejects_malformed_bytes() {
    let cd = client_data("webauthn.create", CHALLENGE, ORIGIN);
    let check = |cd: &[u8], att: &[u8]| verify_registration(cd, att, CHALLENGE, ORIGIN, RP_ID);
    assert_eq!(check(&cd, b"not cbor"), Err(PasskeyError::Invalid));
    assert_eq!(check(b"not json", &[0xa0]), Err(PasskeyError::Invalid));
    // A map without authData.
    assert_eq!(check(&cd, &[0xa0]), Err(PasskeyError::Invalid));
    // authData cut short, in the head and in the credential.
    let key = Signer::es256().cose();
    let full = auth_data(RP_ID, GOOD | AT, 0, Some((CREDENTIAL_ID, &key)));
    for len in [10, 40, 60, full.len() - 1] {
        assert_eq!(
            check(&cd, &attestation_object(&full[..len])),
            Err(PasskeyError::Invalid),
            "{len}"
        );
    }
}

#[test]
fn registration_rejects_other_algorithms() {
    let signer = Signer::es256();
    let point = vec![1; 32];
    let keys = [
        // EdDSA.
        cose(&[
            (1, Cbor::from(1)),
            (3, Cbor::from(-8)),
            (-1, Cbor::from(6)),
            (-2, Cbor::Bytes(point.clone())),
        ]),
        // ES256 with an RSA key type.
        cose(&[
            (1, Cbor::from(3)),
            (3, Cbor::from(ES256)),
            (-1, Cbor::Bytes(point.clone())),
            (-2, Cbor::Bytes(vec![1, 0, 1])),
        ]),
        // ES256 on another curve (P-384).
        cose(&[
            (1, Cbor::from(2)),
            (3, Cbor::from(ES256)),
            (-1, Cbor::from(2)),
            (-2, Cbor::Bytes(point.clone())),
            (-3, Cbor::Bytes(point.clone())),
        ]),
        // RS256 with an EC2 key type.
        cose(&[
            (1, Cbor::from(2)),
            (3, Cbor::from(RS256)),
            (-1, Cbor::from(1)),
            (-2, Cbor::Bytes(point.clone())),
            (-3, Cbor::Bytes(point.clone())),
        ]),
        // RS256 with a 1024-bit modulus.
        cose(&[
            (1, Cbor::from(3)),
            (3, Cbor::from(RS256)),
            (-1, Cbor::Bytes(vec![0xff; 128])),
            (-2, Cbor::Bytes(vec![1, 0, 1])),
        ]),
    ];
    for (i, key) in keys.into_iter().enumerate() {
        let case = Registration {
            key: Some(key),
            ..Default::default()
        };
        assert_eq!(case.verify(&signer), Err(PasskeyError::Unsupported), "{i}");
    }
}

/// An assertion by `signer` with these parts changed from a good one.
struct Assertion<'a> {
    kind: &'a str,
    challenge: &'a [u8],
    origin: &'a str,
    rp_id: &'a str,
    flags: u8,
    count: u32,
    stored_count: u32,
}

impl Default for Assertion<'_> {
    fn default() -> Self {
        Assertion {
            kind: "webauthn.get",
            challenge: CHALLENGE,
            origin: ORIGIN,
            rp_id: RP_ID,
            flags: GOOD,
            count: 6,
            stored_count: 5,
        }
    }
}

impl Assertion<'_> {
    /// The client data, authenticator data and signature.
    fn make(&self, signer: &Signer) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let cd = client_data(self.kind, self.challenge, self.origin);
        let ad = auth_data(self.rp_id, self.flags, self.count, None);
        let sig = signer.sign_assertion(&ad, &cd);
        (cd, ad, sig)
    }

    fn verify(self, signer: &Signer) -> Result<u32, PasskeyError> {
        let (cd, ad, sig) = self.make(signer);
        check_assertion(signer, &cd, &ad, &sig, self.stored_count)
    }
}

fn check_assertion(
    signer: &Signer,
    cd: &[u8],
    ad: &[u8],
    sig: &[u8],
    stored_count: u32,
) -> Result<u32, PasskeyError> {
    verify_assertion(
        cd,
        ad,
        sig,
        CHALLENGE,
        ORIGIN,
        RP_ID,
        &signer.cose(),
        signer.alg(),
        stored_count,
    )
}

#[test]
fn asserts_es256() {
    assert_eq!(Assertion::default().verify(&Signer::es256()), Ok(6));
}

#[test]
fn asserts_rs256() {
    assert_eq!(Assertion::default().verify(&Signer::rs256()), Ok(6));
}

#[test]
fn assertion_rejects_bad_responses() {
    for signer in [Signer::es256(), Signer::rs256()] {
        let cases = [
            (
                "type",
                Assertion {
                    kind: "webauthn.create",
                    ..Default::default()
                },
            ),
            (
                "challenge",
                Assertion {
                    challenge: &[8; 32],
                    ..Default::default()
                },
            ),
            (
                "origin",
                Assertion {
                    origin: "https://localhost:7801",
                    ..Default::default()
                },
            ),
            (
                "rpIdHash",
                Assertion {
                    rp_id: "localhost.example",
                    ..Default::default()
                },
            ),
            (
                "UP=0",
                Assertion {
                    flags: UV,
                    ..Default::default()
                },
            ),
            (
                "UV=0",
                Assertion {
                    flags: UP,
                    ..Default::default()
                },
            ),
        ];
        for (what, case) in cases {
            assert_eq!(case.verify(&signer), Err(PasskeyError::Invalid), "{what}");
        }
    }
}

#[test]
fn assertion_rejects_bad_signatures() {
    for signer in [Signer::es256(), Signer::rs256()] {
        let good = Assertion::default();
        let (cd, ad, sig) = good.make(&signer);
        // One byte changed in the signature.
        let mut changed = sig.clone();
        let last = changed.len() - 1;
        changed[last] ^= 1;
        assert_eq!(
            check_assertion(&signer, &cd, &ad, &changed, 5),
            Err(PasskeyError::Invalid)
        );
        // Signed over other data: another count.
        let other = auth_data(RP_ID, GOOD, 7, None);
        let signed_other = signer.sign_assertion(&other, &cd);
        assert_eq!(
            check_assertion(&signer, &cd, &ad, &signed_other, 5),
            Err(PasskeyError::Invalid)
        );
        // Signed by another key.
        let stranger = Signer::es256();
        assert_eq!(
            check_assertion(&signer, &cd, &ad, &stranger.sign_assertion(&ad, &cd), 5),
            Err(PasskeyError::Invalid)
        );
        // The key stored with another algorithm.
        let wrong_alg = if signer.alg() == ES256 { RS256 } else { ES256 };
        let got = verify_assertion(
            &cd,
            &ad,
            &sig,
            CHALLENGE,
            ORIGIN,
            RP_ID,
            &signer.cose(),
            wrong_alg,
            5,
        );
        assert_eq!(got, Err(PasskeyError::Invalid));
        // The good one still passes.
        assert_eq!(check_assertion(&signer, &cd, &ad, &sig, 5), Ok(6));
    }
}

#[test]
fn sign_counts() {
    let signer = Signer::es256();
    for (stored, sent, ok) in [
        (5, 5, false),
        (5, 6, true),
        (0, 0, true),
        (5, 0, true),
        (5, 3, false),
    ] {
        let got = Assertion {
            count: sent,
            stored_count: stored,
            ..Default::default()
        }
        .verify(&signer);
        let want = if ok {
            Ok(sent)
        } else {
            Err(PasskeyError::Invalid)
        };
        assert_eq!(got, want, "stored {stored}, sent {sent}");
    }
}

#[test]
fn base64url_tolerates_padding() {
    assert_eq!(base64url("AQI"), Some(vec![1, 2]));
    assert_eq!(base64url("AQI="), Some(vec![1, 2]));
    assert_eq!(base64url("AQ+/"), None);
}

/// A sample of a real authenticator, from a WebAuthn library's tests (see `fixtures/README.md`).
struct Sample(Value);

impl Sample {
    fn read(text: &str) -> Sample {
        Sample(serde_json::from_str(text).unwrap())
    }

    fn text(&self, path: &[&str]) -> &str {
        path.iter()
            .fold(&self.0, |v, k| &v[*k])
            .as_str()
            .unwrap_or_else(|| panic!("{path:?}"))
    }

    fn bytes(&self, path: &[&str]) -> Vec<u8> {
        base64url(self.text(path)).unwrap()
    }

    fn int(&self, key: &str) -> i64 {
        self.0[key].as_i64().unwrap()
    }

    fn expect(&self, key: &str) -> i64 {
        self.0["expect"][key].as_i64().unwrap()
    }

    fn register(&self) -> Result<Registered, PasskeyError> {
        verify_registration(
            &self.bytes(&["credential", "response", "clientDataJSON"]),
            &self.bytes(&["credential", "response", "attestationObject"]),
            &self.bytes(&["challenge"]),
            self.text(&["origin"]),
            self.text(&["rpId"]),
        )
    }

    fn assert(&self) -> Result<u32, PasskeyError> {
        verify_assertion(
            &self.bytes(&["credential", "response", "clientDataJSON"]),
            &self.bytes(&["credential", "response", "authenticatorData"]),
            &self.bytes(&["credential", "response", "signature"]),
            &self.bytes(&["challenge"]),
            self.text(&["origin"]),
            self.text(&["rpId"]),
            &self.bytes(&["publicKey"]),
            self.int("alg"),
            u32::try_from(self.int("storedCount")).unwrap(),
        )
    }
}

const REGISTRATIONS: &[(&str, &str)] = &[
    (
        "windows-hello",
        include_str!("fixtures/windows-hello-registration.json"),
    ),
    ("apple", include_str!("fixtures/apple-registration.json")),
    (
        "android",
        include_str!("fixtures/android-registration.json"),
    ),
];

const ASSERTIONS: &[(&str, &str)] = &[
    ("apple", include_str!("fixtures/apple-authentication.json")),
    ("rs256", include_str!("fixtures/rs256-authentication.json")),
];

#[test]
fn registers_real_authenticators() {
    for (name, text) in REGISTRATIONS {
        let sample = Sample::read(text);
        let got = sample
            .register()
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert_eq!(got.id, sample.bytes(&["credential", "rawId"]), "{name}");
        assert_eq!(got.alg, sample.expect("alg"), "{name}");
        assert_eq!(i64::from(got.count), sample.expect("count"), "{name}");
        // A sample of the same credential is checked with the key the registration gives.
        let pair = ASSERTIONS
            .iter()
            .map(|(_, a)| Sample::read(a))
            .find(|a| a.text(&["credential", "rawId"]) == sample.text(&["credential", "rawId"]));
        if let Some(assertion) = pair {
            assert_eq!(got.key, assertion.bytes(&["publicKey"]), "{name}");
        }
    }
}

#[test]
fn asserts_real_authenticators() {
    for (name, text) in ASSERTIONS {
        let sample = Sample::read(text);
        let got = sample.assert().unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert_eq!(i64::from(got), sample.expect("count"), "{name}");
    }
}

#[test]
fn real_samples_without_user_verification_are_refused() {
    let mut registration = Sample::read(include_str!("fixtures/yubikey5-registration.json"));
    assert_eq!(registration.register(), Err(PasskeyError::Invalid));
    // Refused for UV alone: with the flag set (a registration carries no signature checked
    // here) it passes.
    let path = ["credential", "response", "attestationObject"];
    let Cbor::Map(mut entries) = ciborium::from_reader(&registration.bytes(&path)[..]).unwrap()
    else {
        panic!("not a map");
    };
    for (k, v) in &mut entries {
        if let (Cbor::Text(k), Cbor::Bytes(data)) = (k, v)
            && k == "authData"
        {
            data[32] |= UV;
        }
    }
    let mut changed = Vec::new();
    ciborium::into_writer(&Cbor::Map(entries), &mut changed).unwrap();
    registration.0["credential"]["response"]["attestationObject"] =
        json!(URL_SAFE_NO_PAD.encode(changed));
    assert!(registration.register().is_ok());
    let assertion = Sample::read(include_str!("fixtures/yubikey5-authentication.json"));
    assert_eq!(assertion.assert(), Err(PasskeyError::Invalid));
}

#[test]
fn real_samples_are_refused_at_another_address() {
    for (name, text) in REGISTRATIONS {
        let mut sample = Sample::read(text);
        sample.0["origin"] = json!("https://elsewhere.example");
        assert_eq!(sample.register(), Err(PasskeyError::Invalid), "{name}");
    }
    for (name, text) in ASSERTIONS {
        let mut sample = Sample::read(text);
        sample.0["rpId"] = json!("elsewhere.example");
        assert_eq!(sample.assert(), Err(PasskeyError::Invalid), "{name}");
    }
}
