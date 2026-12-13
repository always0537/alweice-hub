//! What the core tells about a device (one browser sign-in): its name, from the User-Agent.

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
