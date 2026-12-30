use std::net::Ipv4Addr;

use crate::config::{ProxyOrigin, Scheme};

pub const MAX_NAME_CHARS: usize = 60;

/// In the order they are tried: Edge and Chrome on iOS and Android also say `Safari/`, and Edge
/// also says `Chrome/`.
const BROWSERS: &[(&str, &str)] = &[
    ("EdgiOS/", "Edge"),
    ("EdgA/", "Edge"),
    ("Edg/", "Edge"),
    ("FxiOS/", "Firefox"),
    ("Firefox/", "Firefox"),
    ("CriOS/", "Chrome"),
    ("Chrome/", "Chrome"),
    ("Safari/", "Safari"),
];

/// In the order they are tried: an iPhone also says `Mac OS X`, and Android also says `Linux`.
const SYSTEMS: &[(&str, &str)] = &[
    ("iPhone", "iPhone"),
    ("iPad", "iPad"),
    ("Android", "Android"),
    ("Windows", "Windows"),
    ("Mac OS X", "Mac"),
    ("Linux", "Linux"),
];

/// Safari on an iPad says it is a Mac by default.
pub fn device_name(user_agent: &str) -> String {
    let find = |table: &[(&str, &'static str)], unknown: &'static str| {
        table
            .iter()
            .find(|(token, _)| user_agent.contains(token))
            .map_or(unknown, |(_, name)| name)
    };
    let browser = find(BROWSERS, "Browser");
    let system = find(SYSTEMS, "Unknown OS");
    truncate_name(&format!("{browser} on {system}"))
}

pub fn truncate_name(name: &str) -> String {
    name.chars().take(MAX_NAME_CHARS).collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PasskeyOrigin {
    Yes {
        origin: String,
        rp_id: String,
    },
    /// `127.0.0.1`: browsers do not give passkeys to an IP address; `localhost` works.
    UseLocalhost,
    /// Passkeys need HTTPS (or `localhost`).
    NeedsHttps,
    NeedsHostname,
}

impl PasskeyOrigin {
    pub fn available(&self) -> &'static str {
        match self {
            PasskeyOrigin::Yes { .. } => "yes",
            PasskeyOrigin::UseLocalhost => "use_localhost",
            PasskeyOrigin::NeedsHttps => "needs_https",
            PasskeyOrigin::NeedsHostname => "needs_hostname",
        }
    }
}

pub fn passkey_origin(host: Option<&str>, port: u16, proxies: &[ProxyOrigin]) -> PasskeyOrigin {
    let Some(host) = host else {
        return PasskeyOrigin::NeedsHttps;
    };
    let host = host.to_ascii_lowercase();
    if host == format!("localhost:{port}") {
        return PasskeyOrigin::Yes {
            origin: format!("http://localhost:{port}"),
            rp_id: "localhost".to_string(),
        };
    }
    if host == format!("127.0.0.1:{port}") {
        return PasskeyOrigin::UseLocalhost;
    }
    let proxy = proxies.iter().find(|p| {
        host == format!("{}:{}", p.host(), p.port())
            || (p.port() == p.scheme().default_port() && host == p.host())
    });
    let Some(proxy) = proxy else {
        return PasskeyOrigin::NeedsHttps;
    };
    if proxy.host().parse::<Ipv4Addr>().is_ok() {
        return PasskeyOrigin::NeedsHostname;
    }
    match proxy.scheme() {
        Scheme::Http => PasskeyOrigin::NeedsHttps,
        Scheme::Https => {
            let origin = if proxy.port() == Scheme::Https.default_port() {
                format!("https://{}", proxy.host())
            } else {
                format!("https://{}:{}", proxy.host(), proxy.port())
            };
            PasskeyOrigin::Yes {
                origin,
                rp_id: proxy.host().to_string(),
            }
        }
    }
}
