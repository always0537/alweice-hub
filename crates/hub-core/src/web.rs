//! The web app's files, from the `alweice-web/` folder. A path that names no file gets
//! `index.html`, so the app's own routes survive a reload. Paths are normalized first and must
//! stay inside the folder.
//!
//! Whether the web app is there is checked on every request (one `stat` of `index.html`), so
//! files put in or removed while the core runs count from the next request. The folder's
//! canonical path is worked out the first time `index.html` is seen and kept from then on;
//! before that nothing is kept (a folder that did not exist at start-up has no canonical path
//! yet, and comparing against the plain one would fail on Windows' `\\?\` prefix).

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};

use crate::error::ApiError;

pub const INDEX: &str = "index.html";

/// The body of every non-API answer while the web app is missing.
pub const NOT_INSTALLED: &str = "Web app is not installed. Run alweice-hub web install.";

pub struct WebFiles {
    dir: PathBuf,
    /// The canonical folder, once `index.html` has been seen in it.
    root: OnceLock<PathBuf>,
}

#[derive(Debug, PartialEq, Eq)]
enum Target {
    File(PathBuf),
    Index,
}

/// Decodes `%XX`; `None` for a bad escape or a result that is not UTF-8.
fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn content_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("html") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json" | "map") => "application/json",
        Some("webmanifest") => "application/manifest+json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// 404 in plain text, so a browser shows the sentence as is.
fn not_installed() -> Response {
    let mut resp = (StatusCode::NOT_FOUND, NOT_INSTALLED).into_response();
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    resp
}

impl WebFiles {
    pub fn new(dir: &Path) -> WebFiles {
        WebFiles {
            dir: dir.to_path_buf(),
            root: OnceLock::new(),
        }
    }

    /// The folder has an `index.html` right now; without it every non-API path is 404.
    pub fn found(&self) -> bool {
        self.dir.join(INDEX).is_file()
    }

    /// The folder to serve from: canonical, worked out once `index.html` exists. `None` while
    /// there is no `index.html`.
    fn root(&self) -> Option<PathBuf> {
        if !self.found() {
            return None;
        }
        if let Some(root) = self.root.get() {
            return Some(root.clone());
        }
        // Not kept when it fails, so the next request tries again.
        let canonical = self.dir.canonicalize().ok()?;
        Some(self.root.get_or_init(|| canonical).clone())
    }

    /// `None` → 404.
    fn resolve(root: &Path, uri_path: &str) -> Option<Target> {
        let decoded = percent_decode(uri_path)?;
        let mut path = root.to_path_buf();
        let mut depth = 0;
        for segment in decoded.split('/') {
            match segment {
                "" | "." => {}
                ".." => return None,
                s if s.contains(['\\', ':', '\0']) => return None,
                s => {
                    path.push(s);
                    depth += 1;
                }
            }
        }
        if depth == 0 {
            return Some(Target::Index);
        }
        if !path.is_file() {
            return Some(Target::Index);
        }
        // Symbolic links must not lead out of the folder either.
        let real = path.canonicalize().ok()?;
        real.starts_with(root).then_some(Target::File(real))
    }

    pub async fn respond(&self, method: &Method, uri_path: &str) -> Response {
        if method != Method::GET && method != Method::HEAD {
            return ApiError::method_not_allowed().into_response();
        }
        let Some(root) = self.root() else {
            return not_installed();
        };
        let path = match Self::resolve(&root, uri_path) {
            None => return ApiError::not_found().into_response(),
            Some(Target::Index) => root.join(INDEX),
            Some(Target::File(p)) => p,
        };
        match tokio::fs::read(&path).await {
            Ok(bytes) => {
                let mut resp = (StatusCode::OK, bytes).into_response();
                resp.headers_mut().insert(
                    header::CONTENT_TYPE,
                    HeaderValue::from_static(content_type(&path)),
                );
                resp.headers_mut()
                    .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
                resp
            }
            Err(_) => ApiError::not_found().into_response(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn site() -> (tempfile::TempDir, WebFiles) {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(INDEX), "<div id=\"app\"></div>").unwrap();
        fs::create_dir(dir.path().join("assets")).unwrap();
        fs::write(dir.path().join("assets").join("a.js"), "x").unwrap();
        let web = WebFiles::new(dir.path());
        (dir, web)
    }

    #[test]
    fn decode() {
        assert_eq!(percent_decode("/a%20b").as_deref(), Some("/a b"));
        assert_eq!(percent_decode("/%2e%2E/x").as_deref(), Some("/../x"));
        assert_eq!(percent_decode("/%zz"), None);
        assert_eq!(percent_decode("/%2"), None);
        assert_eq!(percent_decode("/%ff"), None);
        assert_eq!(percent_decode("/%+fx"), None);
        assert_eq!(percent_decode("/%-1"), None);
    }

    #[test]
    fn files_and_fallback() {
        let (_dir, web) = site();
        assert!(web.found());
        let root = web.root().unwrap();
        let a = root.join("assets").join("a.js");
        assert_eq!(
            WebFiles::resolve(&root, "/assets/a.js"),
            Some(Target::File(a.clone()))
        );
        assert_eq!(
            WebFiles::resolve(&root, "/./assets//a.js"),
            Some(Target::File(a))
        );
        assert_eq!(WebFiles::resolve(&root, "/"), Some(Target::Index));
        assert_eq!(WebFiles::resolve(&root, "/agents"), Some(Target::Index));
        assert_eq!(WebFiles::resolve(&root, "/assets"), Some(Target::Index));
    }

    #[test]
    fn leaving_the_folder_is_404() {
        let (_dir, web) = site();
        let root = web.root().unwrap();
        for p in [
            "/../Cargo.toml",
            "/assets/../../x",
            "/%2e%2e/Cargo.toml",
            "/..%2fCargo.toml",
            "/..%5cCargo.toml",
            "/C:/Windows/win.ini",
            "/a%00b",
            "/%ff",
        ] {
            assert_eq!(WebFiles::resolve(&root, p), None, "{p}");
        }
    }

    #[test]
    fn no_index_means_not_found() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!WebFiles::new(dir.path()).found());
        assert!(!WebFiles::new(&dir.path().join("missing")).found());
    }

    #[test]
    fn a_folder_made_later_is_canonicalized_when_index_appears() {
        let dir = tempfile::tempdir().unwrap();
        let later = dir.path().join("later");
        let web = WebFiles::new(&later);
        assert_eq!(web.root(), None);
        fs::create_dir(&later).unwrap();
        assert_eq!(web.root(), None);
        fs::write(later.join(INDEX), "x").unwrap();
        let root = web.root().unwrap();
        assert_eq!(root, later.canonicalize().unwrap());
        fs::remove_file(later.join(INDEX)).unwrap();
        assert!(!web.found());
        assert_eq!(web.root(), None);
    }

    #[test]
    fn types() {
        assert_eq!(
            content_type(Path::new("a/index.html")),
            "text/html; charset=utf-8"
        );
        assert_eq!(
            content_type(Path::new("x.JS")),
            "text/javascript; charset=utf-8"
        );
        assert_eq!(content_type(Path::new("x")), "application/octet-stream");
    }

    /// The installable-app manifest (PRD-25) goes out with its own type.
    #[tokio::test]
    async fn webmanifest_content_type() {
        let (dir, web) = site();
        fs::write(dir.path().join("manifest.webmanifest"), "{}").unwrap();
        let resp = web.respond(&Method::GET, "/manifest.webmanifest").await;
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers().get(header::CONTENT_TYPE).unwrap(),
            "application/manifest+json"
        );
    }
}
