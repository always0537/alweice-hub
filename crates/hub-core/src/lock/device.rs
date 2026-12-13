//! What the core tells about a device (one browser sign-in): its name, from the User-Agent, and
//! whether the address it uses the Hub at can have a passkey.

use std::net::Ipv4Addr;

use crate::config::{ProxyOrigin, Scheme};

/// The longest device name, in characters.
pub(crate) const MAX_NAME_CHARS: usize = 60;

/// Browsers by a token of their User-Agent, in the order they are tried: Edge and Chrome on
/// iOS and Android also say `Safari/`, and Edge also says `Chrome/`.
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

/// Systems by a token of their User-Agent, in the order they are tried: an iPhone also says
/// `Mac OS X`, and Android also says `Linux`.
const SYSTEMS: &[(&str, &str)] = &[
    ("iPhone", "iPhone"),
    ("iPad", "iPad"),
    ("Android", "Android"),
    ("Windows", "Windows"),
    ("Mac OS X", "Mac"),
    ("Linux", "Linux"),
];

/// `<browser> on <system>` from the User-Agent (empty when there is none), `Browser` and
/// `Unknown OS` for the parts not recognised. Safari on an iPad says it is a Mac by default
/// and is named `Safari on Mac`.
pub(crate) fn device_name(user_agent: &str) -> String {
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

/// `name` cut to [`MAX_NAME_CHARS`] characters.
pub(crate) fn truncate_name(name: &str) -> String {
    name.chars().take(MAX_NAME_CHARS).collect()
}

/// Whether a page served at an address can use a passkey, and with which origin and rpId.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PasskeyOrigin {
    Yes {
        origin: String,
        rp_id: String,
    },
    /// `127.0.0.1`: browsers do not give passkeys to an IP address; `localhost` works.
    UseLocalhost,
    /// A proxy address with `http://`: passkeys need HTTPS (or `localhost`).
    NeedsHttps,
    /// A proxy address whose host is an IP address.
    NeedsHostname,
}

impl PasskeyOrigin {
    /// The value of I1's `passkeyAvailable`: "yes", "use_localhost", "needs_https", "needs_hostname".
    pub(crate) fn available(&self) -> &'static str {
        match self {
            PasskeyOrigin::Yes { .. } => "yes",
            PasskeyOrigin::UseLocalhost => "use_localhost",
            PasskeyOrigin::NeedsHttps => "needs_https",
            PasskeyOrigin::NeedsHostname => "needs_hostname",
        }
    }
}

/// `host` is the request's Host header (already accepted by the guard). It is matched as
/// `guard::host_allowed` does: ignoring case, `<host>:<port>`, or `<host>` alone when the port
/// is the scheme's default. A Host that matches nothing (the guard refuses those) is
/// `NeedsHttps`.
pub(crate) fn passkey_origin(
    host: Option<&str>,
    port: u16,
    proxies: &[ProxyOrigin],
) -> PasskeyOrigin {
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
            // As browsers write an origin: the default port is left out.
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
