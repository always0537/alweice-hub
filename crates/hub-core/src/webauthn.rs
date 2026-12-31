//! WebAuthn Level 2: registrations (§7.1) and assertions (§7.2). Attestation is never checked.

use std::io::Cursor;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ciborium::Value as Cbor;
use ring::digest::{SHA256, digest};
use ring::signature::{
    ECDSA_P256_SHA256_ASN1, RSA_PKCS1_2048_8192_SHA256, RsaPublicKeyComponents, UnparsedPublicKey,
};
use serde_json::Value;

#[cfg(test)]
pub(crate) mod tests;

pub(crate) const ES256: i64 = -7;
pub(crate) const RS256: i64 = -257;

const UP: u8 = 0x01;
const UV: u8 = 0x04;
const AT: u8 = 0x40;

/// rpIdHash (32), flags (1), signCount (4).
const HEAD_LEN: usize = 37;
/// The longest credential id WebAuthn allows.
const MAX_CREDENTIAL_ID: usize = 1023;
/// The RSA modulus sizes `RSA_PKCS1_2048_8192_SHA256` accepts, in bits.
const RSA_BITS: std::ops::RangeInclusive<usize> = 2048..=8192;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PasskeyError {
    Invalid,
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Registered {
    pub(crate) id: Vec<u8>,
    pub(crate) key: Vec<u8>,
    pub(crate) alg: i64,
    pub(crate) count: u32,
}

pub(crate) fn base64url(text: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(text.trim_end_matches('=')).ok()
}

pub(crate) fn verify_registration(
    client_data_json: &[u8],
    attestation_object: &[u8],
    challenge: &[u8],
    origin: &str,
    rp_id: &str,
) -> Result<Registered, PasskeyError> {
    check_client_data(client_data_json, "webauthn.create", challenge, origin)?;
    let auth_data = auth_data_of(attestation_object)?;
    let flags = check_head(&auth_data, rp_id)?;
    if flags & AT == 0 {
        return Err(PasskeyError::Invalid);
    }
    let count = sign_count(&auth_data);
    // aaguid (16), credentialIdLength (2), credentialId, credentialPublicKey.
    let rest = auth_data
        .get(HEAD_LEN + 16..)
        .ok_or(PasskeyError::Invalid)?;
    let (len, rest) = rest.split_at_checked(2).ok_or(PasskeyError::Invalid)?;
    let len = usize::from(u16::from_be_bytes([len[0], len[1]]));
    if len == 0 || len > MAX_CREDENTIAL_ID {
        return Err(PasskeyError::Invalid);
    }
    let (id, rest) = rest.split_at_checked(len).ok_or(PasskeyError::Invalid)?;
    // Extensions (ED) may follow the key: keep only the bytes of the key itself.
    let mut cursor = Cursor::new(rest);
    let _: Cbor = ciborium::from_reader(&mut cursor).map_err(|_| PasskeyError::Invalid)?;
    let key_len = usize::try_from(cursor.position()).map_err(|_| PasskeyError::Invalid)?;
    let key = &rest[..key_len];
    let alg = PublicKey::parse(key)?.alg();
    Ok(Registered {
        id: id.to_vec(),
        key: key.to_vec(),
        alg,
        count,
    })
}

#[allow(
    clippy::too_many_arguments,
    reason = "the parts of one assertion, kept apart"
)]
pub(crate) fn verify_assertion(
    client_data_json: &[u8],
    authenticator_data: &[u8],
    signature: &[u8],
    challenge: &[u8],
    origin: &str,
    rp_id: &str,
    key: &[u8],
    alg: i64,
    stored_count: u32,
) -> Result<u32, PasskeyError> {
    check_client_data(client_data_json, "webauthn.get", challenge, origin)?;
    check_head(authenticator_data, rp_id)?;
    let key = PublicKey::parse(key)?;
    if key.alg() != alg {
        return Err(PasskeyError::Invalid);
    }
    let mut signed = authenticator_data.to_vec();
    signed.extend_from_slice(digest(&SHA256, client_data_json).as_ref());
    key.verify(&signed, signature)?;
    let count = sign_count(authenticator_data);
    // Authenticators without a counter always send 0; only two counts are compared.
    if stored_count != 0 && count != 0 && count <= stored_count {
        return Err(PasskeyError::Invalid);
    }
    Ok(count)
}

fn check_client_data(
    client_data_json: &[u8],
    kind: &str,
    challenge: &[u8],
    origin: &str,
) -> Result<(), PasskeyError> {
    let data: Value =
        serde_json::from_slice(client_data_json).map_err(|_| PasskeyError::Invalid)?;
    let field = |name: &str| data.get(name).and_then(Value::as_str);
    let sent = field("challenge").and_then(base64url);
    if field("type") != Some(kind)
        || sent.as_deref() != Some(challenge)
        || field("origin") != Some(origin)
    {
        return Err(PasskeyError::Invalid);
    }
    Ok(())
}

fn auth_data_of(attestation_object: &[u8]) -> Result<Vec<u8>, PasskeyError> {
    let value: Cbor =
        ciborium::from_reader(attestation_object).map_err(|_| PasskeyError::Invalid)?;
    let Cbor::Map(entries) = value else {
        return Err(PasskeyError::Invalid);
    };
    entries
        .into_iter()
        .find_map(|(k, v)| match (k, v) {
            (Cbor::Text(k), Cbor::Bytes(v)) if k == "authData" => Some(v),
            _ => None,
        })
        .ok_or(PasskeyError::Invalid)
}

fn check_head(auth_data: &[u8], rp_id: &str) -> Result<u8, PasskeyError> {
    if auth_data.len() < HEAD_LEN || auth_data[..32] != *digest(&SHA256, rp_id.as_bytes()).as_ref()
    {
        return Err(PasskeyError::Invalid);
    }
    let flags = auth_data[32];
    if flags & UP == 0 || flags & UV == 0 {
        return Err(PasskeyError::Invalid);
    }
    Ok(flags)
}

fn sign_count(auth_data: &[u8]) -> u32 {
    u32::from_be_bytes([auth_data[33], auth_data[34], auth_data[35], auth_data[36]])
}

enum PublicKey {
    /// `0x04 ‖ x ‖ y`.
    Es256(Vec<u8>),
    Rs256 {
        n: Vec<u8>,
        e: Vec<u8>,
    },
}

impl PublicKey {
    /// COSE key labels: 1 kty, 3 alg; EC2: -1 crv, -2 x, -3 y; RSA: -1 n, -2 e.
    fn parse(cose: &[u8]) -> Result<PublicKey, PasskeyError> {
        let value: Cbor = ciborium::from_reader(cose).map_err(|_| PasskeyError::Invalid)?;
        let Cbor::Map(entries) = value else {
            return Err(PasskeyError::Invalid);
        };
        let get = |label: i64| {
            entries.iter().find_map(|(k, v)| match k {
                Cbor::Integer(k) if i128::from(*k) == i128::from(label) => Some(v),
                _ => None,
            })
        };
        let int = |label: i64| match get(label) {
            Some(Cbor::Integer(v)) => i64::try_from(i128::from(*v)).ok(),
            _ => None,
        };
        let bytes = |label: i64| match get(label) {
            Some(Cbor::Bytes(v)) => Ok(v.as_slice()),
            _ => Err(PasskeyError::Invalid),
        };
        let (Some(kty), Some(alg)) = (int(1), int(3)) else {
            return Err(PasskeyError::Invalid);
        };
        match alg {
            ES256 => {
                if kty != 2 || int(-1) != Some(1) {
                    return Err(PasskeyError::Unsupported);
                }
                let (x, y) = (bytes(-2)?, bytes(-3)?);
                if x.len() != 32 || y.len() != 32 {
                    return Err(PasskeyError::Invalid);
                }
                Ok(PublicKey::Es256([&[0x04], x, y].concat()))
            }
            RS256 => {
                if kty != 3 {
                    return Err(PasskeyError::Unsupported);
                }
                let n = without_leading_zeros(bytes(-1)?);
                let e = without_leading_zeros(bytes(-2)?);
                if e.is_empty() {
                    return Err(PasskeyError::Invalid);
                }
                // The sizes the signature check accepts; others could never unlock.
                if !RSA_BITS.contains(&bit_len(n)) {
                    return Err(PasskeyError::Unsupported);
                }
                Ok(PublicKey::Rs256 {
                    n: n.to_vec(),
                    e: e.to_vec(),
                })
            }
            _ => Err(PasskeyError::Unsupported),
        }
    }

    fn alg(&self) -> i64 {
        match self {
            PublicKey::Es256(_) => ES256,
            PublicKey::Rs256 { .. } => RS256,
        }
    }

    /// ES256 signatures are ASN.1 DER, as WebAuthn sends them.
    fn verify(&self, message: &[u8], signature: &[u8]) -> Result<(), PasskeyError> {
        let checked = match self {
            PublicKey::Es256(point) => {
                UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, point).verify(message, signature)
            }
            PublicKey::Rs256 { n, e } => RsaPublicKeyComponents { n, e }.verify(
                &RSA_PKCS1_2048_8192_SHA256,
                message,
                signature,
            ),
        };
        checked.map_err(|_| PasskeyError::Invalid)
    }
}

fn without_leading_zeros(bytes: &[u8]) -> &[u8] {
    let start = bytes.iter().position(|b| *b != 0).unwrap_or(bytes.len());
    &bytes[start..]
}

fn bit_len(n: &[u8]) -> usize {
    match n.first() {
        None => 0,
        Some(first) => n.len() * 8 - first.leading_zeros() as usize,
    }
}
