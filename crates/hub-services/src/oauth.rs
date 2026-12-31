use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use hub_base::log::Log;
use hub_http::ureq::http::Uri;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::time::Instant;

use crate::errors::{Reason, SignInError, said};
use crate::http::{Answer, Request};
use crate::secret::Secret;
use crate::service::Service;
use crate::store::SignIn;

const JSON: &str = "application/json";
const FORM: &str = "application/x-www-form-urlencoded";

const FIRST: &str = "first request";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Metadata {
    pub(crate) resource: String,
    pub(crate) authorization_endpoint: String,
    pub(crate) token_endpoint: String,
    registration_endpoint: Option<String>,
    revocation_endpoint: Option<String>,
    issuer: Option<String>,
    names_issuer: bool,
}

impl Metadata {
    pub(crate) fn may_come_from(&self, issuer: Option<&str>) -> bool {
        !self.names_issuer || issuer.is_none() || issuer == self.issuer.as_deref()
    }
}

#[derive(Debug)]
pub(crate) struct Tokens {
    pub(crate) access: Secret,
    pub(crate) refresh: Option<Secret>,
    /// Seconds.
    pub(crate) lasts: Option<i64>,
}

#[derive(Debug)]
pub(crate) enum NoTokens {
    Grant(String),
    Client,
    Other(SignInError),
}

pub(crate) struct OAuth<'a> {
    pub(crate) service: &'a Service,
    pub(crate) log: &'a Log,
}

impl OAuth<'_> {
    pub(crate) async fn find(&self, deadline: Instant) -> Result<Metadata, SignInError> {
        let first = Request::post(&self.service.url, JSON, crate::mcp::initialize(0));
        let refusal = self.ask(FIRST, first, deadline).await?;
        match refusal.status {
            401 => {}
            200..=299 => return Err(SignInError::Unsupported),
            _ => return Err(refused(&refusal)),
        }
        let address = refusal.challenges.iter().find_map(|c| pointer(c));
        let address = usable(address.as_deref())?;
        let resource = self.read("resource metadata", address, deadline).await?;
        let resource = parsed(&resource)?;
        let issuer = usable(resource["authorization_servers"][0].as_str())?;
        let (named, openid) = well_known(issuer).ok_or(SignInError::Unsupported)?;
        let mut server = self.read("server metadata", &named, deadline).await?;
        if server.status == 404 {
            server = self.read("server metadata", &openid, deadline).await?;
        }
        if server.status == 404 {
            return Err(SignInError::Unsupported);
        }
        metadata(&resource, &parsed(&server)?)
    }

    pub(crate) async fn register(
        &self,
        metadata: &Metadata,
        redirect_uri: &str,
        deadline: Instant,
    ) -> Result<String, SignInError> {
        let endpoint = usable(metadata.registration_endpoint.as_deref())?;
        let client = json!({
            "client_name": crate::mcp::BRAND,
            "redirect_uris": [redirect_uri],
            "response_types": ["code"],
            "grant_types": ["authorization_code", "refresh_token"],
            "token_endpoint_auth_method": "none",
        });
        let request = Request::post(endpoint, JSON, client.to_string().into_bytes());
        let answer = self.ask("register", request, deadline).await?;
        let client = parsed(&answer)?;
        let id = client["client_id"].as_str().filter(|id| !id.is_empty());
        id.map(str::to_string).ok_or(GARBLED)
    }

    pub(crate) async fn tokens(
        &self,
        step: &str,
        metadata: &Metadata,
        fields: &[(&str, &str)],
        deadline: Instant,
    ) -> Result<Tokens, NoTokens> {
        let request = Request::post(&metadata.token_endpoint, FORM, form(fields).into_bytes());
        let answer = self.ask(step, request, deadline).await;
        tokens(&answer.map_err(NoTokens::Other)?)
    }

    pub(crate) async fn revoke(
        &self,
        metadata: &Metadata,
        old: &SignIn,
        client_secret: Option<&Secret>,
        deadline: Instant,
    ) {
        if let Some(request) = self.revocation(metadata, old, client_secret) {
            let _ = self.ask("revoke", request, deadline).await;
        }
    }

    fn revocation(
        &self,
        metadata: &Metadata,
        old: &SignIn,
        client_secret: Option<&Secret>,
    ) -> Option<Request> {
        let post = |url: &str, fields: &[(&str, &str)]| {
            Request::post(url, FORM, form(fields).into_bytes())
        };
        let access = old.access_token.as_ref();
        if let Some(endpoint) = &metadata.revocation_endpoint {
            let token = old.refresh_token.as_ref().or(access)?;
            let fields = [("client_id", old.client_id.as_str()), ("token", &token.0)];
            return Some(post(endpoint, &fields));
        }
        let access = &access?.0;
        if let Some(url) = &self.service.revoke_grant_url {
            return Some(grant_revocation(
                url,
                &old.client_id,
                client_secret?,
                access,
            ));
        }
        let url = self.service.revoke_url.as_deref()?;
        Some(post(url, &[("token", access)]))
    }

    async fn read(&self, step: &str, url: &str, by: Instant) -> Result<Answer, SignInError> {
        self.ask(step, Request::get(url), by).await
    }

    async fn ask(
        &self,
        step: &str,
        request: Request,
        deadline: Instant,
    ) -> Result<Answer, SignInError> {
        let reason = match request.send(deadline).await {
            Ok(answer) => {
                if answer.status >= 400 && !(step == FIRST && answer.status == 401) {
                    self.note(step, &format!("status {}", answer.status));
                }
                match answer.status {
                    300..=399 => Reason::Redirect,
                    500.. => Reason::Status(answer.status),
                    _ => return Ok(answer),
                }
            }
            Err(failure) => failure.reason,
        };
        self.note(step, &reason.to_string());
        Err(SignInError::Unreachable(reason))
    }

    fn note(&self, step: &str, what: &str) {
        self.log
            .info(&format!("service {}: {step}: {what}", self.service.id));
    }
}

fn grant_revocation(url: &str, client_id: &str, secret: &Secret, access: &str) -> Request {
    let url = url.replace("{clientId}", &encoded(client_id));
    let client = STANDARD.encode(format!("{client_id}:{}", secret.0));
    let body = json!({ "access_token": access }).to_string();
    Request::delete(&url, JSON, body.into_bytes())
        .header("Authorization", format!("Basic {client}"))
}

const GARBLED: SignInError = SignInError::Unreachable(Reason::Garbled);

fn parsed(answer: &Answer) -> Result<Value, SignInError> {
    if answer.status >= 400 {
        return Err(refused(answer));
    }
    serde_json::from_slice(&answer.body).map_err(|_| GARBLED)
}

fn refused(answer: &Answer) -> SignInError {
    SignInError::Refused(explanation(answer))
}

/// Some services answer an error with `200`.
fn tokens(answer: &Answer) -> Result<Tokens, NoTokens> {
    let body: Value = serde_json::from_slice(&answer.body).unwrap_or_default();
    if let Some(access) = body["access_token"]
        .as_str()
        .filter(|_| answer.status < 400)
    {
        return Ok(Tokens {
            access: Secret(access.to_string()),
            refresh: body["refresh_token"]
                .as_str()
                .map(|t| Secret(t.to_string())),
            lasts: body["expires_in"].as_i64(),
        });
    }
    match body["error"].as_str() {
        Some("invalid_grant" | "invalid_refresh_token" | "bad_refresh_token") => {
            Err(NoTokens::Grant(explanation(answer)))
        }
        Some("invalid_client" | "incorrect_client_credentials") => Err(NoTokens::Client),
        None if answer.status < 400 => Err(NoTokens::Other(GARBLED)),
        _ => Err(NoTokens::Other(refused(answer))),
    }
}

pub(crate) fn explanation(answer: &Answer) -> String {
    let body: Value = serde_json::from_slice(&answer.body).unwrap_or_default();
    said([
        body["error_description"].as_str(),
        body["message"].as_str(),
        body["error"].as_str(),
        body["error"]["message"].as_str(),
    ])
    .unwrap_or_else(|| format!("error {}", answer.status))
}

fn pointer(challenge: &str) -> Option<String> {
    const NAME: &str = "resource_metadata";
    let lower = challenge.to_ascii_lowercase();
    let (at, _) = lower.match_indices(NAME).find(|(at, _)| {
        let before = lower[..*at].chars().next_back();
        before.is_none_or(|c| c == ',' || c.is_whitespace())
            && lower[at + NAME.len()..].trim_start().starts_with('=')
    })?;
    let value = challenge[at + NAME.len()..].trim_start()[1..].trim_start();
    let end = match value.strip_prefix('"') {
        Some(quoted) => return quoted.split('"').next().map(str::to_string),
        None => value.find([',', ' ']).unwrap_or(value.len()),
    };
    Some(value[..end].to_string())
}

fn usable(url: Option<&str>) -> Result<&str, SignInError> {
    url.filter(|url| allowed(url, cfg!(feature = "test-hooks")))
        .ok_or(SignInError::Unsupported)
}

fn allowed(url: &str, plain: bool) -> bool {
    url.parse::<Uri>().is_ok_and(|uri| {
        let scheme = uri.scheme_str();
        (scheme == Some("https") || plain && scheme == Some("http"))
            && uri.host().is_some_and(|host| !host.is_empty())
    })
}

/// The first is RFC 8414's, the second OpenID's.
fn well_known(issuer: &str) -> Option<(String, String)> {
    let uri: Uri = issuer.parse().ok()?;
    let (scheme, authority) = (uri.scheme_str()?, uri.authority()?);
    let path = uri.path().trim_end_matches('/');
    let at = |name| format!("{scheme}://{authority}/.well-known/{name}{path}");
    Some((at("oauth-authorization-server"), at("openid-configuration")))
}

fn metadata(resource: &Value, server: &Value) -> Result<Metadata, SignInError> {
    let text = |value: &Value| value.as_str().map(str::to_string);
    let methods = server["code_challenge_methods_supported"].as_array();
    if !methods.is_some_and(|methods| methods.iter().any(|m| m == "S256")) {
        return Err(SignInError::Unsupported);
    }
    let endpoint = |name: &str| usable(server[name].as_str()).map(str::to_string);
    Ok(Metadata {
        resource: text(&resource["resource"]).ok_or(SignInError::Unsupported)?,
        authorization_endpoint: endpoint("authorization_endpoint")?,
        token_endpoint: endpoint("token_endpoint")?,
        registration_endpoint: text(&server["registration_endpoint"]),
        revocation_endpoint: endpoint("revocation_endpoint").ok(),
        issuer: text(&server["issuer"]),
        names_issuer: server["authorization_response_iss_parameter_supported"] == true,
    })
}

pub(crate) fn sign_in_page(
    metadata: &Metadata,
    scopes: &[String],
    client_id: &str,
    redirect_uri: &str,
    state: &str,
    verifier: &str,
) -> String {
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier));
    let scope = scopes.join(" ");
    let mut query = vec![
        ("response_type", "code"),
        ("client_id", client_id),
        ("redirect_uri", redirect_uri),
        ("state", state),
        ("resource", &metadata.resource),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
    ];
    if !scope.is_empty() {
        query.push(("scope", &scope));
    }
    let endpoint = &metadata.authorization_endpoint;
    let join = if endpoint.contains('?') { '&' } else { '?' };
    format!("{endpoint}{join}{}", form(&query))
}

pub(crate) fn form(fields: &[(&str, &str)]) -> String {
    let pairs = fields
        .iter()
        .map(|(name, value)| format!("{name}={}", encoded(value)));
    pairs.collect::<Vec<_>>().join("&")
}

fn encoded(text: &str) -> String {
    text.bytes().fold(String::new(), |mut out, byte| {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
        out
    })
}

#[cfg(test)]
mod tests;
