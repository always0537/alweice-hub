use std::sync::Arc;
use std::time::Duration;

use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

pub use ureq;

#[cfg(test)]
mod tests;

const HTTPS_ONLY: bool = !cfg!(feature = "test-hooks");

/// rustls 0.23.48 marks ring's provider deprecated: it has no post-quantum key exchange.
/// aws-lc-rs, which has it, needs cmake and nasm to build.
#[allow(deprecated)]
fn ring_provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

fn url_host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split('/').next().unwrap_or("");
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => authority.split(':').next().unwrap_or(""),
    }
}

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
