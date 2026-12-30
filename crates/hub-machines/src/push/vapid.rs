use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hub_http::ureq::http::Uri;
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};

/// RFC 8292 allows up to 24 hours.
pub(crate) const TOKEN_LIFETIME: i64 = 12 * 60 * 60;
/// Push services see it, so never an email, a user name or a host name.
pub(crate) const SUBJECT: &str = "https://github.com/always0537/alweice-hub";
const HEADER: &str = r#"{"typ":"JWT","alg":"ES256"}"#;

pub(crate) struct Vapid {
    pair: EcdsaKeyPair,
}

impl Vapid {
    pub(crate) fn generate_pkcs8() -> Result<Vec<u8>, String> {
        EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &SystemRandom::new())
            .map(|doc| doc.as_ref().to_vec())
            .map_err(|_| "could not make a VAPID key".to_string())
    }

    pub(crate) fn from_pkcs8(pkcs8: &[u8]) -> Result<Vapid, String> {
        EcdsaKeyPair::from_pkcs8(
            &ECDSA_P256_SHA256_FIXED_SIGNING,
            pkcs8,
            &SystemRandom::new(),
        )
        .map(|pair| Vapid { pair })
        .map_err(|_| "the stored VAPID key is not a P-256 key".to_string())
    }

    pub(crate) fn public_key(&self) -> &[u8] {
        self.pair.public_key().as_ref()
    }

    pub(crate) fn public_key_b64(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.public_key())
    }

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

    pub(crate) fn authorization(&self, endpoint: &str, now: i64) -> Result<String, String> {
        Ok(format!(
            "vapid t={}, k={}",
            self.token(endpoint, now)?,
            self.public_key_b64()
        ))
    }
}

pub(crate) fn audience(endpoint: &str) -> Option<String> {
    let uri: Uri = endpoint.parse().ok()?;
    let scheme = uri.scheme_str()?;
    let host = uri.host()?;
    Some(match uri.port_u16() {
        Some(port) => format!("{scheme}://{host}:{port}"),
        None => format!("{scheme}://{host}"),
    })
}
