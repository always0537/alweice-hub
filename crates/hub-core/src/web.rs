//! The web app's files, from the `alweice-web/` folder. A path that names no file gets
//! `index.html`, so the app's own routes survive a reload. Paths are normalized first and must
//! stay inside the folder.

use std::path::{Path, PathBuf};

use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};

use crate::error::ApiError;

pub const INDEX: &str = "index.html";

pub struct WebFiles {
    /// Canonical when the folder exists.
    root: PathBuf,
    found: bool,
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
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

impl WebFiles {
    pub fn new(dir: &Path) -> WebFiles {
        let root = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
        let found = root.join(INDEX).is_file();
        WebFiles { root, found }
    }

    /// The folder has an `index.html`; without it every non-API path is 404.
    pub fn found(&self) -> bool {
        self.found
    }

    /// `None` → 404.
    fn resolve(&self, uri_path: &str) -> Option<Target> {
        let decoded = percent_decode(uri_path)?;
        let mut path = self.root.clone();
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
        real.starts_with(&self.root).then_some(Target::File(real))
    }

    pub async fn respond(&self, method: &Method, uri_path: &str) -> Response {
        if method != Method::GET && method != Method::HEAD {
            return ApiError::method_not_allowed().into_response();
        }
        if !self.found {
            return ApiError::not_found().into_response();
        }
        let path = match self.resolve(uri_path) {
            None => return ApiError::not_found().into_response(),
            Some(Target::Index) => self.root.join(INDEX),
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
        let a = web.root.join("assets").join("a.js");
        assert_eq!(web.resolve("/assets/a.js"), Some(Target::File(a.clone())));
        assert_eq!(web.resolve("/./assets//a.js"), Some(Target::File(a)));
        assert_eq!(web.resolve("/"), Some(Target::Index));
        assert_eq!(web.resolve("/agents"), Some(Target::Index));
        assert_eq!(web.resolve("/assets"), Some(Target::Index));
    }

    #[test]
    fn leaving_the_folder_is_404() {
        let (_dir, web) = site();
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
            assert_eq!(web.resolve(p), None, "{p}");
        }
    }

    #[test]
    fn no_index_means_not_found() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!WebFiles::new(dir.path()).found());
        assert!(!WebFiles::new(&dir.path().join("missing")).found());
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
}
