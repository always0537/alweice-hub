//! HTTPS requests the Hub makes: one TLS setup (rustls with ring, WebPKI roots) and one proxy
//! rule (`HTTPS_PROXY`, `NO_PROXY`), shared by every crate that makes them.

use std::sync::Arc;
use std::time::Duration;

use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

pub use ureq;

#[cfg(test)]
mod tests;

/// A production build refuses `http://`, also as the target of a redirect. A test build allows
/// it, for local test servers (the fake Release server, the fake usage endpoint).
const HTTPS_ONLY: bool = !cfg!(feature = "test-hooks");

/// rustls 0.23.48 marks ring's provider deprecated because it has no post-quantum key exchange.
/// ring is kept anyway: aws-lc-rs (the provider that has it) needs cmake and nasm to build, and
/// every release file downloaded with it is checked against `SHA256SUMS` before it is used.
#[allow(deprecated)]
fn ring_provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

/// The host of an `http(s)://[user@]host[:port]/...` URL, without the port or `[]`.
fn url_host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split('/').next().unwrap_or("");
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => authority.split(':').next().unwrap_or(""),
    }
}

/// The proxy for a download from `host`: `https_proxy` (the `HTTPS_PROXY` / `https_proxy`
/// value), except for loopback hosts and hosts `no_proxy` (`NO_PROXY` / `no_proxy`: `*`, or
/// comma-separated names, each also matching its subdomains) lists. `ALL_PROXY` and
/// `HTTP_PROXY` are not used: every real download is https.
pub fn proxy_for(host: &str, https_proxy: Option<&str>, no_proxy: Option<&str>) -> Option<String> {
    let proxy = https_proxy.map(str::trim).filter(|p| !p.is_empty())?;
    let host = host.to_ascii_lowercase();
    if host == "localhost" || host == "::1" || host.starts_with("127.") {
        return None;
    }
    let listed = no_proxy
        .unwrap_or("")
        .split(',')
        .map(|entry| entry.trim().to_ascii_lowercase())
        .filter(|entry| !entry.is_empty())
        .any(|entry| {
            let name = entry.trim_start_matches("*.").trim_start_matches('.');
            entry == "*" || host == name || host.ends_with(&format!(".{name}"))
        });
    (!listed).then(|| proxy.to_string())
}

fn env_value(upper: &str, lower: &str) -> Option<String> {
    std::env::var(upper)
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| std::env::var(lower).ok())
}

/// An agent for requests to `url`: the TLS setup above, the proxy [`proxy_for`] picks from the
/// environment, and the two timeouts. `Err` says why the proxy cannot be used.
pub fn agent(url: &str, connect: Duration, total: Duration) -> Result<ureq::Agent, String> {
    let tls = TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .root_certs(RootCerts::WebPki)
        .unversioned_rustls_crypto_provider(Arc::new(ring_provider()))
        .build();
    let proxy = proxy_for(
        url_host(url),
        env_value("HTTPS_PROXY", "https_proxy").as_deref(),
        env_value("NO_PROXY", "no_proxy").as_deref(),
    )
    .map(|p| ureq::Proxy::new(&p).map_err(|e| format!("HTTPS_PROXY {p} is not usable: {e}")))
    .transpose()?;
    Ok(ureq::Agent::config_builder()
        .tls_config(tls)
        .https_only(HTTPS_ONLY)
        .proxy(proxy)
        .timeout_connect(Some(connect))
        .timeout_global(Some(total))
        .build()
        .new_agent())
}
