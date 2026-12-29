//! VAPID (RFC 8292): the Hub's ECDSA P-256 key and the signed token that tells a push service
//! the request comes from the key the browser subscribed with. Signing comes from `ring`
//! (ADR-25-1).

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hub_http::ureq::http::Uri;
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};

/// How long a token is good for: 12 hours (RFC 8292 allows up to 24).
pub(crate) const TOKEN_LIFETIME: i64 = 12 * 60 * 60;
/// The token's `sub`: the software's public page. Push services see it, so never an email, a
/// user name or a host name.
pub(crate) const SUBJECT: &str = "https://github.com/always0537/alweice-hub";
/// The token's header; every token is ES256.
const HEADER: &str = r#"{"typ":"JWT","alg":"ES256"}"#;

/// The Hub's VAPID key pair.
pub(crate) struct Vapid {
    pair: EcdsaKeyPair,
}

impl Vapid {
    /// A new private key, as PKCS#8.
    pub(crate) fn generate_pkcs8() -> Result<Vec<u8>, String> {
        EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &SystemRandom::new())
            .map(|doc| doc.as_ref().to_vec())
            .map_err(|_| "could not make a VAPID key".to_string())
    }

    /// The key pair stored as PKCS#8.
    pub(crate) fn from_pkcs8(pkcs8: &[u8]) -> Result<Vapid, String> {
        EcdsaKeyPair::from_pkcs8(
            &ECDSA_P256_SHA256_FIXED_SIGNING,
            pkcs8,
            &SystemRandom::new(),
        )
        .map(|pair| Vapid { pair })
        .map_err(|_| "the stored VAPID key is not a P-256 key".to_string())
    }

    /// The public key: an uncompressed P-256 point (65 bytes, starting with `0x04`).
    pub(crate) fn public_key(&self) -> &[u8] {
        self.pair.public_key().as_ref()
    }

    /// [`Self::public_key`] as base64url without padding: the browser's `applicationServerKey`
    /// and the `k=` of the `Authorization` header.
    pub(crate) fn public_key_b64(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.public_key())
    }

    /// A token for a push to `endpoint` at unix time `now`: `aud` is the endpoint's origin,
    /// `exp` is `now` plus [`TOKEN_LIFETIME`], `sub` is [`SUBJECT`].
    pub(crate) fn token(&self, endpoint: &str, now: i64) -> Result<String, String> {
        let aud = audience(endpoint).ok_or_else(|| "the endpoint has no origin".to_string())?;
        let claims = serde_json::json!({
            "aud": aud,
            "exp": now + TOKEN_LIFETIME,
            "sub": SUBJECT,
        });
        let signed = format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(HEADER),
            URL_SAFE_NO_PAD.encode(claims.to_string())
        );
        // ES256 with the fixed format is r followed by s, 64 bytes: what JWT wants.
        let signature = self
            .pair
            .sign(&SystemRandom::new(), signed.as_bytes())
            .map_err(|_| "could not sign the VAPID token".to_string())?;
        Ok(format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature)))
    }

    /// The `Authorization` header for a push to `endpoint` at unix time `now`.
    pub(crate) fn authorization(&self, endpoint: &str, now: i64) -> Result<String, String> {
        Ok(format!(
            "vapid t={}, k={}",
            self.token(endpoint, now)?,
            self.public_key_b64()
        ))
    }
}

/// The origin of `endpoint`: `scheme://host`, with `:port` only when the endpoint writes one.
pub(crate) fn audience(endpoint: &str) -> Option<String> {
    let uri: Uri = endpoint.parse().ok()?;
    let scheme = uri.scheme_str()?;
    let host = uri.host()?;
    Some(match uri.port_u16() {
        Some(port) => format!("{scheme}://{host}:{port}"),
        None => format!("{scheme}://{host}"),
    })
}
